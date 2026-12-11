//! 面向 AI Agent / Computer-Use 的无头桌面观测、原子动作与人机接管（HITL）协议契约。
//!
//! 职责：
//! - 定义与具体传输层（WebRTC / 本地 IPC / 未来 MCP Server）彻底解耦的观测元数据、结构化 GUI 动作、
//!   确定性执行回执与人机控制权状态机（`ControlOwnershipState`）；
//! - 在协议层强制执行基础边界校验（请求 ID、文本长度、快捷键数量、拖拽时长与像素目标合法性），
//!   防止异常或失控的 Agent 请求越界注入。

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::control::MouseButtonKind;

/// 单次 Agent 文本输入允许的最大 UTF-16 单元数（与 `telekin-host` 对齐）。
pub const MAX_AGENT_TEXT_UTF16_UNITS: usize = 4096;
/// 单次 Agent 组合快捷键允许的最大物理键数量。
pub const MAX_AGENT_SHORTCUT_KEYS: usize = 8;
/// 单次 Agent 拖拽允许的最大持续时间（毫秒）。
pub const MAX_AGENT_DRAG_DURATION_MS: u32 = 2000;
/// `request_id` 最大字节长度。
pub const MAX_AGENT_REQUEST_ID_LEN: usize = 128;

/// 当前桌面输入控制权归属模式。
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ControlOwnershipMode {
    /// 尚未分配控制权。
    Unowned,
    /// 人类远程控制端持有输入控制权（默认兼容模式）。
    #[default]
    Human,
    /// AI Agent 持有可撤销租约控制权，人类可随时一键接管并释放全部按键。
    Agent,
}

/// 主机权威发布的人机控制权状态快照。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ControlOwnershipState {
    pub mode: ControlOwnershipMode,
    /// 每次所有权变更或接管严格单调递增的纪元号，用于拒绝旧控制方的迟到动作包。
    pub epoch: u64,
    /// Agent 是否处于被人类暂停/接管状态（需显式重新授权才可恢复）。
    pub agent_paused: bool,
    /// 当前控制主体标识（人类控制端名称或 Agent 标识）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_actor: Option<String>,
}

impl Default for ControlOwnershipState {
    fn default() -> Self {
        Self {
            mode: ControlOwnershipMode::Human,
            epoch: 1,
            agent_paused: false,
            active_actor: None,
        }
    }
}

/// 绑定在具体观测帧图像坐标系中的整型像素点（以所引用观测图左上角为 `(0, 0)`）。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentPoint {
    pub x: i32,
    pub y: i32,
}

/// 单次无头屏幕观测帧的结构化元数据（图像像素由宿主层按需编码/附带，避免日志泄漏）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ObservationSnapshotMeta {
    pub observation_id: u64,
    pub topology_generation: u64,
    pub monitor_index: u32,
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    pub captured_at_ms: u64,
}

/// AI Agent 可发出的结构化原子 GUI 动作集合。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AgentAction {
    /// 请求对指定显示器采集一帧新鲜观测快照。
    ScreenshotObserve { monitor_index: u32 },
    /// 移动光标到所引用观测图的像素坐标。
    Move { at: AgentPoint },
    /// 在所引用观测图的像素坐标执行单击。
    Click {
        at: AgentPoint,
        button: MouseButtonKind,
    },
    /// 在所引用观测图的像素坐标执行双击。
    DoubleClick {
        at: AgentPoint,
        button: MouseButtonKind,
    },
    /// 从起点拖拽到终点（持续时长受 `MAX_AGENT_DRAG_DURATION_MS` 限制，期间可被人类接管中断）。
    Drag {
        from: AgentPoint,
        to: AgentPoint,
        button: MouseButtonKind,
        duration_ms: u32,
    },
    /// 在目标点滚动滚轮（遵循浏览器增量约定：正 `delta_y` 向下，正 `delta_x` 向右）。
    Scroll {
        at: AgentPoint,
        delta_x: f64,
        delta_y: f64,
    },
    /// 通过 Unicode 键入文本（不覆盖剪贴板）。
    TypeText { text: String },
    /// 单次按下并释放物理键（Web `KeyboardEvent.code` 命名）。
    KeyPress { code: String },
    /// 执行组合快捷键（最多 `MAX_AGENT_SHORTCUT_KEYS` 个互异按键）。
    Shortcut { codes: Vec<String> },
    /// 同步大小写/数字/滚动锁定键状态。
    SyncLockKeys {
        caps_lock: bool,
        num_lock: bool,
        scroll_lock: bool,
    },
    /// 读取主机当前剪贴板文本（受宿主权限策略门控）。
    ClipboardRead,
    /// 写入主机剪贴板文本（受宿主权限策略门控）。
    ClipboardWrite { text: String },
    /// 强制释放当前所有按住的键鼠状态。
    ReleaseAll,
}

