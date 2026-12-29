//! 面向 AI Agent / Computer-Use 的二合一观测、控件树语义动作、三方互斥控制权与进度总结协议契约。
//!
//! 职责：
//! - 定义与具体传输层（WebRTC / 本地 IPC / MCP Server / 内置 Agent）彻底解耦的二合一观测结构
//!   （压缩图像 + Windows UIA 控件树）、结构化 GUI 动作、确定性回执与任务进度总结；
//! - 定义严格三方互斥控制权状态机（人工 `Human` / 内置 `BuiltinAgent` / 外部 `ExternalAgent`）；
//! - 在协议层强制执行基础边界校验与坐标空间映射，防止异常或失控请求越界注入。

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::control::MouseButtonKind;

/// 单次 Agent 文本输入允许的最大 UTF-16 单元数（与 `telekin-host` 对齐）。
pub const MAX_AGENT_TEXT_UTF16_UNITS: usize = 4096;
/// 单次 Agent 组合快捷键允许的最大物理键数量。
pub const MAX_AGENT_SHORTCUT_KEYS: usize = 8;
/// 单次 Agent 拖拽允许的最大持续时间（毫秒）。
pub const MAX_AGENT_DRAG_DURATION_MS: u32 = 2000;
/// 单次 Agent 主动等待（Wait）允许的最大持续时间（毫秒）。
pub const MAX_AGENT_WAIT_DURATION_MS: u32 = 2000;
/// `request_id` 最大字节长度。
pub const MAX_AGENT_REQUEST_ID_LEN: usize = 128;
/// `element_id` 最大字节长度。
pub const MAX_AGENT_ELEMENT_ID_LEN: usize = 64;
/// 内置 Agent 单次任务默认最大步数。
pub const DEFAULT_BUILTIN_AGENT_MAX_STEPS: u32 = 12;
/// 内置 Agent 单次任务允许的最大步数上限。
pub const MAX_BUILTIN_AGENT_STEPS: u32 = 50;
/// 单个任务汇报保留的最大步骤时间线条数。
pub const MAX_AGENT_REPORT_STEPS: usize = 50;

/// 当前桌面输入控制权归属模式（人工 / 内置 Agent / 外部 MCP Agent 严格三方互斥）。
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ControlOwnershipMode {
    /// 尚未分配控制权。
    Unowned,
    /// 人工远程控制端持有输入控制权（默认模式，拥有最高抢占优先级）。
    #[default]
    Human,
    /// Telekin 主机内置 AI Agent 持有独占控制权。
    BuiltinAgent,
    /// 经本地/远程 MCP Server 接入的外部 AI Agent 持有独占控制权。
    ExternalAgent,
}

impl ControlOwnershipMode {
    /// 判断当前是否由任一 AI Agent（内置或外部）持有桌面控制权。
    pub fn is_agent(self) -> bool {
        matches!(self, Self::BuiltinAgent | Self::ExternalAgent)
    }

    /// 返回适合日志与展示的控制方角色名称。
    pub fn label(self) -> &'static str {
        match self {
            Self::Unowned => "unowned",
            Self::Human => "human",
            Self::BuiltinAgent => "builtin_agent",
            Self::ExternalAgent => "external_agent",
        }
    }
}

fn default_true() -> bool {
    true
}

/// 主机权威发布的三方控制权状态快照。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ControlOwnershipState {
    pub mode: ControlOwnershipMode,
    /// 每次所有权变更或接管严格单调递增的纪元号，用于拒绝旧控制方的迟到动作包。
    pub epoch: u64,
    /// 是否在人工接管后处于 Agent 暂停保护态（阻止外部 Agent 自动重抢）。
    pub agent_paused: bool,
    /// 人工是否允许外部 MCP Agent 申请桌面控制权。
    #[serde(default = "default_true")]
    pub external_agent_allowed: bool,
    /// 当前控制主体标识（人类控制端名称、内置 Agent 模型名或外部 MCP 客户端名称）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_actor: Option<String>,
    /// 当前正在执行任务的唯一标识（空闲时为 `None`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_task_id: Option<String>,
}

