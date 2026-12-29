//! MCP 2024-11-05 stdio server for the Telekin desktop control hub.

use std::sync::Arc;

use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use telekin_host::{
    agent_hub::AgentControlHub,
    ipc_server::{HostIpcClient, HostIpcSession},
};
use telekin_protocol::{
    AgentAction, AgentActionRequest, AgentActionStatus, AgentErrorCode, AgentPoint, HostIpcRequest,
    HostIpcResponse, HybridObserveOptions, MouseButtonKind, ObservationCoordSpace, ObserveMode,
};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};
use uuid::Uuid;

const PROTOCOL_VERSION: &str = "2024-11-05";

pub enum McpHostTransport {
    Ipc(HostIpcClient),
    Standalone(Arc<AgentControlHub>),
}

pub struct TelekinMcpServer {
    transport: Option<McpHostTransport>,
    standalone_session: HostIpcSession,
    actor_name: String,
    active_lease_token: Option<String>,
}

impl TelekinMcpServer {
    pub fn new(transport: McpHostTransport, actor_name: impl Into<String>) -> Self {
        Self {
            transport: Some(transport),
            standalone_session: HostIpcSession::default(),
            actor_name: actor_name.into(),
            active_lease_token: None,
        }
    }

    pub async fn handle_json_rpc_line(&mut self, line: &str) -> Option<String> {
        let response = match serde_json::from_str::<Value>(line) {
            Ok(Value::Array(batch)) if !batch.is_empty() => {
                let mut responses = Vec::new();
                for message in batch {
                    if let Some(response) = self.handle_message(message).await {
                        responses.push(response);
                    }
                }
                if responses.is_empty() {
                    return None;
                }
                Value::Array(responses)
            }
            Ok(message) => self.handle_message(message).await?,
            Err(_) => rpc_error(Value::Null, -32700, "Parse error"),
        };
        Some(response.to_string())
    }