/// 携带幂等请求 ID、期望控制权纪元与观测引用的 Agent 动作请求。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AgentActionRequest {
    pub request_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_control_epoch: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observation_id: Option<u64>,
    pub action: AgentAction,
}

/// Agent 动作确定性执行状态。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AgentActionStatus {
    Observed,
    Injected,
    DryRun,
    Rejected,
    Interrupted,
    PartiallyInjected,
}

/// 面向程序化决策的稳定机器错误码。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AgentErrorCode {
    InvalidAction,
    StaleObservation,
    OutOfBoundsTarget,
    OwnershipChanged,
    PermissionDenied,
    RateLimited,
    UnsupportedPlatform,
    CaptureUnavailable,
    InjectionFailed,
}

/// 主机返回给 Agent / 控制端的结构化执行回执。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentActionOutcome {
    pub request_id: String,
    pub status: AgentActionStatus,
    pub control_epoch: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<AgentErrorCode>,
    pub message: String,
    pub events_accepted: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clipboard_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observation: Option<ObservationSnapshotMeta>,
}

/// 判断某动作是否需要坐标点（从而依赖有效观测图像尺寸边界）。
pub fn action_requires_observation(action: &AgentAction) -> bool {
    matches!(
        action,
        AgentAction::Move { .. }
            | AgentAction::Click { .. }
            | AgentAction::DoubleClick { .. }
            | AgentAction::Drag { .. }
            | AgentAction::Scroll { .. }
    )
}

/// 校验像素点是否严格位于 `[0, width) × [0, height)` 内，拒绝越界坐标而不是静默改写为边缘点击。
pub fn validate_point_in_bounds(point: AgentPoint, width: u32, height: u32) -> Result<(), AgentErrorCode> {
    if width == 0 || height == 0 {
        return Err(AgentErrorCode::StaleObservation);
    }
    if point.x < 0 || point.y < 0 || (point.x as u64) >= u64::from(width) || (point.y as u64) >= u64::from(height) {
        return Err(AgentErrorCode::OutOfBoundsTarget);
    }
    Ok(())
}

