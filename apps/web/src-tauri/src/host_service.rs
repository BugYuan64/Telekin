//! 管理本机被控服务及其 IPC 数据。Windows 负责探测显示器和 FFmpeg、运行信令任务，
//! 并向前端和托盘发布状态。其他平台提供控制端使用的平台能力及停止状态。

use std::sync::{Mutex, MutexGuard};

use serde::{Deserialize, Serialize};

#[cfg(target_os = "windows")]
use {
    std::{collections::HashMap, path::PathBuf, sync::Arc, time::Duration},
    tauri::{Emitter, Manager},
    telekin_host::{
        capture::enumerate_monitors,
        config::{
            EncoderPreference, HostConfig, default_display_name_for_machine,
            default_host_id_for_machine, resolve_ffmpeg_binary,
        },
        encoder::{ResolvedEncoder, probe_encoder_excluding},
        gpu_policy::detect_and_evaluate_policy,
        signaling::{
            ConsentHandler, HostAgentStatus, HostConsentDecision,
            run_host_agent_with_control_and_consent,
        },
    },
    telekin_protocol::{MonitorInfo, validate_host_id},
    tokio::{
        sync::{oneshot, watch},
        task::JoinHandle,
    },
};

#[cfg(target_os = "windows")]
const HOST_STATUS_EVENT: &str = "telekin://host-status";

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const HOST_CONSENT_REQUEST_EVENT: &str = "telekin://consent-request";

/// 被控端收到远程连接本机确认请求时推送给前端的事件载荷。
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
#[derive(Clone, Serialize)]
pub struct HostConsentRequestEvent {
    pub session_id: String,
    pub client_name: String,
    pub host_id: String,
}

/// 前端用于识别原生容器、系统和被控能力的平台信息。
#[derive(Serialize)]
pub struct RuntimePlatformInfo {
    pub is_tauri: bool,
    pub os: String,
    pub can_host_desktop: bool,
    pub app_version: String,
}

/// 显示器描述，位置和尺寸使用虚拟桌面的物理像素。
#[derive(Serialize)]
pub struct MonitorDto {
    pub index: u32,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub left: i32,
    pub top: i32,
    pub primary: bool,
}

#[cfg(target_os = "windows")]
impl From<MonitorInfo> for MonitorDto {
    /// 将协议中的显示器数据转换为 IPC 响应。
    fn from(monitor: MonitorInfo) -> Self {
        Self {
            index: monitor.index,
            name: monitor.name,
            width: monitor.width,
            height: monitor.height,
            left: monitor.left,
            top: monitor.top,
            primary: monitor.primary,
        }
    }
}

/// 环境探测结果。FFmpeg 不可用时仍返回已取得的设备信息和错误详情。
#[derive(Default, Serialize)]
pub struct LocalHostEnvInfo {
    pub supported: bool,
    pub default_host_id: String,
    pub default_display_name: String,
    pub monitors: Vec<MonitorDto>,
    pub ffmpeg_available: bool,
    pub detected_encoder: Option<String>,
    pub ffmpeg_error: Option<String>,
}

/// 可通过 IPC 查询和事件订阅读取的服务状态，不携带凭据。
#[derive(Clone, Serialize)]
pub struct LocalHostStatusSnapshot {
    pub lifecycle: String,
    pub host_id: Option<String>,
    pub display_name: Option<String>,
    pub encoder_label: Option<String>,
    pub monitor_count: usize,
    pub active_client_name: Option<String>,
    pub last_error: Option<String>,
    pub minimize_to_tray: bool,
}

/// 前端提交的启动参数，使用当前账号的令牌向信令服务认证。
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
#[derive(Deserialize)]
pub struct StartLocalHostParams {
    pub signaling_url: String,
    pub access_token: String,
    pub email: String,
    pub host_id: String,
    pub display_name: String,
    pub fps: u32,
    pub bitrate_kbps: u32,
    pub max_width: u32,
    pub monitor_index: u32,
    pub encoder: String,
    pub audio_enabled: bool,
    pub clipboard_enabled: bool,
    pub ffmpeg_path: Option<String>,
    pub minimize_to_tray: bool,
    #[serde(default)]
    pub require_consent: bool,
    #[serde(default)]
    pub trusted_clients: Vec<String>,
    #[serde(default)]
    pub file_receive_dir: Option<String>,
}