impl Default for ControlOwnershipState {
    fn default() -> Self {
        Self {
            mode: ControlOwnershipMode::Human,
            epoch: 1,
            agent_paused: false,
            external_agent_allowed: true,
            active_actor: None,
            active_task_id: None,
        }
    }
}

/// 坐标点所属的坐标系空间。
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ObservationCoordSpace {
    /// 物理显示器原始像素坐标系（向后兼容默认值）。
    #[default]
    NativeMonitor,
    /// 缩放压缩后的观测图像像素坐标系（由主机自动等比映射回物理显示器像素）。
    ObservationImage,
}

/// 二合一观测模式选择。
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ObserveMode {
    /// 智能二合一默认模式：采集精简控件树并附带标注压缩图供模型视觉交叉校验；
    /// 控件树稀疏或超时时自动把推荐通道切为 `Vision`（纯视觉像素定位）。
    #[default]
    Auto,
    /// 强制同时采集压缩截图与精简控件树（图+树打包）。
    Hybrid,
    /// 仅采集精简控件树（不传图像，极省视觉 Token）。
    UiTreeOnly,
    /// 仅采集缩放压缩截图（跳过 UIA 控件树）。
    VisionOnly,
}

/// 观测图像编码格式。
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ObservationImageFormat {
    #[default]
    Jpeg,
    Png,
}

/// Windows UIA 控件树采集健康度状态。
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum UiTreeStatus {
    /// 控件树丰富且健康，优先使用 `element_id` 语义操作。
    Ok,
    /// 节点过少或仅为空壳容器（游戏/自绘/Canvas），建议走视觉坐标。
    Sparse,
    /// UIA 遍历超过超时预算，已优雅降级至视觉截图。
    TimedOut,
    /// 当前窗口无权访问或采集失败（如提权/UAC 窗口）。
    Unavailable,
    /// 本次观测按调用方要求跳过了控件树采集。
    #[default]
    Skipped,
    /// 非 Windows 平台不支持 UIA。
    UnsupportedPlatform,
}

/// 主机推荐或实际使用的操控通道标识。
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ObservationChannelHint {
    UiTree,
    #[default]
    Hybrid,
    Vision,
}

/// 绑定在具体观测帧坐标系中的整型像素点（左上角为 `(0, 0)`）。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentPoint {
    pub x: i32,
    pub y: i32,
}

/// 相对于所采集显示器左上角的整型矩形区域。
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct UiElementRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl UiElementRect {
    /// 返回矩形几何中心点。
    pub fn center(self) -> AgentPoint {
        AgentPoint {
            x: self.x.saturating_add((self.width / 2) as i32),
            y: self.y.saturating_add((self.height / 2) as i32),
        }
    }
}

/// 精简脱敏后的 Windows UIA 交互控件节点。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UiElementNode {
    /// 本次观测内唯一的语义标识（例如 `e1`、`e2`）。
    pub element_id: String,
    /// 标准化控件类型（例如 `Button`、`Edit`、`MenuItem`、`CheckBox`）。
    pub control_type: String,
    /// 控件可见名称（已裁剪控制字符并限制长度）。
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automation_id: Option<String>,
    /// 控件当前文本值；当 `is_password == true` 时恒为 `None`，严禁读取密码。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(default)]
    pub is_password: bool,
    pub enabled: bool,
    #[serde(default)]
    pub focused: bool,
    pub interactive: bool,
    /// 相对所采集物理显示器左上角的原生像素矩形。
    pub rect: UiElementRect,
    /// 若本次观测附带缩放截图，则为对应缩放图中的像素矩形。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_rect: Option<UiElementRect>,
    /// 支持的 UIA 交互模式（例如 `invoke`、`value`、`toggle`）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub patterns: Vec<String>,
}