    async fn handle_message(&mut self, message: Value) -> Option<Value> {
        let id = message.get("id");
        let valid_id = id.is_none_or(|id| id.is_string() || id.is_i64() || id.is_u64());
        let Some(method) = message
            .get("method")
            .and_then(Value::as_str)
            .filter(|_| message.get("jsonrpc").and_then(Value::as_str) == Some("2.0") && valid_id)
        else {
            return Some(rpc_error(Value::Null, -32600, "Invalid Request"));
        };
        // The supported client notifications require no server response or state change.
        let id = id?.clone();
        let params = message.get("params");
        if params.is_some_and(|params| !params.is_object() && !params.is_array()) {
            return Some(rpc_error(id, -32602, "Invalid params"));
        }

        let result = match method {
            "initialize" => json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "telekin-mcp", "version": env!("CARGO_PKG_VERSION")},
            }),
            "ping" => json!({}),
            "tools/list" => json!({"tools": list_tools()}),
            "tools/call" => {
                let Some(name) = params
                    .and_then(|params| params.get("name"))
                    .and_then(Value::as_str)
                else {
                    return Some(rpc_error(id, -32602, "Expected a tool name"));
                };
                let Some(tool) = Tool::ALL.into_iter().find(|tool| tool.name() == name) else {
                    return Some(rpc_error(id, -32602, "Unknown tool"));
                };
                let arguments = params
                    .and_then(|params| params.get("arguments"))
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                self.call_tool(tool, arguments).await
            }
            _ => return Some(rpc_error(id, -32601, "Method not found")),
        };
        Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
    }

    pub async fn run_stdio<R, W>(&mut self, reader: R, mut writer: W) -> Result<(), String>
    where
        R: AsyncBufRead + Unpin,
        W: AsyncWrite + Unpin,
    {
        let mut lines = reader.lines();
        let result = async {
            while let Some(line) = lines.next_line().await? {
                if let Some(response) = self.handle_json_rpc_line(&line).await {
                    writer.write_all(response.as_bytes()).await?;
                    writer.write_all(b"\n").await?;
                    writer.flush().await?;
                }
            }
            Ok::<(), std::io::Error>(())
        }
        .await;
        self.release_active_lease_if_any().await;
        result.map_err(|error| error.to_string())
    }

    async fn release_active_lease_if_any(&mut self) {
        self.active_lease_token = None;
        // Dropping the IPC stream tells the host to cancel its connection's lease.
        if let Some(McpHostTransport::Standalone(hub)) = self.transport.take() {
            self.standalone_session.disconnect(&hub).await;
        }
    }

    async fn call_tool(&mut self, tool: Tool, arguments: Value) -> Value {
        let request = match self.tool_request(tool, arguments) {
            Ok(request) => request,
            Err((code, message)) => {
                return text_result(json!({"code": code, "message": message}), true);
            }
        };
        let used_active_lease = match &request {
            HostIpcRequest::ReleaseControl { lease_token, .. }
            | HostIpcRequest::ExecuteAction { lease_token, .. }
            | HostIpcRequest::ReportProgress { lease_token, .. } => {
                self.active_lease_token.as_ref() == Some(lease_token)
            }
            _ => false,
        };
        let response = match &mut self.transport {
            Some(McpHostTransport::Ipc(client)) => client.request(&request).await,
            Some(McpHostTransport::Standalone(hub)) => {
                Ok(self.standalone_session.dispatch(hub, request).await)
            }
            None => Err("MCP host transport is closed".into()),
        };
        match response {
            Ok(response) => self.host_result(response, used_active_lease),
            Err(message) => {
                text_result(json!({"code": "transport_error", "message": message}), true)
            }
        }
    }

    fn host_result(&mut self, response: HostIpcResponse, used_active_lease: bool) -> Value {
        match response {
            HostIpcResponse::ControlAcquired {
                ref lease_token, ..
            } => {
                self.active_lease_token = Some(lease_token.clone());
                text_result(json!(response), false)
            }
            HostIpcResponse::ControlReleased { .. } => {
                if used_active_lease {
                    self.active_lease_token = None;
                }
                text_result(json!(response), false)
            }
            HostIpcResponse::Observation(observation) => {
                let mut content = Vec::new();
                if let Some(image) = observation.image {
                    content.push(json!({"type": "image", "data": image.data_base64, "mimeType": image.mime_type}));
                }
                content.push(text_content(json!({
                    "observation_id": observation.meta.observation_id,
                    "meta": observation.meta,
                    "recommended_channel": observation.recommended_channel,
                    "routing_reason": observation.routing_reason,
                    "ui_tree": observation.ui_tree,
                })));
                json!({"content": content, "isError": false})
            }
            HostIpcResponse::Error { code, .. } => {
                if used_active_lease && code == AgentErrorCode::OwnershipChanged {
                    self.active_lease_token = None;
                }
                text_result(json!(response), true)
            }
            HostIpcResponse::ActionOutcome { ref outcome, .. } => {
                if used_active_lease && outcome.error_code == Some(AgentErrorCode::OwnershipChanged)
                {
                    self.active_lease_token = None;
                }
                let is_error = matches!(
                    outcome.status,
                    AgentActionStatus::Rejected
                        | AgentActionStatus::Interrupted
                        | AgentActionStatus::PartiallyInjected
                );
                text_result(json!(response), is_error)
            }
            _ => text_result(json!(response), false),
        }
    }

    fn tool_request(&self, tool: Tool, arguments: Value) -> Result<HostIpcRequest, ToolInputError> {
        use Tool::*;

        if !arguments.is_object() {
            return Err((
                AgentErrorCode::InvalidAction,
                "Tool arguments must be a JSON object".into(),
            ));
        }
        Ok(match tool {
            GetStatus => HostIpcRequest::GetStatus,
            AcquireControl => {
                let args: AcquireArgs = decode(arguments)?;
                HostIpcRequest::AcquireControl {
                    actor_name: args.actor_name.unwrap_or_else(|| self.actor_name.clone()),
                    goal: args.goal,
                    max_steps: args.max_steps,
                }
            }
            ReleaseControl => {
                let args: ReleaseArgs = decode(arguments)?;
                HostIpcRequest::ReleaseControl {
                    lease_token: self.lease(args.lease_token)?,
                    summary: args.summary,
                }
            }
            Observe | UiTree => {
                let mut options = decode::<HybridObserveOptions>(arguments)?;
                if tool == UiTree {
                    options.mode = ObserveMode::UiTreeOnly;
                }
                HostIpcRequest::Observe {
                    lease_token: self.active_lease_token.clone(),
                    options,
                }
            }
            ClickElement => {
                let args: ClickElementArgs = decode(arguments)?;
                self.action(
                    args.target.context,
                    Some(args.target.observation_id),
                    ObservationCoordSpace::NativeMonitor,
                    AgentAction::ClickElement {
                        element_id: args.target.element_id,
                        button: args.button.unwrap_or(MouseButtonKind::Left),
                    },
                )?
            }
            InvokeElement => {
                let args: ElementTarget = decode(arguments)?;
                self.action(
                    args.context,
                    Some(args.observation_id),
                    ObservationCoordSpace::NativeMonitor,
                    AgentAction::InvokeElement {
                        element_id: args.element_id,
                    },
                )?
            }
            SetElementValue => {
                let args: SetElementArgs = decode(arguments)?;
                self.action(
                    args.target.context,
                    Some(args.target.observation_id),
                    ObservationCoordSpace::NativeMonitor,
                    AgentAction::SetElementValue {
                        element_id: args.target.element_id,
                        text: args.text,
                        submit: args.submit,
                    },
                )?
            }
            MouseAction => {
                let args: MouseArgs = decode(arguments)?;
                let at = AgentPoint {
                    x: args.x,
                    y: args.y,
                };
                let button = args.button.unwrap_or(MouseButtonKind::Left);
                let action = match args.action {
                    MouseActionArgs::Move => AgentAction::Move { at },
                    MouseActionArgs::Click => AgentAction::Click { at, button },
                    MouseActionArgs::DoubleClick => AgentAction::DoubleClick { at, button },
                    MouseActionArgs::Drag {
                        to_x,
                        to_y,
                        duration_ms,
                    } => AgentAction::Drag {
                        from: at,
                        to: AgentPoint { x: to_x, y: to_y },
                        button,
                        duration_ms: duration_ms.unwrap_or(250),
                    },
                    MouseActionArgs::Scroll { delta_x, delta_y } => AgentAction::Scroll {
                        at,
                        delta_x,
                        delta_y,
                    },
                };
                self.action(
                    args.context,
                    Some(args.observation_id),
                    args.coord_space
                        .unwrap_or(ObservationCoordSpace::ObservationImage),
                    action,
                )?
            }
            KeyboardAction => {
                let args: KeyboardArgs = decode(arguments)?;
                let action = match args.action {
                    KeyboardActionArgs::TypeText { text } => AgentAction::TypeText { text },
                    KeyboardActionArgs::KeyPress { code } => AgentAction::KeyPress { code },
                    KeyboardActionArgs::Shortcut { codes } => AgentAction::Shortcut { codes },
                    KeyboardActionArgs::ReleaseAll => AgentAction::ReleaseAll,
                    KeyboardActionArgs::Wait { duration_ms } => AgentAction::Wait { duration_ms },
                };
                self.action(
                    args.context,
                    None,
                    ObservationCoordSpace::NativeMonitor,
                    action,
                )?
            }
            Clipboard => {
                let args: ClipboardArgs = decode(arguments)?;
                let action = match args.action {
                    ClipboardAction::Read => AgentAction::ClipboardRead,
                    ClipboardAction::Write { text } => AgentAction::ClipboardWrite { text },
                };
                self.action(
                    args.context,
                    None,
                    ObservationCoordSpace::NativeMonitor,
                    action,
                )?
            }
            ReportProgress => {
                let args: ProgressArgs = decode(arguments)?;
                HostIpcRequest::ReportProgress {
                    lease_token: self.lease(args.lease_token)?,
                    progress_percent: args.progress_percent,
                    phase: args.phase,
                    note: args.note,
                    summary: args.summary,
                }
            }
        })
    }

    fn lease(&self, explicit: Option<String>) -> Result<String, ToolInputError> {
        explicit
            .or_else(|| self.active_lease_token.clone())
            .ok_or_else(|| {
                (
                    AgentErrorCode::PermissionDenied,
                    "Call desktop_acquire_control before using this tool".into(),
                )
            })
    }

    fn action(
        &self,
        context: ActionContext,
        observation_id: Option<u64>,
        coord_space: ObservationCoordSpace,
        action: AgentAction,
    ) -> Result<HostIpcRequest, ToolInputError> {
        Ok(HostIpcRequest::ExecuteAction {
            lease_token: self.lease(context.lease_token)?,
            request: AgentActionRequest {
                request_id: context
                    .request_id
                    .unwrap_or_else(|| Uuid::new_v4().to_string()),
                expected_control_epoch: None,
                observation_id,
                coord_space,
                action,
            },
        })
    }
}