/// 由同步锁保护的最新快照及 Windows 任务句柄。
struct HostRuntimeInner {
    snapshot: LocalHostStatusSnapshot,
    #[cfg(target_os = "windows")]
    shutdown_tx: Option<watch::Sender<bool>>,
    #[cfg(target_os = "windows")]
    task: Option<JoinHandle<()>>,
    #[cfg(target_os = "windows")]
    pending_consents: HashMap<String, oneshot::Sender<HostConsentDecision>>,
}

/// 前端 IPC、桌面窗口和托盘共享的服务管理器。
/// 同步锁只保护短时状态读写，异步锁将启动和停止串行化。
pub struct HostServiceManager {
    inner: Mutex<HostRuntimeInner>,
    #[cfg(target_os = "windows")]
    lifecycle_operation: tokio::sync::Mutex<()>,
}

impl HostServiceManager {
    /// 创建处于停止状态的管理器。桌面端默认关闭窗口后保留托盘。
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(HostRuntimeInner {
                snapshot: LocalHostStatusSnapshot {
                    lifecycle: "stopped".to_string(),
                    host_id: None,
                    display_name: None,
                    encoder_label: None,
                    monitor_count: 0,
                    active_client_name: None,
                    last_error: None,
                    minimize_to_tray: true,
                },
                #[cfg(target_os = "windows")]
                shutdown_tx: None,
                #[cfg(target_os = "windows")]
                task: None,
                #[cfg(target_os = "windows")]
                pending_consents: HashMap::new(),
            }),
            #[cfg(target_os = "windows")]
            lifecycle_operation: tokio::sync::Mutex::new(()),
        }
    }

    /// 锁定短时状态读写，调用方在执行异步操作或通知界面之前释放锁。
    fn lock_inner(&self) -> MutexGuard<'_, HostRuntimeInner> {
        self.inner.lock().unwrap_or_else(|error| error.into_inner())
    }

    /// 取得独立快照，供前端查询和状态事件使用。
    pub fn snapshot(&self) -> LocalHostStatusSnapshot {
        self.lock_inner().snapshot.clone()
    }

    /// 读取关闭窗口时是否隐藏至托盘的偏好。
    #[cfg_attr(any(target_os = "android", target_os = "ios"), allow(dead_code))]
    pub fn minimize_to_tray(&self) -> bool {
        self.lock_inner().snapshot.minimize_to_tray
    }

    /// 更新托盘偏好并返回实际生效值。
    pub fn set_minimize_to_tray(&self, enabled: bool) -> bool {
        self.lock_inner().snapshot.minimize_to_tray = enabled;
        enabled
    }

    /// 在阻塞线程上枚举显示器并探测 FFmpeg，保留可用的探测结果以供前端展示。
    #[cfg(target_os = "windows")]
    pub async fn probe_env(&self, ffmpeg_path: Option<String>) -> LocalHostEnvInfo {
        tokio::task::spawn_blocking(move || {
            let mut env = LocalHostEnvInfo {
                supported: true,
                default_host_id: default_host_id_for_machine(),
                default_display_name: default_display_name_for_machine(),
                monitors: enumerate_monitors(false)
                    .into_iter()
                    .map(MonitorDto::from)
                    .collect(),
                ..LocalHostEnvInfo::default()
            };
            match probe_ffmpeg(ffmpeg_path.as_deref(), EncoderPreference::Auto) {
                Ok((_, encoder)) => {
                    env.ffmpeg_available = true;
                    env.detected_encoder = Some(encoder.label().to_string());
                }
                Err(error) => env.ffmpeg_error = Some(error),
            }
            env
        })
        .await
        .unwrap_or_else(|error| LocalHostEnvInfo {
            supported: true,
            ffmpeg_error: Some(format!("本机环境探测任务异常: {error}")),
            ..LocalHostEnvInfo::default()
        })
    }

    /// 返回当前平台的被控能力。非 Windows 构建使用空的环境数据。
    #[cfg(not(target_os = "windows"))]
    pub async fn probe_env(&self, _ffmpeg_path: Option<String>) -> LocalHostEnvInfo {
        LocalHostEnvInfo::default()
    }

    /// 停止上一实例并验证参数，探测成功后启动新的后台信令任务。
    /// FFmpeg 探测失败会同时更新快照、发布事件并向调用方返回错误。
    #[cfg(target_os = "windows")]
    pub async fn start<R: tauri::Runtime>(
        &self,
        app: tauri::AppHandle<R>,
        params: StartLocalHostParams,
    ) -> Result<LocalHostStatusSnapshot, String> {
        let _operation = self.lifecycle_operation.lock().await;
        self.stop_task(&app).await;

        if !params.signaling_url.starts_with("ws://") && !params.signaling_url.starts_with("wss://") {
            return Err("信令地址必须以 ws:// 或 wss:// 开头".to_string());
        }
        if params.access_token.trim().is_empty() {
            return Err("访问令牌不能为空".to_string());
        }
        validate_host_id(&params.host_id).map_err(|error| error.to_string())?;
        let encoder = match params.encoder.as_str() {
            "auto" => EncoderPreference::Auto,
            "amf" => EncoderPreference::Amf,
            "nvenc" => EncoderPreference::Nvenc,
            "qsv" => EncoderPreference::Qsv,
            "mf" => EncoderPreference::Mf,
            "x264" => EncoderPreference::X264,
            _ => return Err("不支持的编码器选项".to_string()),
        };
        self.set_minimize_to_tray(params.minimize_to_tray);

        let ffmpeg_path = params.ffmpeg_path;
        let probe = tokio::task::spawn_blocking(move || {
            let monitors = enumerate_monitors(false);
            let (ffmpeg, resolved_encoder) = probe_ffmpeg(ffmpeg_path.as_deref(), encoder)?;
            Ok::<_, String>((monitors, ffmpeg, resolved_encoder))
        })
        .await
        .unwrap_or_else(|error| Err(format!("被控服务探测任务异常: {error}")));

        let (monitors, ffmpeg, resolved_encoder) = match probe {
            Ok(result) => result,
            Err(error) => {
                let snapshot = {
                    let mut inner = self.lock_inner();
                    let snapshot = &mut inner.snapshot;
                    snapshot.lifecycle = "error".to_string();
                    snapshot.host_id = Some(params.host_id);
                    snapshot.display_name = Some(params.display_name);
                    snapshot.encoder_label = None;
                    snapshot.monitor_count = 0;
                    snapshot.last_error = Some(error.clone());
                    snapshot.clone()
                };
                publish_status(&app, &snapshot);
                return Err(error);
            }
        };

        let config = HostConfig {
            signaling_url: params.signaling_url,
            email: Some(params.email),
            password: None,
            register_if_missing: false,
            access_token: Some(params.access_token),
            token_file: std::env::temp_dir().join("telekin-desktop-host-session.json"),
            host_id: params.host_id,
            display_name: params.display_name,
            fps: params.fps.clamp(5, 120),
            bitrate_kbps: params.bitrate_kbps.clamp(300, 50_000),
            max_width: params.max_width,
            monitor_index: params.monitor_index,
            encoder,
            audio_enabled: params.audio_enabled,
            clipboard_enabled: params.clipboard_enabled,
            disable_input: false,
            test_pattern: false,
            ffmpeg_path: ffmpeg,
            ipc_pipe: telekin_protocol::DEFAULT_WINDOWS_IPC_PIPE.to_string(),
            disable_ipc: false,
            require_consent: params.require_consent,
            trusted_clients: params.trusted_clients,
            file_receive_dir: params
                .file_receive_dir
                .map(|dir| dir.trim().to_string())
                .filter(|dir| !dir.is_empty())
                .map(PathBuf::from),
            ..HostConfig::default()
        };
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let snapshot = {
            let mut inner = self.lock_inner();
            inner.shutdown_tx = Some(shutdown_tx);
            let snapshot = &mut inner.snapshot;
            snapshot.lifecycle = "connecting".to_string();
            snapshot.host_id = Some(config.host_id.clone());
            snapshot.display_name = Some(config.display_name.clone());
            snapshot.encoder_label = Some(resolved_encoder.label().to_string());
            snapshot.monitor_count = monitors.len();
            snapshot.active_client_name = None;
            snapshot.last_error = None;
            snapshot.clone()
        };
        publish_status(&app, &snapshot);

        let manager = Arc::clone(app.state::<Arc<Self>>().inner());
        let consent_handler: Option<ConsentHandler> = if config.require_consent {
            let consent_manager = Arc::clone(&manager);
            let consent_app = app.clone();
            let consent_host_id = config.host_id.clone();
            Some(Arc::new(
                move |session_id: String,
                      client_name: String,
                      reply_tx: oneshot::Sender<HostConsentDecision>| {
                    {
                        let mut inner = consent_manager.lock_inner();
                        inner.pending_consents.retain(|_, tx| !tx.is_closed());
                        inner.pending_consents.insert(session_id.clone(), reply_tx);
                    }
                    let payload = HostConsentRequestEvent {
                        session_id,
                        client_name,
                        host_id: consent_host_id.clone(),
                    };
                    if let Err(error) = consent_app.emit(HOST_CONSENT_REQUEST_EVENT, payload) {
                        tracing::debug!(%error, "发送远程接入本机确认事件失败");
                    }
                    if let Some(window) = consent_app.get_webview_window("main") {
                        let _ = window.show();
                        let _ = window.unminimize();
                        let _ = window.set_focus();
                    }
                },
            ))
        } else {
            None
        };
        let status_shutdown = shutdown_rx.clone();
        let task = tokio::spawn(async move {
            run_host_agent_with_control_and_consent(
                config,
                monitors,
                resolved_encoder,
                shutdown_rx,
                move |status| manager.apply_status(&app, &status_shutdown, status),
                consent_handler,
            )
            .await;
        });
        self.lock_inner().task = Some(task);
        Ok(snapshot)
    }

    /// 对控制端平台返回不支持被控服务的错误。
    #[cfg(not(target_os = "windows"))]
    pub async fn start<R: tauri::Runtime>(
        &self,
        _app: tauri::AppHandle<R>,
        _params: StartLocalHostParams,
    ) -> Result<LocalHostStatusSnapshot, String> {
        Err("当前平台不支持内置 Windows 被控服务".to_string())
    }

    /// 与启动操作串行执行，等待被控任务退出并返回最终快照。
    #[cfg(target_os = "windows")]
    pub async fn stop<R: tauri::Runtime>(&self, app: &tauri::AppHandle<R>) -> LocalHostStatusSnapshot {
        let _operation = self.lifecycle_operation.lock().await;
        self.stop_task(app).await
    }

    /// 读取控制端平台的停止状态。
    #[cfg(not(target_os = "windows"))]
    pub async fn stop<R: tauri::Runtime>(&self, _app: &tauri::AppHandle<R>) -> LocalHostStatusSnapshot {
        self.snapshot()
    }

    /// 提交本机用户对远程接入请求的确认结果，请求已超时或会话结束时返回 `Ok(false)`。
    #[cfg(target_os = "windows")]
    pub fn respond_consent(
        &self,
        session_id: &str,
        decision: &str,
        reason: Option<String>,
    ) -> Result<bool, String> {
        let cleaned_reason = reason
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        let parsed = match decision.trim() {
            "approve" => HostConsentDecision::Approve,
            "approve_and_trust" => HostConsentDecision::ApproveAndTrust,
            "reject" => HostConsentDecision::Reject(cleaned_reason),
            other => return Err(format!("不支持的远程接入确认动作: {other}")),
        };
        let sender = self.lock_inner().pending_consents.remove(session_id);
        let Some(reply_tx) = sender else {
            return Ok(false);
        };
        Ok(reply_tx.send(parsed).is_ok())
    }

    /// 非 Windows 构建不包含内嵌被控服务，本机接入确认直接返回未命中。
    #[cfg(not(target_os = "windows"))]
    pub fn respond_consent(
        &self,
        _session_id: &str,
        _decision: &str,
        _reason: Option<String>,
    ) -> Result<bool, String> {
        Ok(false)
    }

    /// 发送退出信号并等待最多三秒。调用者持有异步锁，以保证旧任务收尾时无新任务启动。
    #[cfg(target_os = "windows")]
    async fn stop_task<R: tauri::Runtime>(&self, app: &tauri::AppHandle<R>) -> LocalHostStatusSnapshot {
        let task = {
            let mut inner = self.lock_inner();
            inner.pending_consents.clear();
            if let Some(shutdown_tx) = inner.shutdown_tx.take() {
                let _ = shutdown_tx.send(true);
            }
            inner.task.take()
        };
        if let Some(mut task) = task {
            match tokio::time::timeout(Duration::from_secs(3), &mut task).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => tracing::debug!(%error, "被控服务任务已退出"),
                Err(_) => {
                    tracing::warn!("被控服务退出超时，取消后台任务");
                    task.abort();
                }
            }
        }
        let snapshot = {
            let mut inner = self.lock_inner();
            inner.pending_consents.clear();
            let snapshot = &mut inner.snapshot;
            snapshot.lifecycle = "stopped".to_string();
            snapshot.active_client_name = None;
            snapshot.last_error = None;
            snapshot.clone()
        };
        publish_status(app, &snapshot);
        snapshot
    }

    /// 将信令状态应用到快照。退出信号已发出时，由停止流程统一发布最终状态。
    #[cfg(target_os = "windows")]
    fn apply_status<R: tauri::Runtime>(
        &self,
        app: &tauri::AppHandle<R>,
        shutdown: &watch::Receiver<bool>,
        status: HostAgentStatus,
    ) {
        let snapshot = {
            let mut inner = self.lock_inner();
            if *shutdown.borrow() {
                return;
            }
            let snapshot = &mut inner.snapshot;
            snapshot.active_client_name = None;
            snapshot.last_error = None;
            snapshot.lifecycle = match status {
                HostAgentStatus::Stopped => "stopped",
                HostAgentStatus::Connecting => "connecting",
                HostAgentStatus::Online { host_id } => {
                    snapshot.host_id = Some(host_id);
                    "online"
                }
                HostAgentStatus::Controlling { host_id, client_name } => {
                    snapshot.host_id = Some(host_id);
                    snapshot.active_client_name = Some(client_name);
                    "controlling"
                }
                HostAgentStatus::Error { message } => {
                    snapshot.last_error = Some(message);
                    "error"
                }
            }
            .to_string();
            snapshot.clone()
        };
        publish_status(app, &snapshot);
    }
}

