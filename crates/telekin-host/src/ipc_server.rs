//! Local NDJSON transport for the host's shared desktop control hub.

use std::{io, sync::Arc};

use serde::Serialize;
use telekin_protocol::{
    AgentErrorCode, ControlOwnershipState, HostIpcRequest, HostIpcResponse, MAX_IPC_LINE_BYTES,
};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader},
    sync::watch,
};

use crate::agent_hub::AgentControlHub;

/// The lease acquired through one connection to the hub.
#[derive(Default)]
pub struct HostIpcSession {
    held_lease: Option<String>,
}

impl HostIpcSession {
    pub async fn dispatch(
        &mut self,
        hub: &AgentControlHub,
        request: HostIpcRequest,
    ) -> HostIpcResponse {
        let result = match request {
            HostIpcRequest::GetStatus => Ok(HostIpcResponse::Status {
                snapshot: hub.snapshot().await,
                monitors: hub.monitors(),
            }),
            HostIpcRequest::AcquireControl {
                actor_name,
                goal,
                max_steps,
            } => {
                // The hub checks the current lease atomically. A lease revoked by a
                // human takeover must not block this connection from acquiring again.
                hub.acquire_external_control(actor_name, goal, max_steps)
                    .await
                    .map(|(lease_token, task_id, ownership)| {
                        self.held_lease = Some(lease_token.clone());
                        HostIpcResponse::ControlAcquired {
                            lease_token,
                            task_id,
                            ownership,
                        }
                    })
            }
            HostIpcRequest::ReleaseControl {
                lease_token,
                summary,
            } => hub
                .release_external_control(&lease_token, summary, false)
                .await
                .map(|(ownership, report)| {
                    if self.held_lease.as_ref() == Some(&lease_token) {
                        self.held_lease = None;
                    }
                    HostIpcResponse::ControlReleased { ownership, report }
                }),
            HostIpcRequest::Observe { options, .. } => match hub.observe_hybrid_external(options).await {
                Ok(observation) => Ok(HostIpcResponse::Observation(observation)),
                Err(code) => Err((
                    code,
                    "Desktop observation failed".into(),
                    hub.snapshot().await.ownership,
                )),
            },
            HostIpcRequest::ExecuteAction {
                lease_token,
                request,
            } => hub
                .execute_external_action(&lease_token, request)
                .await
                .map(|(outcome, ownership)| HostIpcResponse::ActionOutcome { outcome, ownership }),
            HostIpcRequest::ReportProgress {
                lease_token,
                progress_percent,
                phase,
                note,
                summary,
            } => hub
                .report_external_progress(&lease_token, progress_percent, phase, note, summary)
                .await
                .map(|report| HostIpcResponse::ProgressRecorded { report }),
        };
        result.unwrap_or_else(ipc_error)
    }

    pub async fn disconnect(&mut self, hub: &AgentControlHub) {
        if let Some(token) = self.held_lease.take() {
            let _ = hub.release_external_control(&token, None, true).await;
        }
    }
}

fn ipc_error(
    (code, message, ownership): (AgentErrorCode, String, ControlOwnershipState),
) -> HostIpcResponse {
    HostIpcResponse::Error {
        code,
        message,
        ownership,
    }
}

async fn read_frame(reader: &mut (impl AsyncBufRead + Unpin)) -> io::Result<Option<Vec<u8>>> {
    let mut frame = Vec::new();
    loop {
        let chunk = reader.fill_buf().await?;
        if chunk.is_empty() {
            return if frame.is_empty() {
                Ok(None)
            } else {
                Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "Incomplete IPC line",
                ))
            };
        }
        let newline = chunk.iter().position(|&byte| byte == b'\n');
        let len = newline.unwrap_or(chunk.len());
        if len > MAX_IPC_LINE_BYTES - frame.len() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "IPC line exceeds the byte limit",
            ));
        }
        frame.extend_from_slice(&chunk[..len]);
        reader.consume(len + usize::from(newline.is_some()));
        if newline.is_some() {
            return Ok(Some(frame));
        }
    }
}

fn encode_frame(value: &impl Serialize) -> Result<Vec<u8>, String> {
    let mut frame = serde_json::to_vec(value).map_err(|error| error.to_string())?;
    if frame.len() > MAX_IPC_LINE_BYTES {
        return Err("IPC line exceeds the byte limit".into());
    }
    frame.push(b'\n');
    Ok(frame)
}

async fn write_frame(writer: &mut (impl AsyncWrite + Unpin), frame: &[u8]) -> io::Result<()> {
    writer.write_all(frame).await?;
    writer.flush().await
}

async fn wait_for_shutdown(shutdown_rx: &mut watch::Receiver<bool>) {
    let _ = shutdown_rx.wait_for(|&shutdown| shutdown).await;
}