/// 单次前台窗口 UIA 控件树快照。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct UiTreeSnapshot {
    pub status: UiTreeStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process_id: Option<u32>,
    #[serde(default)]
    pub capture_ms: u32,
    #[serde(default)]
    pub total_visited: u32,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub elements: Vec<UiElementNode>,
}

/// 压缩编码后的观测图像负载（用于发给视觉大模型或 MCP 客户端）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EncodedObservationImage {
    pub format: ObservationImageFormat,
    pub mime_type: String,
    pub width: u32,
    pub height: u32,
    pub source_width: u32,
    pub source_height: u32,
    pub byte_len: usize,
    /// 是否已在图上叠画 Set-of-Mark `[eN]` 控件编号框。
    pub annotated: bool,
    pub data_base64: String,
}

fn default_max_edge() -> u32 {
    1280
}

fn default_jpeg_quality() -> u8 {
    75
}

fn default_max_ui_nodes() -> u16 {
    160
}

fn default_ui_timeout_ms() -> u32 {
    350
}

/// 二合一观测参数配置（支持安全裁剪与默认值）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HybridObserveOptions {
    #[serde(default)]
    pub monitor_index: u32,
    #[serde(default)]
    pub mode: ObserveMode,
    #[serde(default = "default_max_edge")]
    pub max_edge: u32,
    #[serde(default = "default_jpeg_quality")]
    pub quality: u8,
    #[serde(default)]
    pub format: ObservationImageFormat,
    #[serde(default = "default_true")]
    pub annotate_elements: bool,
    #[serde(default = "default_max_ui_nodes")]
    pub max_ui_nodes: u16,
    #[serde(default = "default_ui_timeout_ms")]
    pub ui_timeout_ms: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
}

impl Default for HybridObserveOptions {
    fn default() -> Self {
        Self {
            monitor_index: 0,
            mode: ObserveMode::Auto,
            max_edge: default_max_edge(),
            quality: default_jpeg_quality(),
            format: ObservationImageFormat::Jpeg,
            annotate_elements: true,
            max_ui_nodes: default_max_ui_nodes(),
            ui_timeout_ms: default_ui_timeout_ms(),
            query: None,
        }
    }
}

impl HybridObserveOptions {
    /// 返回经安全边界裁剪后的选项副本。
    pub fn sanitized(&self) -> Self {
        Self {
            monitor_index: self.monitor_index,
            mode: self.mode,
            max_edge: self.max_edge.clamp(320, 3840),
            quality: self.quality.clamp(30, 95),
            format: self.format,
            annotate_elements: self.annotate_elements,
            max_ui_nodes: self.max_ui_nodes.clamp(16, 300),
            ui_timeout_ms: self.ui_timeout_ms.clamp(50, 1500),
            query: self
                .query
                .as_deref()
                .map(str::trim)
                .filter(|q| !q.is_empty())
                .map(|q| q.chars().take(128).collect()),
        }
    }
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
    /// 若已生成压缩图，记录压缩图宽度（未压缩时为 0 或与 `width` 相同）。
    #[serde(default)]
    pub image_width: u32,
    /// 若已生成压缩图，记录压缩图高度（未压缩时为 0 或与 `height` 相同）。
    #[serde(default)]
    pub image_height: u32,
    #[serde(default)]
    pub ui_tree_status: UiTreeStatus,
    #[serde(default)]
    pub recommended_channel: ObservationChannelHint,
    #[serde(default)]
    pub ui_element_count: u32,
}

/// 完整的二合一观测响应（元数据 + 精简控件树 + 按需压缩截图 + 路由建议）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HybridObservation {
    pub meta: ObservationSnapshotMeta,
    pub ui_tree: UiTreeSnapshot,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<EncodedObservationImage>,
    pub recommended_channel: ObservationChannelHint,
    pub routing_reason: String,
}