/// 解析指定来源的 FFmpeg 并试运行编码器，返回可直接用于启动的程序路径和编码器。
#[cfg(target_os = "windows")]
fn probe_ffmpeg(
    ffmpeg_path: Option<&str>,
    preference: EncoderPreference,
) -> Result<(String, ResolvedEncoder), String> {
    let ffmpeg = resolve_ffmpeg_binary(ffmpeg_path.unwrap_or_default());
    let policy = detect_and_evaluate_policy(None, &[], &[]);
    let disabled = policy.disabled_h264_backends();
    let encoder = probe_encoder_excluding(&ffmpeg, preference, &disabled)?;
    Ok((ffmpeg, encoder))
}

/// 向前端发布状态并刷新托盘提示。通知失败时保留可查询的状态快照。
#[cfg(target_os = "windows")]
fn publish_status<R: tauri::Runtime>(app: &tauri::AppHandle<R>, snapshot: &LocalHostStatusSnapshot) {
    if let Err(error) = app.emit(HOST_STATUS_EVENT, snapshot) {
        tracing::debug!(%error, "发送被控服务状态事件失败");
    }
    crate::tray::update_tray_tooltip(app, snapshot);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_local_host_params_defaults_and_parses_v070_fields() {
        let legacy: StartLocalHostParams = serde_json::from_str(
            r#"{
                "signaling_url": "wss://example.com/ws",
                "access_token": "tok",
                "email": "a@example.com",
                "host_id": "office-pc",
                "display_name": "Office PC",
                "fps": 60,
                "bitrate_kbps": 8000,
                "max_width": 1920,
                "monitor_index": 0,
                "encoder": "auto",
                "audio_enabled": true,
                "clipboard_enabled": true,
                "ffmpeg_path": null,
                "minimize_to_tray": true
            }"#,
        )
        .unwrap();
        assert!(!legacy.require_consent);
        assert!(legacy.trusted_clients.is_empty());
        assert!(legacy.file_receive_dir.is_none());

        let configured: StartLocalHostParams = serde_json::from_str(
            r#"{
                "signaling_url": "wss://example.com/ws",
                "access_token": "tok",
                "email": "a@example.com",
                "host_id": "office-pc",
                "display_name": "Office PC",
                "fps": 60,
                "bitrate_kbps": 8000,
                "max_width": 1920,
                "monitor_index": 0,
                "encoder": "auto",
                "audio_enabled": true,
                "clipboard_enabled": true,
                "ffmpeg_path": null,
                "minimize_to_tray": true,
                "require_consent": true,
                "trusted_clients": ["Laptop", "Phone"],
                "file_receive_dir": "D:\\Drops"
            }"#,
        )
        .unwrap();
        assert!(configured.require_consent);
        assert_eq!(configured.trusted_clients, vec!["Laptop", "Phone"]);
        assert_eq!(configured.file_receive_dir.as_deref(), Some(r"D:\Drops"));
    }

    #[test]
    fn host_consent_request_event_matches_frontend_contract() {
        assert_eq!(HOST_CONSENT_REQUEST_EVENT, "telekin://consent-request");
        let payload = serde_json::to_value(HostConsentRequestEvent {
            session_id: "sess-1".to_string(),
            client_name: "ThinkPad".to_string(),
            host_id: "office-pc".to_string(),
        })
        .unwrap();
        assert_eq!(payload["session_id"], "sess-1");
        assert_eq!(payload["client_name"], "ThinkPad");
        assert_eq!(payload["host_id"], "office-pc");
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn respond_consent_delivers_decisions_and_handles_closed_or_invalid() {
        let manager = HostServiceManager::new();
        let (tx1, rx1) = oneshot::channel();
        let (tx2, rx2) = oneshot::channel();
        let (tx3, rx3) = oneshot::channel();
        let (tx4, rx4) = oneshot::channel();
        let (tx5, rx5) = oneshot::channel();
        {
            let mut inner = manager.lock_inner();
            inner.pending_consents.insert("s1".to_string(), tx1);
            inner.pending_consents.insert("s2".to_string(), tx2);
            inner.pending_consents.insert("s3".to_string(), tx3);
            inner.pending_consents.insert("s4".to_string(), tx4);
            inner.pending_consents.insert("s5".to_string(), tx5);
        }

        // 无效动作返回错误且不移除待确认项。
        assert!(manager.respond_consent("s1", "invalid", None).is_err());

        assert_eq!(manager.respond_consent("s1", "approve", None), Ok(true));
        assert_eq!(rx1.blocking_recv(), Ok(HostConsentDecision::Approve));
        assert_eq!(manager.respond_consent("s1", "approve", None), Ok(false));

        assert_eq!(
            manager.respond_consent("s2", "approve_and_trust", None),
            Ok(true)
        );
        assert_eq!(
            rx2.blocking_recv(),
            Ok(HostConsentDecision::ApproveAndTrust)
        );

        assert_eq!(
            manager.respond_consent("s3", "reject", Some("  busy  ".to_string())),
            Ok(true)
        );
        assert_eq!(
            rx3.blocking_recv(),
            Ok(HostConsentDecision::Reject(Some("busy".to_string())))
        );

        assert_eq!(
            manager.respond_consent("s4", "reject", Some("   ".to_string())),
            Ok(true)
        );
        assert_eq!(rx4.blocking_recv(), Ok(HostConsentDecision::Reject(None)));

        // 接收端已关闭（模拟超时）时返回 Ok(false)。
        drop(rx5);
        assert_eq!(manager.respond_consent("s5", "approve", None), Ok(false));
        assert_eq!(
            manager.respond_consent("missing", "approve", None),
            Ok(false)
        );
    }
}