pub async fn handle_ipc_stream<S>(
    stream: S,
    hub: Arc<AgentControlHub>,
    mut shutdown_rx: watch::Receiver<bool>,
) where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut stream = BufReader::new(stream);
    let mut session = HostIpcSession::default();
    loop {
        let frame = tokio::select! {
            biased;
            _ = wait_for_shutdown(&mut shutdown_rx) => break,
            frame = read_frame(&mut stream) => frame,
        };
        let Ok(Some(frame)) = frame else { break };
        // Finish each hub request before observing shutdown so an acquired lease
        // is always registered with the session before cleanup.
        let response = match serde_json::from_slice(&frame) {
            Ok(request) => session.dispatch(&hub, request).await,
            Err(error) => ipc_error((
                AgentErrorCode::InvalidAction,
                format!("Invalid IPC request: {error}"),
                hub.snapshot().await.ownership,
            )),
        };
        let frame = match encode_frame(&response) {
            Ok(frame) => frame,
            Err(_) => break,
        };
        let result = tokio::select! {
            biased;
            _ = wait_for_shutdown(&mut shutdown_rx) => break,
            result = write_frame(stream.get_mut(), &frame) => result,
        };
        if result.is_err() {
            break;
        }
    }
    session.disconnect(&hub).await;
}

#[cfg(windows)]
pub async fn run_ipc_server(
    pipe_name: String,
    hub: Arc<AgentControlHub>,
    mut shutdown_rx: watch::Receiver<bool>,
) -> Result<(), String> {
    use tokio::{net::windows::named_pipe::ServerOptions, task::JoinSet};

    if *shutdown_rx.borrow() || shutdown_rx.has_changed().is_err() {
        return Ok(());
    }
    let open_pipe = |first| {
        ServerOptions::new()
            .first_pipe_instance(first)
            .reject_remote_clients(true)
            .create(&pipe_name)
            .map_err(|error| format!("Could not create named pipe {pipe_name}: {error}"))
    };
    let mut server = open_pipe(true)?;
    let mut connections = JoinSet::new();
    let (connection_shutdown, connection_rx) = watch::channel(false);
    let result = loop {
        tokio::select! {
            biased;
            _ = wait_for_shutdown(&mut shutdown_rx) => break Ok(()),
            _ = connections.join_next(), if !connections.is_empty() => {},
            connected = server.connect() => {
                if let Err(error) = connected {
                    break Err(format!("Could not accept named pipe connection: {error}"));
                }
                let next_server = match open_pipe(false) {
                    Ok(next) => next,
                    Err(error) => break Err(error),
                };
                connections.spawn(handle_ipc_stream(server, Arc::clone(&hub), connection_rx.clone()));
                server = next_server;
            }
        }
    };
    drop(server);
    let _ = connection_shutdown.send(true);
    while connections.join_next().await.is_some() {}
    result
}

#[cfg(not(windows))]
pub async fn run_ipc_server(
    _pipe_name: String,
    _hub: Arc<AgentControlHub>,
    mut shutdown_rx: watch::Receiver<bool>,
) -> Result<(), String> {
    wait_for_shutdown(&mut shutdown_rx).await;
    Ok(())
}

trait IpcStream: AsyncRead + AsyncWrite + Send + Unpin {}
impl<S: AsyncRead + AsyncWrite + Send + Unpin> IpcStream for S {}

pub struct HostIpcClient {
    stream: Option<BufReader<Box<dyn IpcStream>>>,
}

impl HostIpcClient {
    #[cfg(windows)]
    pub async fn connect_pipe(pipe_name: &str) -> Result<Self, String> {
        use std::time::Duration;
        use tokio::{net::windows::named_pipe::ClientOptions, time};

        const ERROR_PIPE_BUSY: i32 = 231;
        let deadline = time::Instant::now() + Duration::from_secs(2);
        loop {
            match ClientOptions::new().open(pipe_name) {
                Ok(client) => return Ok(Self::from_stream(client)),
                Err(error)
                    if error.raw_os_error() == Some(ERROR_PIPE_BUSY)
                        && time::Instant::now() < deadline =>
                {
                    time::sleep(Duration::from_millis(25)).await;
                }
                Err(error) => {
                    return Err(format!(
                        "Could not connect to named pipe {pipe_name}: {error}"
                    ));
                }
            }
        }
    }

    pub fn from_stream<S>(stream: S) -> Self
    where
        S: AsyncRead + AsyncWrite + Send + Unpin + 'static,
    {
        Self {
            stream: Some(BufReader::new(Box::new(stream))),
        }
    }