/// AI Agent 可发出的结构化原子 GUI 动作集合（覆盖视觉坐标与控件树语义双通道）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AgentAction {
    /// 请求对指定显示器采集一帧原生观测快照。
    ScreenshotObserve { monitor_index: u32 },
    /// 请求二合一观测（按需返回精简控件树与缩放压缩截图）。
    ObserveHybrid {
        #[serde(default)]
        options: HybridObserveOptions,
    },
    /// 按观测快照中的控件语义 ID 执行点击（支持 UIA 原生触发与坐标中心回退）。
    ClickElement {
        element_id: String,
        button: MouseButtonKind,
    },
    /// 按观测快照中的控件语义 ID 触发原生 UIA Invoke/Toggle 行为，不支持时回退中心点击。
    InvokeElement { element_id: String },
    /// 按观测快照中的控件语义 ID 填入文本（支持 UIA ValuePattern 与聚焦直输回退）。
    SetElementValue {
        element_id: String,
        text: String,
        #[serde(default)]
        submit: bool,
    },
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
    /// 主动等待界面加载（0..=`MAX_AGENT_WAIT_DURATION_MS` 毫秒），不注入键鼠事件。
    Wait { duration_ms: u32 },
}

/// 携带幂等请求 ID、期望控制权纪元与观测引用的 Agent 动作请求。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct AgentActionRequest {
    pub request_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_control_epoch: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observation_id: Option<u64>,
    #[serde(default)]
    pub coord_space: ObservationCoordSpace,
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
    ElementNotFound,
    OwnershipChanged,
    ControllerBusy,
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
    pub channel_used: Option<ObservationChannelHint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clipboard_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observation: Option<ObservationSnapshotMeta>,
}

/// Agent 任务生命周期状态。
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AgentTaskStatus {
    #[default]
    Idle,
    Running,
    Completed,
    InterruptedByHuman,
    Failed,
    Cancelled,
}

/// 单步 Agent 操控时间线条目（脱敏，供网页/手机端实时展示进度）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentStepRecord {
    pub step_index: u32,
    pub timestamp_ms: u64,
    pub channel: ObservationChannelHint,
    pub action_kind: String,
    pub action_summary: String,
    pub status: String,
    pub detail: String,
}

/// 内置 Agent 与外部 MCP Agent 统一的任务进度与操控总结汇报结构。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentTaskReport {
    pub task_id: String,
    pub source: ControlOwnershipMode,
    pub actor: String,
    pub goal: String,
    pub status: AgentTaskStatus,
    pub started_at_ms: u64,
    pub updated_at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at_ms: Option<u64>,
    pub current_step: u32,
    pub max_steps: u32,
    pub progress_percent: u8,
    pub current_phase: String,
    pub ui_tree_actions: u32,
    pub vision_actions: u32,
    #[serde(default)]
    pub steps: Vec<AgentStepRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

/// 主机推送给前端的控制权、当前任务与近期历史汇总快照。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentReportSnapshot {
    pub ownership: ControlOwnershipState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_task: Option<AgentTaskReport>,
    #[serde(default)]
    pub recent_tasks: Vec<AgentTaskReport>,
}

fn default_builtin_max_steps() -> u32 {
    DEFAULT_BUILTIN_AGENT_MAX_STEPS
}

/// 人类通过控制端发起内置 Agent 任务的参数请求。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BuiltinAgentTaskRequest {
    pub goal: String,
    #[serde(default)]
    pub monitor_index: u32,
    #[serde(default)]
    pub observe_mode: ObserveMode,
    #[serde(default = "default_builtin_max_steps")]
    pub max_steps: u32,
    /// 可选覆盖 OpenAI 兼容 API 基地址（留空则使用被控端环境变量预设）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_base_url: Option<String>,
    /// 可选临时 API Key（仅保留在内存用于本次任务，严禁写入日志、汇报或磁盘）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    /// 可选模型名称（例如 `gpt-4o-mini`、`qwen2.5-vl-72b-instruct`、`ui-tars`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// 干跑校验模式：完整观测、规划并汇报进度与总结，但不注入真实键鼠。
    #[serde(default)]
    pub dry_run: bool,
}