fn rpc_error(id: Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn text_content(value: Value) -> Value {
    json!({"type": "text", "text": value.to_string()})
}

fn text_result(value: Value, is_error: bool) -> Value {
    json!({"content": [text_content(value)], "isError": is_error})
}

type ToolInputError = (AgentErrorCode, String);

fn decode<T: DeserializeOwned>(arguments: Value) -> Result<T, ToolInputError> {
    serde_json::from_value(arguments)
        .map_err(|error| (AgentErrorCode::InvalidAction, error.to_string()))
}

#[derive(Deserialize)]
struct AcquireArgs {
    goal: String,
    actor_name: Option<String>,
    max_steps: Option<u32>,
}

#[derive(Deserialize)]
struct ReleaseArgs {
    lease_token: Option<String>,
    summary: Option<String>,
}

#[derive(Deserialize)]
struct ActionContext {
    lease_token: Option<String>,
    request_id: Option<String>,
}

#[derive(Deserialize)]
struct ElementTarget {
    #[serde(flatten)]
    context: ActionContext,
    observation_id: u64,
    element_id: String,
}

#[derive(Deserialize)]
struct ClickElementArgs {
    #[serde(flatten)]
    target: ElementTarget,
    button: Option<MouseButtonKind>,
}

#[derive(Deserialize)]
struct SetElementArgs {
    #[serde(flatten)]
    target: ElementTarget,
    text: String,
    #[serde(default)]
    submit: bool,
}

#[derive(Deserialize)]
struct MouseArgs {
    #[serde(flatten)]
    context: ActionContext,
    #[serde(flatten)]
    action: MouseActionArgs,
    observation_id: u64,
    x: i32,
    y: i32,
    coord_space: Option<ObservationCoordSpace>,
    button: Option<MouseButtonKind>,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
enum MouseActionArgs {
    Move,
    Click,
    DoubleClick,
    Drag {
        to_x: i32,
        to_y: i32,
        duration_ms: Option<u32>,
    },
    Scroll {
        #[serde(default)]
        delta_x: f64,
        #[serde(default)]
        delta_y: f64,
    },
}

#[derive(Deserialize)]
struct KeyboardArgs {
    #[serde(flatten)]
    context: ActionContext,
    #[serde(flatten)]
    action: KeyboardActionArgs,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
enum KeyboardActionArgs {
    TypeText { text: String },
    KeyPress { code: String },
    Shortcut { codes: Vec<String> },
    ReleaseAll,
    Wait { duration_ms: u32 },
}

#[derive(Deserialize)]
struct ClipboardArgs {
    #[serde(flatten)]
    context: ActionContext,
    #[serde(flatten)]
    action: ClipboardAction,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
enum ClipboardAction {
    Read,
    Write { text: String },
}

#[derive(Deserialize)]
struct ProgressArgs {
    lease_token: Option<String>,
    progress_percent: Option<u8>,
    phase: Option<String>,
    note: Option<String>,
    summary: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    GetStatus,
    AcquireControl,
    ReleaseControl,
    Observe,
    UiTree,
    ClickElement,
    InvokeElement,
    SetElementValue,
    MouseAction,
    KeyboardAction,
    Clipboard,
    ReportProgress,
}

impl Tool {
    const ALL: [Self; 12] = [
        Self::GetStatus,
        Self::AcquireControl,
        Self::ReleaseControl,
        Self::Observe,
        Self::UiTree,
        Self::ClickElement,
        Self::InvokeElement,
        Self::SetElementValue,
        Self::MouseAction,
        Self::KeyboardAction,
        Self::Clipboard,
        Self::ReportProgress,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::GetStatus => "desktop_get_status",
            Self::AcquireControl => "desktop_acquire_control",
            Self::ReleaseControl => "desktop_release_control",
            Self::Observe => "desktop_observe",
            Self::UiTree => "desktop_ui_tree",
            Self::ClickElement => "desktop_click_element",
            Self::InvokeElement => "desktop_invoke_element",
            Self::SetElementValue => "desktop_set_element_value",
            Self::MouseAction => "desktop_mouse_action",
            Self::KeyboardAction => "desktop_keyboard_action",
            Self::Clipboard => "desktop_clipboard",
            Self::ReportProgress => "desktop_report_progress",
        }
    }

    fn definition(self) -> Value {
        let lease = json!({"type":"string", "description":"Explicit lease override. Defaults to the lease acquired by this MCP session."});
        let request_id = json!({"type":"string", "minLength":1, "maxLength":128, "description":"Optional idempotency key. Reuse it when retrying the same action."});
        let observation_id = json!({"type":"integer", "minimum":1, "description":"ID from the observation used to choose the target."});
        let element_id = json!({"type":"string", "minLength":1, "maxLength":64, "description":"Element ID from the referenced UI tree."});
        let button = json!({"type":"string", "enum":["left","right","middle","back","forward"], "default":"left"});
        let monitor_index = json!({"type":"integer", "minimum":0, "default":0, "description":"Monitor index from desktop_get_status."});
        let query = json!({"type":"string", "description":"Filter UI elements by name, type, automation ID, or element ID."});
        let (description, properties, required) = match self {
            Self::GetStatus => (
                "Read the current desktop owner, active task, recent reports, and available monitors.",
                json!({}),
                json!([]),
            ),
            Self::AcquireControl => (
                "Request exclusive desktop control before acting. The human can revoke this lease. The MCP session uses the acquired lease for subsequent calls.",
                json!({
                    "goal": {"type":"string", "description":"Task objective shown in the human control interface."},
                    "actor_name": {"type":"string", "description":"Display name for this agent. Defaults to the server's actor name."},
                    "max_steps": {"type":"integer", "minimum":1, "maximum":200, "default":20, "description":"Expected maximum action count for task progress."},
                }),
                json!(["goal"]),
            ),
            Self::ReleaseControl => (
                "Return desktop control to the human and finish the task with an optional summary.",
                json!({"lease_token":lease, "summary":{"type":"string", "description":"What was completed or what remains for the human."}}),
                json!([]),
            ),
            Self::Observe => (
                "Observe the desktop and follow recommended_channel. Use element IDs with the same observation ID when the UI tree is usable. Use screenshot coordinates when the tree is unavailable or sparse. Hybrid mode returns both when available.",
                json!({
                    "mode":{"type":"string", "enum":["auto","hybrid","ui_tree_only","vision_only"], "default":"auto"},
                    "monitor_index":monitor_index, "query":query,
                    "max_edge":{"type":"integer", "minimum":320, "maximum":3840, "default":1280, "description":"Maximum screenshot edge in pixels."},
                    "quality":{"type":"integer", "minimum":30, "maximum":95, "default":75, "description":"JPEG quality."},
                    "format":{"type":"string", "enum":["jpeg","png"], "default":"jpeg"},
                    "annotate_elements":{"type":"boolean", "default":true, "description":"Mark UI elements with their IDs on the screenshot when possible."},
                }),
                json!([]),
            ),
            Self::UiTree => (
                "Read a text-only UI Automation tree. Prefer this when semantic elements are available. If this tree is sparse, unavailable, or timed out, call desktop_observe for an image and use desktop_mouse_action.",
                json!({
                    "monitor_index":monitor_index, "query":query,
                    "max_ui_nodes":{"type":"integer", "minimum":16, "maximum":300, "default":160},
                    "ui_timeout_ms":{"type":"integer", "minimum":50, "maximum":1500, "default":350},
                }),
                json!([]),
            ),
            Self::ClickElement => (
                "Click a semantic UI element from a recent observation. Refresh the observation if the element ID is stale.",
                json!({"observation_id":observation_id, "element_id":element_id, "button":button, "lease_token":lease, "request_id":request_id}),
                json!(["observation_id", "element_id"]),
            ),
            Self::InvokeElement => (
                "Invoke or toggle a UI element through UI Automation, with a center-click fallback when needed.",
                json!({"observation_id":observation_id, "element_id":element_id, "lease_token":lease, "request_id":request_id}),
                json!(["observation_id", "element_id"]),
            ),
            Self::SetElementValue => (
                "Set a UI element's text using UI Automation or focused input. Set submit to press Enter afterward.",
                json!({"observation_id":observation_id, "element_id":element_id, "text":{"type":"string"}, "submit":{"type":"boolean", "default":false}, "lease_token":lease, "request_id":request_id}),
                json!(["observation_id", "element_id", "text"]),
            ),
            Self::MouseAction => (
                "Use pixel coordinates when the target has no usable UI element. Reference the observation used to locate those pixels. A drag requires to_x and to_y.",
                json!({
                    "action":{"type":"string", "enum":["move","click","double_click","drag","scroll"]},
                    "observation_id":observation_id,
                    "x":{"type":"integer", "minimum":0}, "y":{"type":"integer", "minimum":0},
                    "to_x":{"type":"integer", "minimum":0}, "to_y":{"type":"integer", "minimum":0}, "button":button,
                    "duration_ms":{"type":"integer", "minimum":0, "maximum":2000, "default":250},
                    "delta_x":{"type":"number", "default":0, "description":"Horizontal scroll delta. Positive scrolls right."},
                    "delta_y":{"type":"number", "default":0, "description":"Vertical scroll delta. Positive scrolls down."},
                    "coord_space":{"type":"string", "enum":["observation_image","native_monitor"], "default":"observation_image"},
                    "lease_token":lease, "request_id":request_id,
                }),
                json!(["action", "observation_id", "x", "y"]),
            ),
            Self::KeyboardAction => (
                "Send text, a physical key, or a shortcut to the focused control, release held keys and buttons, or wait briefly for UI to load. Supply text for type_text, code for key_press, codes for shortcut, or duration_ms (0..=2000) for wait.",
                json!({
                    "action":{"type":"string", "enum":["type_text","key_press","shortcut","release_all","wait"]},
                    "duration_ms":{"type":"integer", "minimum":0, "maximum":2000},
                    "text":{"type":"string"}, "code":{"type":"string", "description":"KeyboardEvent.code, for example Enter or KeyA."},
                    "codes":{"type":"array", "items":{"type":"string"}, "minItems":1, "maxItems":8, "uniqueItems":true, "description":"Physical keys in press order, such as ControlLeft and KeyA."},
                    "lease_token":lease, "request_id":request_id,
                }),
                json!(["action"]),
            ),
            Self::Clipboard => (
                "Read or write desktop clipboard text when the host permits clipboard access. Supply text for write.",
                json!({"action":{"type":"string", "enum":["read","write"]}, "text":{"type":"string"}, "lease_token":lease, "request_id":request_id}),
                json!(["action"]),
            ),
            Self::ReportProgress => (
                "Update the active task report visible to the human. Provide the current percentage, phase, note, or summary as needed.",
                json!({
                    "progress_percent":{"type":"integer", "minimum":0, "maximum":100},
                    "phase":{"type":"string"}, "note":{"type":"string"}, "summary":{"type":"string"}, "lease_token":lease,
                }),
                json!([]),
            ),
        };
        let mut input_schema =
            json!({"type": "object", "properties": properties, "required": required});
        let additional_requirements: &[(&str, &[&str])] = match self {
            Self::MouseAction => &[("drag", &["to_x", "to_y"])],
            Self::KeyboardAction => &[
                ("type_text", &["text"]),
                ("key_press", &["code"]),
                ("shortcut", &["codes"]),
                ("wait", &["duration_ms"]),
            ],
            Self::Clipboard => &[("write", &["text"])],
            _ => &[],
        };
        if !additional_requirements.is_empty() {
            input_schema["allOf"] = Value::Array(
                additional_requirements
                    .iter()
                    .map(|(action, fields)| {
                        json!({
                            "if": {"properties": {"action": {"const": action}}},
                            "then": {"required": fields},
                        })
                    })
                    .collect(),
            );
        }
        json!({"name": self.name(), "description": description, "inputSchema": input_schema})
    }
}

fn list_tools() -> Vec<Value> {
    Tool::ALL.into_iter().map(Tool::definition).collect()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use telekin_host::{capture::enumerate_monitors, ipc_server::handle_ipc_stream};
    use telekin_protocol::{AgentTaskStatus, ControlOwnershipMode};
    use tokio::{
        io::{BufReader, duplex, split},
        sync::watch,
        time::timeout,
    };

    use super::*;

    fn test_hub() -> Arc<AgentControlHub> {
        let monitors = enumerate_monitors(true);
        AgentControlHub::new(monitors[0].clone(), monitors, true, false, true)
    }

    fn test_server(hub: Arc<AgentControlHub>) -> TelekinMcpServer {
        TelekinMcpServer::new(McpHostTransport::Standalone(hub), "Test MCP")
    }

    fn rpc_request(id: u64, method: &str, params: Value) -> Value {
        json!({"id": id, "jsonrpc": "2.0", "method": method, "params": params})
    }

    fn tool_call(id: u64, tool: &str, arguments: Value) -> Value {
        rpc_request(
            id,
            "tools/call",
            json!({"name": tool, "arguments": arguments}),
        )
    }

    fn text_payload(result: &Value) -> Value {
        let text = result["content"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["type"] == "text")
            .unwrap()["text"]
            .as_str()
            .unwrap();
        serde_json::from_str(text).unwrap()
    }

    async fn stdio_request(
        reader: &mut (impl AsyncBufRead + Unpin),
        writer: &mut (impl AsyncWrite + Unpin),
        request: Value,
    ) -> Value {
        writer
            .write_all(format!("{request}\n").as_bytes())
            .await
            .unwrap();
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        let response: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(response["id"], request["id"]);
        assert_eq!(response["jsonrpc"], "2.0");
        assert!(response.get("result").is_some(), "{response}");
        response["result"].clone()
    }

    async fn call(server: &mut TelekinMcpServer, tool: &str, arguments: Value) -> Value {
        let response = server
            .handle_json_rpc_line(&tool_call(1, tool, arguments).to_string())
            .await
            .unwrap();
        let response: Value = serde_json::from_str(&response).unwrap();
        response["result"].clone()
    }

    #[tokio::test]
    async fn stdio_runs_full_mcp_lifecycle() {
        let hub = test_hub();
        let mut server = test_server(hub.clone());
        let (client, stdio) = duplex(4096);
        let (server_read, server_write) = split(stdio);
        let (client_read, mut writer) = split(client);
        let mut reader = BufReader::new(client_read);
        let server = tokio::spawn(async move {
            server
                .run_stdio(BufReader::new(server_read), server_write)
                .await
                .unwrap();
        });

        timeout(Duration::from_secs(10), async {
            let initialized = stdio_request(&mut reader, &mut writer, rpc_request(1, "initialize", json!({
                "protocolVersion":"2024-11-05", "capabilities":{}, "clientInfo":{"name":"Test", "version":"1"}
            }))).await;
            assert_eq!(initialized["protocolVersion"], PROTOCOL_VERSION);
            assert_eq!(initialized["capabilities"]["tools"], json!({}));
            assert_eq!(initialized["serverInfo"]["name"], "telekin-mcp");
            writer.write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n").await.unwrap();
            let list = stdio_request(&mut reader, &mut writer, rpc_request(2, "tools/list", json!({}))).await;
            let tools = list["tools"].as_array().unwrap();
            assert_eq!(tools.len(), 12);
            for (definition, tool) in tools.iter().zip(Tool::ALL) {
                assert_eq!(definition["name"], tool.name());
                assert_eq!(definition["inputSchema"]["type"], "object");
                assert!(definition["inputSchema"]["properties"].is_object());
            }

            let acquired = stdio_request(&mut reader, &mut writer, tool_call(3, "desktop_acquire_control", json!({"goal":"Check the synthetic desktop"}))).await;
            assert_eq!(acquired["isError"], false);
            let acquired = text_payload(&acquired);
            assert_eq!(acquired["ownership"]["mode"], "external_agent");
            assert_eq!(acquired["ownership"]["active_actor"], "Test MCP");

            let observed = stdio_request(&mut reader, &mut writer, tool_call(4, "desktop_observe", json!({"mode":"hybrid","max_edge":320}))).await;
            assert_eq!(observed["isError"], false);
            assert_eq!(observed["content"].as_array().unwrap().len(), 2);
            let image = &observed["content"][0];
            assert_eq!(image["type"], "image");
            assert_eq!(image["mimeType"], "image/jpeg");
            assert!(image["data"].as_str().unwrap().starts_with("/9j/"));
            let observed = text_payload(&observed);
            assert_eq!(observed["observation_id"], observed["meta"]["observation_id"]);
            assert!(observed["recommended_channel"].is_string());
            assert!(observed["routing_reason"].is_string());
            assert!(observed["ui_tree"]["elements"].is_array());

            let tree = stdio_request(&mut reader, &mut writer, tool_call(5, "desktop_ui_tree", json!({"max_ui_nodes":32,"ui_timeout_ms":400}))).await;
            assert_eq!(tree["isError"], false);
            assert_eq!(tree["content"].as_array().unwrap().len(), 1);
            let tree = text_payload(&tree);
            let observation_id = &tree["observation_id"];
            let elements = &tree["ui_tree"]["elements"];
            let set = stdio_request(&mut reader, &mut writer, tool_call(6, "desktop_set_element_value", json!({"observation_id":observation_id,"element_id":elements[0]["element_id"],"text":"Travel"}))).await;
            assert_eq!(set["isError"], false, "{set}");
            assert_eq!(text_payload(&set)["outcome"]["status"], "dry_run");
            let click = stdio_request(&mut reader, &mut writer, tool_call(7, "desktop_click_element", json!({"observation_id":observation_id,"element_id":elements[1]["element_id"],"request_id":"click-submit"}))).await;
            assert_eq!(click["isError"], false, "{click}");
            let click = text_payload(&click);
            assert_eq!(click["outcome"]["status"], "dry_run");
            assert_eq!(click["outcome"]["request_id"], "click-submit");

            let progress = stdio_request(&mut reader, &mut writer, tool_call(8, "desktop_report_progress", json!({"progress_percent":75, "phase":"Verifying", "note":"Checked form"}))).await;
            assert_eq!(progress["isError"], false);
            assert_eq!(text_payload(&progress)["report"]["progress_percent"], 75);
            let released = stdio_request(&mut reader, &mut writer, tool_call(9, "desktop_release_control", json!({"summary":"Checked the synthetic form"}))).await;
            assert_eq!(released["isError"], false);
            let released = text_payload(&released);
            assert_eq!(released["report"]["task_id"], acquired["task_id"]);
            assert_eq!(released["report"]["status"], "completed");
            assert_eq!(released["report"]["summary"], "Checked the synthetic form");
            assert_eq!(released["ownership"]["mode"], "human");
            writer.shutdown().await.unwrap();
            server.await.unwrap();
        }).await.unwrap();
    }

    #[tokio::test]
    async fn human_takeover_revokes_the_mcp_lease_until_reenabled() {
        let hub = test_hub();
        let mut server = test_server(hub.clone());
        let goal = json!({"goal":"Inspect the desktop"});
        assert_eq!(
            call(&mut server, "desktop_acquire_control", goal.clone()).await["isError"],
            false
        );
        let tree = text_payload(&call(&mut server, "desktop_ui_tree", json!({})).await);
        let args = json!({"observation_id":tree["observation_id"], "element_id":tree["ui_tree"]["elements"][0]["element_id"]});
        hub.request_human_takeover(Some("Human tester".into()))
            .await;
        let click = call(&mut server, "desktop_click_element", args).await;
        assert_eq!(click["isError"], true);
        assert_eq!(text_payload(&click)["code"], "ownership_changed");
        assert!(server.active_lease_token.is_none());
        let acquire = call(&mut server, "desktop_acquire_control", goal.clone()).await;
        assert_eq!(acquire["isError"], true);
        assert_eq!(text_payload(&acquire)["code"], "permission_denied");
        hub.set_external_agent_allowed(true).await;
        assert_eq!(
            call(&mut server, "desktop_acquire_control", goal).await["isError"],
            false
        );
        server.release_active_lease_if_any().await;
    }

    #[tokio::test]
    async fn builtin_control_blocks_mcp_acquisition() {
        let hub = test_hub();
        let (_, _, _, cancel) = hub
            .begin_builtin_task("Built-in".into(), "Inspect desktop".into(), 5)
            .await
            .unwrap();
        let mut server = test_server(hub.clone());
        let result = call(
            &mut server,
            "desktop_acquire_control",
            json!({"goal":"Use desktop"}),
        )
        .await;
        assert_eq!(result["isError"], true);
        let error = text_payload(&result);
        assert_eq!(error["code"], "controller_busy");
        assert_eq!(error["ownership"]["mode"], "builtin_agent");
        hub.request_human_takeover(None).await;
        assert!(cancel.is_cancelled());
    }

    #[tokio::test]
    async fn stdio_eof_cancels_leases_in_both_backends() {
        let hub = test_hub();
        let (_shutdown_tx, shutdown_rx) = watch::channel(false);
        let (server_stream, client_stream) = duplex(4096);
        let handler = tokio::spawn(handle_ipc_stream(server_stream, hub.clone(), shutdown_rx));
        let ipc = McpHostTransport::Ipc(HostIpcClient::from_stream(client_stream));
        for transport in [McpHostTransport::Standalone(hub.clone()), ipc] {
            let mut server = TelekinMcpServer::new(transport, "EOF tester");
            let request = tool_call(
                1,
                "desktop_acquire_control",
                json!({"goal":"Verify EOF cleanup"}),
            );
            let input = format!("{request}\n");
            let mut output = Vec::new();
            server
                .run_stdio(input.as_bytes(), &mut output)
                .await
                .unwrap();
            let response: Value = serde_json::from_slice(&output).unwrap();
            assert_eq!(response["result"]["isError"], false, "{response}");
            let task_id = text_payload(&response["result"])["task_id"].clone();
            // IPC cleanup runs in the host connection handler when the stream closes.
            let snapshot = timeout(Duration::from_secs(2), async {
                loop {
                    let snapshot = hub.snapshot().await;
                    if snapshot.ownership.mode == ControlOwnershipMode::Human {
                        break snapshot;
                    }
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
            assert!(snapshot.active_task.is_none());
            let report = &snapshot.recent_tasks[0];
            assert_eq!(task_id, report.task_id);
            assert_eq!(report.status, AgentTaskStatus::Cancelled);
            assert!(report.summary.is_some());
        }
        handler.await.unwrap();
    }

    #[tokio::test]
    async fn distinguishes_rpc_errors_and_rejected_tool_actions() {
        let hub = test_hub();
        let mut server = test_server(hub);
        for (request, expected_code) in [
            ("{", -32700),
            ("{}", -32600),
            (
                r#"{"jsonrpc":"2.0","id":"ping","method":"ping","params":true}"#,
                -32602,
            ),
            (r#"{"jsonrpc":"2.0","id":9,"method":"missing"}"#, -32601),
        ] {
            let response = server.handle_json_rpc_line(request).await.unwrap();
            let response: Value = serde_json::from_str(&response).unwrap();
            assert_eq!(response["error"]["code"], expected_code);
        }
        assert!(
            server
                .handle_json_rpc_line(r#"{"jsonrpc":"2.0","method":"ping"}"#)
                .await
                .is_none()
        );
        let missing = call(&mut server, "desktop_acquire_control", json!({})).await;
        assert_eq!(text_payload(&missing)["code"], "invalid_action");
        let acquired = call(
            &mut server,
            "desktop_acquire_control",
            json!({"goal":"Verify tool errors"}),
        )
        .await;
        assert_eq!(acquired["isError"], false);
        let observed = text_payload(&call(&mut server, "desktop_ui_tree", json!({})).await);
        let missing = call(
            &mut server,
            "desktop_click_element",
            json!({"element_id":"missing","observation_id":observed["observation_id"]}),
        )
        .await;
        assert_eq!(missing["isError"], true);
        assert_eq!(
            text_payload(&missing)["outcome"]["error_code"],
            "element_not_found"
        );
        for (tool, args) in [
            (
                "desktop_mouse_action",
                json!({"action":"drag","observation_id":observed["observation_id"],"coord_space":"native_monitor","x":10,"y":10,"to_x":20,"to_y":20}),
            ),
            (
                "desktop_keyboard_action",
                json!({"action":"key_press","code":"Enter"}),
            ),
            (
                "desktop_invoke_element",
                json!({"observation_id":observed["observation_id"], "element_id":"e2","lease_token":text_payload(&acquired)["lease_token"]}),
            ),
        ] {
            let result = call(&mut server, tool, args).await;
            assert_eq!(
                text_payload(&result)["outcome"]["status"],
                "dry_run",
                "{result}"
            );
        }
        let denied = call(&mut server, "desktop_clipboard", json!({"action":"read"})).await;
        assert_eq!(denied["isError"], true);
        assert_eq!(
            text_payload(&denied)["outcome"]["error_code"],
            "permission_denied"
        );
        server.release_active_lease_if_any().await;
    }
}