/// 对 Agent 动作请求执行无平台依赖的纯协议格式与安全上限校验。
pub fn validate_agent_request(req: &AgentActionRequest) -> Result<(), (AgentErrorCode, String)> {
    let rid = req.request_id.trim();
    if rid.is_empty() || rid.len() > MAX_AGENT_REQUEST_ID_LEN {
        return Err((
            AgentErrorCode::InvalidAction,
            format!("request_id 长度必须在 1..={MAX_AGENT_REQUEST_ID_LEN} 之间"),
        ));
    }

    match &req.action {
        AgentAction::Drag { duration_ms, .. } => {
            if *duration_ms > MAX_AGENT_DRAG_DURATION_MS {
                return Err((
                    AgentErrorCode::InvalidAction,
                    format!("拖拽时长超出上限 {MAX_AGENT_DRAG_DURATION_MS} ms"),
                ));
            }
        }
        AgentAction::Scroll { delta_x, delta_y, .. } => {
            if !delta_x.is_finite() || !delta_y.is_finite() {
                return Err((
                    AgentErrorCode::InvalidAction,
                    "滚轮增量必须为有限数值".to_string(),
                ));
            }
        }
        AgentAction::TypeText { text } => {
            if text.is_empty() {
                return Err((
                    AgentErrorCode::InvalidAction,
                    "TypeText 内容不能为空".to_string(),
                ));
            }
            if text.encode_utf16().count() > MAX_AGENT_TEXT_UTF16_UNITS {
                return Err((
                    AgentErrorCode::InvalidAction,
                    format!("TypeText 超出单次 {MAX_AGENT_TEXT_UTF16_UNITS} UTF-16 单元上限"),
                ));
            }
        }
        AgentAction::KeyPress { code } => {
            if code.trim().is_empty() {
                return Err((
                    AgentErrorCode::InvalidAction,
                    "KeyPress 键码不能为空".to_string(),
                ));
            }
        }
        AgentAction::Shortcut { codes } => {
            if codes.is_empty() || codes.len() > MAX_AGENT_SHORTCUT_KEYS {
                return Err((
                    AgentErrorCode::InvalidAction,
                    format!("Shortcut 按键数量必须在 1..={MAX_AGENT_SHORTCUT_KEYS} 之间"),
                ));
            }
            let unique: HashSet<&str> = codes.iter().map(String::as_str).collect();
            if unique.len() != codes.len() || codes.iter().any(|c| c.trim().is_empty()) {
                return Err((
                    AgentErrorCode::InvalidAction,
                    "Shortcut 必须包含非空且互异的键码".to_string(),
                ));
            }
        }
        AgentAction::ClipboardWrite { text } => {
            if text.encode_utf16().count() > MAX_AGENT_TEXT_UTF16_UNITS * 4 {
                return Err((
                    AgentErrorCode::InvalidAction,
                    "ClipboardWrite 文本超出安全长度限制".to_string(),
                ));
            }
        }
        AgentAction::ScreenshotObserve { .. }
        | AgentAction::Move { .. }
        | AgentAction::Click { .. }
        | AgentAction::DoubleClick { .. }
        | AgentAction::SyncLockKeys { .. }
        | AgentAction::ClipboardRead
        | AgentAction::ReleaseAll => {}
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_agent_requests_and_rejects_out_of_bounds_points() {
        let req = AgentActionRequest {
            request_id: "req-1".to_string(),
            expected_control_epoch: Some(2),
            observation_id: Some(9),
            action: AgentAction::Click {
                at: AgentPoint { x: 640, y: 360 },
                button: MouseButtonKind::Left,
            },
        };
        assert!(validate_agent_request(&req).is_ok());
        assert!(action_requires_observation(&req.action));
        assert!(validate_point_in_bounds(AgentPoint { x: 640, y: 360 }, 1280, 720).is_ok());
        assert_eq!(
            validate_point_in_bounds(AgentPoint { x: 1280, y: 360 }, 1280, 720),
            Err(AgentErrorCode::OutOfBoundsTarget)
        );
        assert_eq!(
            validate_point_in_bounds(AgentPoint { x: -1, y: 0 }, 1280, 720),
            Err(AgentErrorCode::OutOfBoundsTarget)
        );

        let serialized = serde_json::to_string(&req).expect("serialize");
        let parsed: AgentActionRequest = serde_json::from_str(&serialized).expect("deserialize");
        assert_eq!(req, parsed);
    }

    #[test]
    fn enforces_drag_shortcut_and_text_limits() {
        let too_long_drag = AgentActionRequest {
            request_id: "req-drag".to_string(),
            expected_control_epoch: None,
            observation_id: Some(1),
            action: AgentAction::Drag {
                from: AgentPoint { x: 0, y: 0 },
                to: AgentPoint { x: 10, y: 10 },
                button: MouseButtonKind::Left,
                duration_ms: MAX_AGENT_DRAG_DURATION_MS + 1,
            },
        };
        assert_eq!(
            validate_agent_request(&too_long_drag).unwrap_err().0,
            AgentErrorCode::InvalidAction
        );

        let dup_shortcut = AgentActionRequest {
            request_id: "req-sc".to_string(),
            expected_control_epoch: None,
            observation_id: None,
            action: AgentAction::Shortcut {
                codes: vec!["ControlLeft".to_string(), "ControlLeft".to_string()],
            },
        };
        assert_eq!(
            validate_agent_request(&dup_shortcut).unwrap_err().0,
            AgentErrorCode::InvalidAction
        );
    }
}