/// 判断某动作是否需要绑定有效观测快照（坐标动作或控件树语义动作）。
pub fn action_requires_observation(action: &AgentAction) -> bool {
    matches!(
        action,
        AgentAction::Move { .. }
            | AgentAction::Click { .. }
            | AgentAction::DoubleClick { .. }
            | AgentAction::Drag { .. }
            | AgentAction::Scroll { .. }
            | AgentAction::ClickElement { .. }
            | AgentAction::InvokeElement { .. }
            | AgentAction::SetElementValue { .. }
    )
}

/// 判断某动作是否属于控件树语义动作。
pub fn action_is_element_targeted(action: &AgentAction) -> bool {
    matches!(
        action,
        AgentAction::ClickElement { .. }
            | AgentAction::InvokeElement { .. }
            | AgentAction::SetElementValue { .. }
    )
}

/// 返回动作的机器可读类型标识与中文摘要（内置 Agent、外部 Hub、审计共用的单一事实来源）。
pub fn action_labels(action: &AgentAction) -> (&'static str, &'static str) {
    match action {
        AgentAction::ScreenshotObserve { .. } => ("screenshot_observe", "采集截图"),
        AgentAction::ObserveHybrid { .. } => ("observe_hybrid", "采集混合观测"),
        AgentAction::ClickElement { .. } => ("click_element", "点击控件"),
        AgentAction::InvokeElement { .. } => ("invoke_element", "触发控件"),
        AgentAction::SetElementValue { .. } => ("set_element_value", "填写控件"),
        AgentAction::Move { .. } => ("move", "移动光标"),
        AgentAction::Click { .. } => ("click", "单击"),
        AgentAction::DoubleClick { .. } => ("double_click", "双击"),
        AgentAction::Drag { .. } => ("drag", "拖拽"),
        AgentAction::Scroll { .. } => ("scroll", "滚动"),
        AgentAction::TypeText { .. } => ("type_text", "输入文本"),
        AgentAction::KeyPress { .. } => ("key_press", "按键"),
        AgentAction::Shortcut { .. } => ("shortcut", "执行组合键"),
        AgentAction::SyncLockKeys { .. } => ("sync_lock_keys", "同步锁定键"),
        AgentAction::ClipboardRead => ("clipboard_read", "读取剪贴板"),
        AgentAction::ClipboardWrite { .. } => ("clipboard_write", "写入剪贴板"),
        AgentAction::ReleaseAll => ("release_all", "释放键鼠"),
        AgentAction::Wait { .. } => ("wait", "等待界面"),
    }
}

/// 返回动作默认采用的观测通道提示（`ObserveHybrid` 执行时由实际观测推荐通道覆盖）。
pub fn action_channel_hint(action: &AgentAction) -> ObservationChannelHint {
    if action_is_element_targeted(action) {
        ObservationChannelHint::UiTree
    } else if matches!(
        action,
        AgentAction::ScreenshotObserve { .. }
            | AgentAction::Move { .. }
            | AgentAction::Click { .. }
            | AgentAction::DoubleClick { .. }
            | AgentAction::Drag { .. }
            | AgentAction::Scroll { .. }
    ) {
        ObservationChannelHint::Vision
    } else {
        ObservationChannelHint::Hybrid
    }
}

