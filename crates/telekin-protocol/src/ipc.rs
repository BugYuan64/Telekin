//! 本机 `telekin-host` 与外部 MCP Server（`telekin-mcp`）之间的进程间通信（IPC）契约。
//!
//! 通信采用行分隔 JSON（NDJSON）经 Windows 命名管道（或跨平台回环流）收发，
//! 确保外部 MCP Agent 与人工、内置 Agent 共享同一份权威 `DesktopController` 与三方互斥锁。

use serde::{Deserialize, Serialize};

use crate::agent::{
    AgentActionOutcome, AgentActionRequest, AgentErrorCode, AgentReportSnapshot, AgentTaskReport,
    ControlOwnershipState, HybridObservation, HybridObserveOptions,
};
use crate::signaling::MonitorInfo;

/// Windows 本机默认命名管道地址。
pub const DEFAULT_WINDOWS_IPC_PIPE: &str = r"\\.\pipe\telekin-host-ipc";

/// 单条 IPC NDJSON 消息最大长度限制（16 MiB，足够承载高分辨率观测截图）。
pub const MAX_IPC_LINE_BYTES: usize = 16 * 1024 * 1024;

/// 外部 MCP Server 发送给 `telekin-host` 的本地 IPC 请求。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum HostIpcRequest {
    /// 查询当前三方控制权、任务进度摘要与可用显示器列表。
    GetStatus,
    /// 为外部 MCP Agent 申请独占控制租约（若人工已暂停或内置/另一外部 Agent 占用则拒绝）。
    AcquireControl {
        actor_name: String,
        goal: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_steps: Option<u32>,
    },
    /// 主动归还外部 Agent 控制权至人工，并提交最终操控总结。
    ReleaseControl {
        lease_token: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        summary: Option<String>,
    },
    /// 执行二合一观测（支持 Auto / Hybrid / UiTreeOnly / VisionOnly）。
    Observe {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lease_token: Option<String>,
        #[serde(default)]
        options: HybridObserveOptions,
    },
    /// 使用已持有的外部租约令牌执行原子 GUI 或控件树动作。
    ExecuteAction {
        lease_token: String,
        request: AgentActionRequest,
    },
    /// 外部 MCP Agent 主动向人工界面汇报当前进度百分比、阶段或总结说明。
    ReportProgress {
        lease_token: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        progress_percent: Option<u8>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        phase: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        summary: Option<String>,
    },
}

/// `telekin-host` 返回给外部 MCP Server 的本地 IPC 响应。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HostIpcResponse {
    Status {
        snapshot: AgentReportSnapshot,
        monitors: Vec<MonitorInfo>,
    },
    ControlAcquired {
        lease_token: String,
        task_id: String,
        ownership: ControlOwnershipState,
    },
    ControlReleased {
        ownership: ControlOwnershipState,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        report: Option<AgentTaskReport>,
    },
    Observation(HybridObservation),
    ActionOutcome {
        outcome: AgentActionOutcome,
        ownership: ControlOwnershipState,
    },
    ProgressRecorded {
        report: AgentTaskReport,
    },
    Error {
        code: AgentErrorCode,
        message: String,
        ownership: ControlOwnershipState,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_ipc_messages() {
        let req = HostIpcRequest::AcquireControl {
            actor_name: "codex-mcp".to_string(),
            goal: "检查报销单".to_string(),
            max_steps: Some(15),
        };
        let encoded = serde_json::to_string(&req).expect("serialize ipc req");
        let decoded: HostIpcRequest = serde_json::from_str(&encoded).expect("deserialize ipc req");
        assert_eq!(req, decoded);

        let resp = HostIpcResponse::Error {
            code: AgentErrorCode::ControllerBusy,
            message: "内置 Agent 正在操控中".to_string(),
            ownership: ControlOwnershipState::default(),
        };
        let resp_json = serde_json::to_string(&resp).expect("serialize ipc resp");
        let resp_decoded: HostIpcResponse =
            serde_json::from_str(&resp_json).expect("deserialize ipc resp");
        assert_eq!(resp, resp_decoded);
    }
}