    pub async fn request(&mut self, request: &HostIpcRequest) -> Result<HostIpcResponse, String> {
        let frame = encode_frame(request)?;
        // A failed or cancelled exchange closes the stream. Its next frame could
        // otherwise be mistaken for the response to a different request.
        let mut stream = self.stream.take().ok_or("IPC connection is closed")?;
        write_frame(stream.get_mut(), &frame)
            .await
            .map_err(|error| format!("Could not write IPC request: {error}"))?;
        let frame = read_frame(&mut stream)
            .await
            .map_err(|error| format!("Could not read IPC response: {error}"))?
            .ok_or("IPC connection closed before replying")?;
        let response = serde_json::from_slice(&frame)
            .map_err(|error| format!("Invalid IPC response: {error}"))?;
        self.stream = Some(stream);
        Ok(response)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use telekin_protocol::{
        AgentAction, AgentActionRequest, AgentActionStatus, AgentTaskStatus, ControlOwnershipMode,
        HybridObserveOptions, MouseButtonKind, ObserveMode,
    };
    use tokio::{
        io::{AsyncReadExt, duplex},
        time::timeout,
    };

    use super::*;
    use crate::capture::enumerate_monitors;

    fn test_hub() -> Arc<AgentControlHub> {
        let monitors = enumerate_monitors(true);
        AgentControlHub::new(monitors[0].clone(), monitors, true, false, true)
    }

    fn acquire_request() -> HostIpcRequest {
        HostIpcRequest::AcquireControl {
            actor_name: "IPC client".into(),
            goal: "Check the test desktop".into(),
            max_steps: Some(10),
        }
    }

    fn assert_busy(response: HostIpcResponse, mode: ControlOwnershipMode) {
        assert!(matches!(response, HostIpcResponse::Error {
            code: AgentErrorCode::ControllerBusy, ownership, ..
        } if ownership.mode == mode));
    }

    #[tokio::test]
    async fn duplex_dispatches_every_request() {
        let hub = test_hub();
        let (_shutdown_tx, shutdown_rx) = watch::channel(false);
        let (server, client) = duplex(4096);
        let handler = tokio::spawn(handle_ipc_stream(server, hub.clone(), shutdown_rx));
        let mut client = HostIpcClient::from_stream(client);

        let HostIpcResponse::Status { snapshot, monitors } =
            client.request(&HostIpcRequest::GetStatus).await.unwrap()
        else {
            panic!("Expected desktop status");
        };
        assert_eq!(snapshot.ownership.mode, ControlOwnershipMode::Human);
        assert_eq!(monitors, hub.monitors());

        let request = acquire_request();
        let HostIpcResponse::ControlAcquired {
            lease_token,
            task_id,
            ownership,
        } = client.request(&request).await.unwrap()
        else {
            panic!("Expected a control lease");
        };
        assert_eq!(ownership.mode, ControlOwnershipMode::ExternalAgent);
        assert_busy(
            client.request(&request).await.unwrap(),
            ControlOwnershipMode::ExternalAgent,
        );

        let HostIpcResponse::Observation(observation) = client
            .request(&HostIpcRequest::Observe {
                lease_token: Some(lease_token.clone()),
                options: HybridObserveOptions {
                    mode: ObserveMode::Hybrid,
                    max_edge: 320,
                    ..Default::default()
                },
            })
            .await
            .unwrap()
        else {
            panic!("Expected a hybrid desktop observation");
        };
        assert!(observation.image.is_some());
        let element = &observation.ui_tree.elements[0];
        let HostIpcResponse::ActionOutcome { outcome, ownership } = client
            .request(&HostIpcRequest::ExecuteAction {
                lease_token: lease_token.clone(),
                request: AgentActionRequest {
                    request_id: "ipc-click".into(),
                    expected_control_epoch: Some(ownership.epoch),
                    observation_id: Some(observation.meta.observation_id),
                    coord_space: Default::default(),
                    action: AgentAction::ClickElement {
                        element_id: element.element_id.clone(),
                        button: MouseButtonKind::Left,
                    },
                },
            })
            .await
            .unwrap()
        else {
            panic!("Expected an action outcome");
        };
        assert_eq!(outcome.status, AgentActionStatus::DryRun);
        assert_eq!(ownership.mode, ControlOwnershipMode::ExternalAgent);

        let HostIpcResponse::ProgressRecorded { report } = client
            .request(&HostIpcRequest::ReportProgress {
                lease_token: lease_token.clone(),
                progress_percent: Some(75),
                phase: Some("Verifying".into()),
                note: Some("Element located".into()),
                summary: None,
            })
            .await
            .unwrap()
        else {
            panic!("Expected a progress report");
        };
        assert_eq!(report.task_id, task_id);
        assert_eq!(report.progress_percent, 75);
        assert_eq!(report.current_phase, "Verifying");
        assert_eq!(report.steps.last().unwrap().detail, "Element located");

        let HostIpcResponse::ControlReleased {
            ownership,
            report: Some(report),
        } = client
            .request(&HostIpcRequest::ReleaseControl {
                lease_token,
                summary: Some("Synthetic desktop checked".into()),
            })
            .await
            .unwrap()
        else {
            panic!("Expected a completed release report");
        };
        assert_eq!(ownership.mode, ControlOwnershipMode::Human);
        assert_eq!(report.task_id, task_id);
        assert_eq!(report.status, AgentTaskStatus::Completed);
        assert_eq!(report.summary.as_deref(), Some("Synthetic desktop checked"));
        drop(client);
        timeout(Duration::from_secs(2), handler)
            .await
            .unwrap()
            .unwrap();
    }

    #[tokio::test]
    async fn disconnect_cancels_external_task() {
        let hub = test_hub();
        let (_shutdown_tx, shutdown_rx) = watch::channel(false);
        let (server, client) = duplex(4096);
        let handler = tokio::spawn(handle_ipc_stream(server, hub.clone(), shutdown_rx));
        let mut client = HostIpcClient::from_stream(client);
        let HostIpcResponse::ControlAcquired { task_id, .. } =
            client.request(&acquire_request()).await.unwrap()
        else {
            panic!("Expected a control lease");
        };

        drop(client);
        timeout(Duration::from_secs(2), handler)
            .await
            .unwrap()
            .unwrap();
        let snapshot = hub.snapshot().await;
        assert_eq!(snapshot.ownership.mode, ControlOwnershipMode::Human);
        assert!(snapshot.active_task.is_none());
        let report = snapshot.recent_tasks.first().unwrap();
        assert_eq!(report.task_id, task_id);
        assert_eq!(report.status, AgentTaskStatus::Cancelled);
        assert!(report.finished_at_ms.is_some());
        assert!(
            report
                .summary
                .as_ref()
                .is_some_and(|summary| !summary.is_empty())
        );
    }

    #[tokio::test]
    async fn frame_size_limit_is_enforced_without_waiting_for_newline() {
        let input = tokio::io::repeat(b'x').take(MAX_IPC_LINE_BYTES as u64 + 1);
        let error = read_frame(&mut BufReader::new(input)).await.unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn named_pipe_arbitrates_control_and_cleans_up_on_shutdown() {
        let hub = test_hub();
        let pipe_name = format!(r"\\.\pipe\telekin-test-ipc-{}", uuid::Uuid::new_v4());
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let server = run_ipc_server(pipe_name.clone(), hub.clone(), shutdown_rx);
        let clients = async {
            let mut client = HostIpcClient::connect_pipe(&pipe_name).await?;
            let HostIpcResponse::Status { snapshot, .. } =
                client.request(&HostIpcRequest::GetStatus).await.unwrap()
            else {
                panic!("Expected desktop status through the named pipe");
            };
            assert_eq!(snapshot.ownership.mode, ControlOwnershipMode::Human);

            let (_, _, _, builtin_cancel) = hub
                .begin_builtin_task("Built-in".into(), "Test control".into(), 5)
                .await
                .unwrap();
            assert_busy(
                client.request(&acquire_request()).await.unwrap(),
                ControlOwnershipMode::BuiltinAgent,
            );
            hub.request_human_takeover(Some("Human tester".into()))
                .await;
            assert!(builtin_cancel.is_cancelled());
            assert!(matches!(
                client.request(&acquire_request()).await.unwrap(),
                HostIpcResponse::Error {
                    code: AgentErrorCode::PermissionDenied,
                    ..
                }
            ));
            hub.set_external_agent_allowed(true).await;

            assert!(matches!(
                client.request(&acquire_request()).await.unwrap(),
                HostIpcResponse::ControlAcquired { .. }
            ));
            let mut competing_client = HostIpcClient::connect_pipe(&pipe_name).await.unwrap();
            assert_busy(
                competing_client.request(&acquire_request()).await.unwrap(),
                ControlOwnershipMode::ExternalAgent,
            );
            let builtin_rejection = hub
                .begin_builtin_task("Built-in".into(), "Test conflict".into(), 5)
                .await
                .unwrap_err();
            assert_eq!(builtin_rejection.0, AgentErrorCode::ControllerBusy);
            shutdown_tx.send(true).unwrap();
            Ok(client)
        };
        let ((), _connected_client) = timeout(Duration::from_secs(10), async {
            tokio::try_join!(biased; server, clients)
        })
        .await
        .unwrap()
        .unwrap();
        let snapshot = hub.snapshot().await;
        assert_eq!(snapshot.ownership.mode, ControlOwnershipMode::Human);
        assert_eq!(snapshot.recent_tasks[0].status, AgentTaskStatus::Cancelled);
    }
}