/// 返回动作回执状态的字符串标识（报告步骤与审计日志共用）。
pub fn action_status_label(status: AgentActionStatus) -> &'static str {
    match status {
        AgentActionStatus::Observed => "observed",
        AgentActionStatus::Injected => "injected",
        AgentActionStatus::DryRun => "dry_run",
        AgentActionStatus::Rejected => "rejected",
        AgentActionStatus::Interrupted => "interrupted",
        AgentActionStatus::PartiallyInjected => "partially_injected",
    }
}

/// 校验像素点是否严格位于 `[0, width) × [0, height)` 内，拒绝越界坐标而不是静默改写为边缘点击。
pub fn validate_point_in_bounds(
    point: AgentPoint,
    width: u32,
    height: u32,
) -> Result<(), AgentErrorCode> {
    if width == 0 || height == 0 {
        return Err(AgentErrorCode::StaleObservation);
    }
    if point.x < 0
        || point.y < 0
        || (point.x as u64) >= u64::from(width)
        || (point.y as u64) >= u64::from(height)
    {
        return Err(AgentErrorCode::OutOfBoundsTarget);
    }
    Ok(())
}

/// 将压缩图像坐标系中的像素点等比映射到原生显示器坐标系，并在映射前严格校验边界。
pub fn map_observation_point_to_native(
    point: AgentPoint,
    coord_space: ObservationCoordSpace,
    meta: &ObservationSnapshotMeta,
) -> Result<AgentPoint, AgentErrorCode> {
    match coord_space {
        ObservationCoordSpace::NativeMonitor => {
            validate_point_in_bounds(point, meta.width, meta.height)?;
            Ok(point)
        }
        ObservationCoordSpace::ObservationImage => {
            let img_w = if meta.image_width > 0 {
                meta.image_width
            } else {
                meta.width
            };
            let img_h = if meta.image_height > 0 {
                meta.image_height
            } else {
                meta.height
            };
            validate_point_in_bounds(point, img_w, img_h)?;
            if meta.width == 0 || meta.height == 0 {
                return Err(AgentErrorCode::StaleObservation);
            }
            if img_w == meta.width && img_h == meta.height {
                return Ok(point);
            }
            let mapped_x = (((f64::from(point.x) + 0.5) * f64::from(meta.width)) / f64::from(img_w))
                .floor()
                .clamp(0.0, f64::from(meta.width - 1)) as i32;
            let mapped_y = (((f64::from(point.y) + 0.5) * f64::from(meta.height))
                / f64::from(img_h))
            .floor()
            .clamp(0.0, f64::from(meta.height - 1)) as i32;
            Ok(AgentPoint {
                x: mapped_x,
                y: mapped_y,
            })
        }
    }
}

/// 根据控件树快照健康度自动给出路由推荐（确定性第一道判断）。
pub fn recommend_observation_channel(
    mode: ObserveMode,
    ui_tree: &UiTreeSnapshot,
) -> (ObservationChannelHint, String) {
    if mode == ObserveMode::VisionOnly {
        return (
            ObservationChannelHint::Vision,
            "调用方指定仅使用视觉压缩截图".to_string(),
        );
    }
    let interactive_count = ui_tree
        .elements
        .iter()
        .filter(|node| node.interactive && node.enabled)
        .count();
    match ui_tree.status {
        UiTreeStatus::Ok => {
            if mode == ObserveMode::UiTreeOnly {
                (
                    ObservationChannelHint::UiTree,
                    format!("控件树健康（{interactive_count} 个可交互控件），优先使用语义控件 ID 操控"),
                )
            } else {
                (
                    ObservationChannelHint::Hybrid,
                    format!(
                        "控件树健康（{interactive_count} 个可交互控件），优先按 element_id 点击，必要时参考压缩图"
                    ),
                )
            }
        }
        UiTreeStatus::Sparse => (
            ObservationChannelHint::Vision,
            format!("控件树稀疏（仅 {interactive_count} 个可交互控件），自动降级为压缩截图视觉坐标"),
        ),
        UiTreeStatus::TimedOut => (
            ObservationChannelHint::Vision,
            "Windows UIA 控件树采集超时，已自动降级为压缩截图视觉坐标".to_string(),
        ),
        UiTreeStatus::Unavailable | UiTreeStatus::UnsupportedPlatform => (
            ObservationChannelHint::Vision,
            "当前窗口或平台无法提供 UIA 控件树，自动使用压缩截图视觉坐标".to_string(),
        ),
        UiTreeStatus::Skipped => (
            ObservationChannelHint::Vision,
            "本次观测未采集控件树，请使用视觉坐标".to_string(),
        ),
    }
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
        AgentAction::ClickElement { element_id, .. } | AgentAction::InvokeElement { element_id } => {
            let eid = element_id.trim();
            if eid.is_empty() || eid.len() > MAX_AGENT_ELEMENT_ID_LEN {
                return Err((
                    AgentErrorCode::InvalidAction,
                    format!("element_id 长度必须在 1..={MAX_AGENT_ELEMENT_ID_LEN} 之间"),
                ));
            }
        }
        AgentAction::SetElementValue {
            element_id, text, ..
        } => {
            let eid = element_id.trim();
            if eid.is_empty() || eid.len() > MAX_AGENT_ELEMENT_ID_LEN {
                return Err((
                    AgentErrorCode::InvalidAction,
                    format!("element_id 长度必须在 1..={MAX_AGENT_ELEMENT_ID_LEN} 之间"),
                ));
            }
            if text.encode_utf16().count() > MAX_AGENT_TEXT_UTF16_UNITS {
                return Err((
                    AgentErrorCode::InvalidAction,
                    format!("SetElementValue 超出单次 {MAX_AGENT_TEXT_UTF16_UNITS} UTF-16 单元上限"),
                ));
            }
        }
        AgentAction::Drag { duration_ms, .. } => {
            if *duration_ms > MAX_AGENT_DRAG_DURATION_MS {
                return Err((
                    AgentErrorCode::InvalidAction,
                    format!("拖拽时长超出上限 {MAX_AGENT_DRAG_DURATION_MS} ms"),
                ));
            }
        }
        AgentAction::Wait { duration_ms } => {
            if *duration_ms > MAX_AGENT_WAIT_DURATION_MS {
                return Err((
                    AgentErrorCode::InvalidAction,
                    format!("等待时长超出上限 {MAX_AGENT_WAIT_DURATION_MS} ms"),
                ));
            }
        }
        AgentAction::Scroll {
            delta_x, delta_y, ..
        } => {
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
        | AgentAction::ObserveHybrid { .. }
        | AgentAction::Move { .. }
        | AgentAction::Click { .. }
        | AgentAction::DoubleClick { .. }
        | AgentAction::SyncLockKeys { .. }
        | AgentAction::ClipboardRead
        | AgentAction::ReleaseAll => {}
    }

    Ok(())
}

/// 校验内置 Agent 任务参数。
pub fn validate_builtin_task_request(
    req: &BuiltinAgentTaskRequest,
) -> Result<(), (AgentErrorCode, String)> {
    let goal = req.goal.trim();
    if goal.is_empty() || goal.chars().count() > 1000 {
        return Err((
            AgentErrorCode::InvalidAction,
            "任务目标长度必须在 1..=1000 个字符之间".to_string(),
        ));
    }
    if req.max_steps == 0 || req.max_steps > MAX_BUILTIN_AGENT_STEPS {
        return Err((
            AgentErrorCode::InvalidAction,
            format!("最大步数必须在 1..={MAX_BUILTIN_AGENT_STEPS} 之间"),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_agent_requests_and_maps_scaled_observation_points() {
        let req = AgentActionRequest {
            request_id: "req-1".to_string(),
            expected_control_epoch: Some(2),
            observation_id: Some(9),
            coord_space: ObservationCoordSpace::ObservationImage,
            action: AgentAction::Click {
                at: AgentPoint { x: 640, y: 360 },
                button: MouseButtonKind::Left,
            },
        };
        assert!(validate_agent_request(&req).is_ok());
        assert!(action_requires_observation(&req.action));

        let meta = ObservationSnapshotMeta {
            observation_id: 9,
            topology_generation: 1,
            monitor_index: 0,
            left: 0,
            top: 0,
            width: 2560,
            height: 1440,
            captured_at_ms: 100,
            image_width: 1280,
            image_height: 720,
            ui_tree_status: UiTreeStatus::Ok,
            recommended_channel: ObservationChannelHint::Hybrid,
            ui_element_count: 12,
        };
        let mapped = map_observation_point_to_native(
            AgentPoint { x: 640, y: 360 },
            ObservationCoordSpace::ObservationImage,
            &meta,
        )
        .expect("map scaled");
        assert_eq!(mapped, AgentPoint { x: 1281, y: 721 });
        assert_eq!(
            map_observation_point_to_native(
                AgentPoint { x: 1280, y: 360 },
                ObservationCoordSpace::ObservationImage,
                &meta
            ),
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
    fn enforces_element_drag_shortcut_and_text_limits() {
        let bad_el = AgentActionRequest {
            request_id: "req-el".to_string(),
            expected_control_epoch: None,
            observation_id: Some(1),
            coord_space: ObservationCoordSpace::NativeMonitor,
            action: AgentAction::ClickElement {
                element_id: "   ".to_string(),
                button: MouseButtonKind::Left,
            },
        };
        assert_eq!(
            validate_agent_request(&bad_el).unwrap_err().0,
            AgentErrorCode::InvalidAction
        );
        assert!(action_requires_observation(&bad_el.action));
        assert!(action_is_element_targeted(&bad_el.action));

        let too_long_drag = AgentActionRequest {
            request_id: "req-drag".to_string(),
            expected_control_epoch: None,
            observation_id: Some(1),
            coord_space: ObservationCoordSpace::NativeMonitor,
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
            coord_space: ObservationCoordSpace::NativeMonitor,
            action: AgentAction::Shortcut {
                codes: vec!["ControlLeft".to_string(), "ControlLeft".to_string()],
            },
        };
        assert_eq!(
            validate_agent_request(&dup_shortcut).unwrap_err().0,
            AgentErrorCode::InvalidAction
        );
    }

    #[test]
    fn distinguishes_three_way_ownership_and_recommends_channels() {
        assert!(!ControlOwnershipMode::Human.is_agent());
        assert!(ControlOwnershipMode::BuiltinAgent.is_agent());
        assert!(ControlOwnershipMode::ExternalAgent.is_agent());

        let sparse_tree = UiTreeSnapshot {
            status: UiTreeStatus::Sparse,
            ..UiTreeSnapshot::default()
        };
        let (hint, _) = recommend_observation_channel(ObserveMode::Auto, &sparse_tree);
        assert_eq!(hint, ObservationChannelHint::Vision);

        let ok_tree = UiTreeSnapshot {
            status: UiTreeStatus::Ok,
            elements: vec![UiElementNode {
                element_id: "e1".to_string(),
                control_type: "Button".to_string(),
                name: "保存".to_string(),
                automation_id: None,
                value: None,
                is_password: false,
                enabled: true,
                focused: false,
                interactive: true,
                rect: UiElementRect {
                    x: 10,
                    y: 20,
                    width: 80,
                    height: 30,
                },
                image_rect: None,
                patterns: vec!["invoke".to_string()],
            }],
            ..UiTreeSnapshot::default()
        };
        assert_eq!(
            recommend_observation_channel(ObserveMode::UiTreeOnly, &ok_tree).0,
            ObservationChannelHint::UiTree
        );
        assert_eq!(
            recommend_observation_channel(ObserveMode::Auto, &ok_tree).0,
            ObservationChannelHint::Hybrid
        );
    }
}
