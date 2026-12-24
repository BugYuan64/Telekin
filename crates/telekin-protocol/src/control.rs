//! WebRTC DataChannel 控制与同步消息定义。
//!
//! 职责：
//! - 区分高频低延迟指针通道 (`pointer`) 与可靠有序控制通道 (`control`)；
//! - 统一键鼠、触控、快捷键、双向剪贴板、画质调节与主机遥测的数据结构。

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::pairing::random_token_b64;
use crate::agent::{
    AgentActionOutcome, AgentActionRequest, AgentReportSnapshot, AgentTaskReport,
    BuiltinAgentTaskRequest, ControlOwnershipState,
};
use crate::quality::QualityTier;

/// 指针 DataChannel 名称（配置为无序、零重传，优先保证最新光标位置）。
pub const POINTER_CHANNEL_LABEL: &str = "pointer";

/// 控制 DataChannel 名称（配置为可靠有序，用于按键、点击、剪贴板与参数控制）。
pub const CONTROL_CHANNEL_LABEL: &str = "control";

/// 高精度媒体裸流 DataChannel 名称（用于 H.264 4:4:4 / H.265 10-bit HDR10 / AV1 二进制分片帧）。
pub const MEDIA_CHANNEL_LABEL: &str = "media_raw";
/// 可靠传输视频关键帧的独立通道。
pub const MEDIA_KEYFRAME_CHANNEL_LABEL: &str = "media_key";

/// 远程文件传输二进制分片 DataChannel 名称（可靠有序）。
pub const FILE_CHANNEL_LABEL: &str = "file_transfer";

/// 麦克风上行音频 DataChannel 名称（16kHz 单声道 16-bit PCM，20ms 帧，无序低延迟）。
pub const MIC_UPLINK_CHANNEL_LABEL: &str = "mic_up";
/// 麦克风上行采样率（Hz）。
pub const MIC_UPLINK_SAMPLE_RATE: u32 = 16_000;
/// 麦克风上行声道数（单声道）。
pub const MIC_UPLINK_CHANNELS: u16 = 1;
/// 麦克风上行位深。
pub const MIC_UPLINK_BITS_PER_SAMPLE: u16 = 16;
/// 单个上行 PCM 帧时长（毫秒）。
pub const MIC_UPLINK_FRAME_MS: u32 = 20;
/// 单个 20ms 上行 PCM 帧字节数（16000 * 0.02 * 2）。
pub const MIC_UPLINK_FRAME_BYTES: usize = 640;
/// 单个上行帧允许的最大字节数（网络异常保护）。
pub const MIC_UPLINK_MAX_FRAME_BYTES: usize = 4096;

/// 单台主机允许挂载的虚拟显示器上限。
pub const MAX_VIRTUAL_MONITORS: u32 = 4;

/// 单帧多点触控协议允许携带的最大并发触点数（与 Windows 触控注入上限对齐）。
pub const MAX_TOUCH_POINTS: usize = 10;

/// 单台主机同时允许挂载的虚拟 XInput 手柄槽位上限（与 XInput 4 手柄规范对齐）。
pub const MAX_GAMEPAD_SLOTS: u8 = 4;

/// 剪贴板富文本 HTML 最大 UTF-8 字节数（512 KiB）。
pub const MAX_CLIPBOARD_HTML_BYTES: usize = 512 * 1024;

/// 剪贴板 PNG 图片 Base64 编码后最大长度（约 3 MiB，对应约 2.25 MiB 原始 PNG）。
pub const MAX_CLIPBOARD_IMAGE_BASE64_BYTES: usize = 3 * 1024 * 1024;

/// 主机端可用音频播放/虚拟声卡设备信息。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AudioDeviceInfo {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub is_default: bool,
    #[serde(default)]
    pub is_virtual: bool,
}

/// 远程音频回采与回声/响度处理策略。
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AudioProcessingMode {
    /// 原声立体声直通（适合音乐与游戏，关闭降噪与动态压缩）。
    #[default]
    RawStereo,
    /// 语音清晰与防回声策略（高通滤波 + 频域降噪 + 防回啸限制）。
    VoiceAec,
    /// 夜间动态响度均衡（压缩极端音量波动，避免突发爆音）。
    NightNormalize,
}

/// 标准 XInput 虚拟手柄瞬时状态快照（对应 `XUSB_REPORT` 位掩码与轴范围）。
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct GamepadState {
    pub slot: u8,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub seq: u32,
    pub buttons: u16,
    pub left_trigger: u8,
    pub right_trigger: u8,
    pub thumb_lx: i16,
    pub thumb_ly: i16,
    pub thumb_rx: i16,
    pub thumb_ry: i16,
}

/// 多点触控帧的状态阶段。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TouchEventPhase {
    Down,
    Move,
    Up,
    Cancel,
}

/// 单个归一化多点触控点描述（坐标 `0.0..=1.0`，压力与接触半径可选）。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct TouchPoint {
    pub id: u32,
    pub x: f64,
    pub y: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pressure: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius_x: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius_y: Option<f32>,
}

/// 远程文件传输遇到目标同名文件时的冲突处理策略。
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FileConflictPolicy {
    #[default]
    Rename,
    Overwrite,
    Skip,
}

/// 被控端本机接入确认流程状态。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ConsentStatus {
    Pending,
    Approved,
    Rejected,
}

/// 视频编解码器类型。
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum VideoCodec {
    #[default]
    H264,
    H265,
    Av1,
}

/// 色度子采样格式（4:2:0 兼顾全平台兼容，4:4:4 保留彩色小字与细线全像素锐度）。
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ChromaSubsampling {
    #[default]
    Yuv420,
    Yuv444,
}

/// 视频色彩位深与动态范围。
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ColorDepth {
    #[default]
    Bit8,
    Bit10Hdr10,
}

/// 媒体传输管线模式：标准 WebRTC RTP (`<video>`) 或高精度二进制 DataChannel (`WebCodecs`)。
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum MediaTransportMode {
    #[default]
    #[serde(rename = "webrtc_rtp")]
    WebRtcRtp,
    #[serde(rename = "webcodecs_dc")]
    WebCodecsDataChannel,
}

/// Windows 被控端当前进程运行权限层级。
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PrivilegeLevel {
    #[default]
    StandardUser,
    ElevatedAdmin,
    SystemService,
}

/// 被控端隐私黑屏当前状态。
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PrivacyScreenMode {
    #[default]
    Off,
    DwmCurtain,
    VirtualDisplayOnly,
}

/// 虚拟显示器控制指令（动态分辨率/刷新率切换与拓扑恢复）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum VirtualDisplayCommand {
    /// 调整指定显示器的分辨率与刷新率（适用于已安装的 IddCx 虚拟显示器或物理屏）。
    ApplyMode {
        monitor_index: u32,
        width: u32,
        height: u32,
        refresh_hz: u32,
    },
    /// 恢复本会话变更前的原始显示拓扑与分辨率。
    RestoreAll,
    /// 重新枚举显示器并向控制端刷新功能状态。
    RefreshTopology,
    /// 创建并挂载新的虚拟显示器。
    CreateVirtualDisplay {
        width: u32,
        height: u32,
        refresh_hz: u32,
    },
    /// 移除并卸载指定的虚拟显示器。
    RemoveVirtualDisplay { monitor_index: u32 },
}

/// 被控端阶段三高级能力与实时状态快照（经 `control` 通道推送给控制端）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HostFeatureState {
    pub privilege_level: PrivilegeLevel,
    pub can_send_sas: bool,
    pub privacy_screen: PrivacyScreenMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub virtual_display_driver: Option<String>,
    pub virtual_monitor_count: u32,
    #[serde(default)]
    pub max_virtual_monitors: u32,
    #[serde(default)]
    pub auto_restore_display_on_disconnect: bool,
    pub active_codec: VideoCodec,
    pub active_chroma: ChromaSubsampling,
    pub active_color_depth: ColorDepth,
    pub active_transport: MediaTransportMode,
    pub supported_codecs: Vec<VideoCodec>,
    pub supports_yuv444: bool,
    pub supports_hdr10: bool,
    #[serde(default)]
    pub supports_multi_touch: bool,
    #[serde(default)]
    pub max_touch_points: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture_pixel_format: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_backend: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_adapter: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub codec_policy_notes: Vec<String>,
    #[serde(default)]
    pub supports_gamepad: bool,
    #[serde(default)]
    pub max_gamepads: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gamepad_driver: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub audio_devices: Vec<AudioDeviceInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_audio_device_id: Option<String>,
    #[serde(default)]
    pub audio_processing_mode: AudioProcessingMode,
    #[serde(default)]
    pub host_audio_muted: bool,
}

/// 鼠标按键枚举。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MouseButtonKind {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

/// 剪贴板来源标识，用于辅助调试与防回环追踪。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ClipboardSource {
    Host,
    Client,
}

/// 远端 Windows 系统光标形态分类，供控制端同步原生 CSS 光标并避免双光标重影。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CursorShapeKind {
    Default,
    Text,
    Pointer,
    Move,
    Wait,
    Progress,
    Crosshair,
    EwResize,
    NsResize,
    NwseResize,
    NeswResize,
    NotAllowed,
    Hidden,
}

/// 主机光标位图资产：控制端据此按系统真实外观、真实热点绘制远端光标。
///
/// 位图取自被控端当前光标精灵（含自定义光标主题与"辅助功能 → 鼠标指针大小"），
/// 仅在形状或外观变化时下发一次；老客户端忽略该字段，继续按 [`CursorShapeKind`] 绘制内置光标。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CursorAsset {
    /// 位图宽度（被控端物理像素，与串流画面同尺度）。
    pub width: u16,
    /// 位图高度（被控端物理像素）。
    pub height: u16,
    /// 热点相对位图左上角的 X 偏移（物理像素）。
    pub hotspot_x: i16,
    /// 热点相对位图左上角的 Y 偏移（物理像素）。
    pub hotspot_y: i16,
    /// RGBA 编码的 PNG 位图（base64），保留系统光标 Alpha 通道。
    pub png_base64: String,
}

/// 运行时串流画质与设备参数调整请求。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StreamConfig {
    /// 目标视频帧率（被控端会裁剪到 `5..=120` 合理区间）。
    pub fps: u32,
    /// 目标视频码率（kbps，被控端裁剪到 `300..=50000` 区间）。
    pub bitrate_kbps: u32,
    /// 画质档位（可选，省略时兼容旧客户端并按默认编码速度优先处理）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality_tier: Option<QualityTier>,
    /// 切换目标显示器索引（省略则保持当前显示器）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monitor_index: Option<u32>,
    /// 动态启停音频推流（省略则保持不变）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_enabled: Option<bool>,
    /// 期望输出最大宽度（用于手机弱网等比缩放，省略则使用原分辨率或当前配置）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_width: Option<u32>,
    /// 目标视频编解码器（省略则保持当前编码器）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codec: Option<VideoCodec>,
    /// 目标色度采样格式（省略则保持当前配置）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chroma: Option<ChromaSubsampling>,
    /// 目标位深/动态范围（省略则保持当前配置）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color_depth: Option<ColorDepth>,
    /// 媒体传输模式（4:4:4 / HEVC / AV1 / HDR10 时切换至 `webcodecs_dc`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transport_mode: Option<MediaTransportMode>,
    /// 是否将 Windows 光标画入视频。false 由客户端绘制，避免每帧复制约 8MB 的全高清画面。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embed_cursor: Option<bool>,
    /// 指定被控端音频回采设备 ID（空字符串表示恢复系统默认播放设备，省略则保持当前设备）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_device_id: Option<String>,
    /// 指定音频处理/防回声策略（省略则保持当前策略）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_processing_mode: Option<AudioProcessingMode>,
    /// 是否静音被控端本地物理扬声器输出（配合虚拟声卡或静音守卫，断开后自动恢复）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mute_host_audio: Option<bool>,
}

fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

/// 高频无序 `pointer` DataChannel 消息。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PointerMessage {
    /// 鼠标移动到屏幕归一化坐标 `(x, y)`，范围 `0.0..=1.0`。
    MouseMove {
        x: f64,
        y: f64,
        /// 单调递增的移动序号，旧客户端未提供时为零。
        #[serde(default, skip_serializing_if = "is_zero_u32")]
        seq: u32,
    },
    /// 指针锁定模式下的鼠标相对像素位移增量 `(dx, dy)`（用于 3D/FPS 视角与无限拖动）。
    MouseMoveRelative {
        dx: f64,
        dy: f64,
        /// 单调递增的移动序号，旧客户端未提供时为零。
        #[serde(default, skip_serializing_if = "is_zero_u32")]
        seq: u32,
    },
    /// 独立于视频帧同步归一化光标位置、形态和可见性。
    CursorState {
        x: f64,
        y: f64,
        shape: CursorShapeKind,
        visible: bool,
    },
    /// 滚轮滚动增量（正值向下/向右，遵循标准像素增量并在被控端映射为 Win32 方向）。
    MouseWheel { delta_x: f64, delta_y: f64 },
    /// 高频多点触控移动帧（无序零重传，主机端按 `seq` 合并至最新多指快照）。
    TouchMove {
        #[serde(default, skip_serializing_if = "is_zero_u32")]
        seq: u32,
        points: Vec<TouchPoint>,
    },
    /// 高频 XInput 手柄状态帧（无序零重传，主机端按槽位与 `seq` 合并最新摇杆/按键状态）。
    GamepadState(GamepadState),
}

/// 可靠有序 `control` DataChannel 消息。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ControlMessage {
    /// 鼠标按键按下或抬起；可选附带最新归一化坐标，确保移动端点击先定位再触发。
    MouseButton {
        button: MouseButtonKind,
        pressed: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        x: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        y: Option<f64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seq: Option<u32>,
    },
    /// 可靠有序多点触控状态转换事件（按下、抬起、取消等，避免丢包造成触点卡死）。
    TouchEvent {
        #[serde(default, skip_serializing_if = "is_zero_u32")]
        seq: u32,
        phase: TouchEventPhase,
        points: Vec<TouchPoint>,
    },
    /// 单个键盘按键按下或抬起（使用 Web 标准 `KeyboardEvent.code` 物理键码）。
    KeyEvent { code: String, pressed: bool },
    /// 释放当前所有按住的按键（失焦或断连时调用防止卡键）。
    ReleaseAllKeys,
    /// 一键发送组合快捷键（例如 `["ControlLeft", "KeyC"]`、`["MetaLeft", "KeyD"]`）。
    Shortcut { codes: Vec<String> },
    /// 直接向远端系统注入 Unicode 文本（基于 Win32 `KEYEVENTF_UNICODE`，不覆盖远端剪贴板）。
    TextInput { text: String },
    /// 同步控制端与被控端的大小写/数字/滚动锁定键状态，防止中英文输入大小写颠倒。
    LockKeysSync {
        caps_lock: bool,
        num_lock: bool,
        scroll_lock: bool,
    },
    /// 被控端推送当前 Windows 系统光标形态变化，并附带可选的真实光标位图。
    CursorShape {
        shape: CursorShapeKind,
        /// 光标位图资产（形状或外观变化时附带；省略表示沿用客户端已缓存的位图）。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        asset: Option<CursorAsset>,
    },
    /// 双向剪贴板同步（支持纯文本、HTML 富文本及 PNG 图片）。
    ClipboardSync {
        text: String,
        seq: u64,
        source: ClipboardSource,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        html: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        image_png_base64: Option<String>,
    },
    /// 动态更新串流帧率、码率、显示器、编解码与色度参数。
    StreamConfig(StreamConfig),
    /// 控制端主动请求立即发送关键帧（IDR）。
    RequestKeyframe,
    /// 触发被控端安全注意序列（真实 `Ctrl+Alt+Del` SAS，需提权 Windows Service）。
    SendSas,
    /// 启停被控端本地物理屏幕隐私黑屏（对本地旁观者全黑，远端 DXGI 采集正常可见）。
    SetPrivacyScreen { enabled: bool },
    /// 控制被控端虚拟显示器/显示模式与拓扑恢复。
    VirtualDisplayControl { command: VirtualDisplayCommand },
    /// 被控端推送阶段三能力快照（权限级别、隐私黑屏、虚拟屏驱动与编解码状态）。
    HostFeatureState(HostFeatureState),
    /// 被控端对高阶控制指令的明确执行结果反馈（含失败原因或权限指引）。
    FeatureActionResult {
        ok: bool,
        feature: String,
        message: String,
    },
    /// 人类控制端请求立即接管桌面对抗 Agent 动作（撤销 Agent 纪元并释放所有按住按键）。
    RequestHumanTakeover,
    /// 人工显式允许或禁止外部 MCP Agent 申请桌面控制权。
    SetExternalAgentAllowed { allowed: bool },
    /// 人工通过控制端发起主机内置 AI Agent 任务。
    BuiltinAgentStart { request: BuiltinAgentTaskRequest },
    /// 人工取消正在执行的内置 AI Agent 任务。
    BuiltinAgentCancel {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        task_id: Option<String>,
    },
    /// 控制端主动拉取最新的控制权与 Agent 任务汇报快照。
    RequestAgentSnapshot,
    /// 主机广播当前人机控制权状态变更（用于 UI 接管横幅与状态对账）。
    ControlOwnershipChanged(ControlOwnershipState),
    /// 主机推送内置或外部 Agent 的实时步骤进度与最终操控总结。
    AgentTaskUpdate(AgentTaskReport),
    /// 主机推送完整的控制权、当前任务与近期历史任务快照。
    AgentReportSnapshot(AgentReportSnapshot),
    /// 通过受授权可靠通道下发的 Agent 结构化原子动作请求。
    AgentAction { request: AgentActionRequest },
    /// 主机返回的 Agent 动作确定性回执。
    AgentActionOutcome(AgentActionOutcome),
    /// 被控端周期上报的实时性能与编码状态遥测。
    HostTelemetry {
        capture_fps: f32,
        encode_fps: f32,
        encoder: String,
        width: u32,
        height: u32,
        monitor_index: u32,
        audio_active: bool,
        bitrate_kbps: u32,
    },
    /// 控制端发起文件传输请求。
    FileTransferOffer {
        transfer_id: String,
        file_name: String,
        file_size: u64,
        #[serde(default)]
        conflict_policy: FileConflictPolicy,
    },
    /// 被控端接受文件传输并返回起始偏移、落盘文件名与接收目录。
    FileTransferAccept {
        transfer_id: String,
        offset: u64,
        resolved_name: String,
        receive_dir: String,
    },
    /// 被控端通知文件传输已完成或已跳过。
    FileTransferComplete {
        transfer_id: String,
        saved_path: String,
        bytes_written: u64,
        #[serde(default)]
        skipped: bool,
    },
    /// 被控端通知文件传输失败及原因。
    FileTransferError {
        transfer_id: String,
        reason: String,
    },
    /// 控制端取消正在进行的文件传输。
    FileTransferCancel {
        transfer_id: String,
    },
    /// 控制端请求暂停正在进行的文件传输（保留 `.telekin.part` 与已写偏移）。
    FileTransferPause {
        transfer_id: String,
    },
    /// 控制端请求从已落盘偏移恢复暂停的文件传输。
    FileTransferResume {
        transfer_id: String,
    },
    /// 被控端确认文件传输已暂停，并返回权威已落盘字节偏移。
    FileTransferPaused {
        transfer_id: String,
        offset: u64,
    },
    /// 控制端请求插入或拔出指定槽位（0..4）的虚拟 XInput 手柄。
    GamepadConnect {
        slot: u8,
        connected: bool,
    },
    /// 被控端回传游戏触发的手柄双马达震动强度（0..=255）。
    GamepadRumble {
        slot: u8,
        large_motor: u8,
        small_motor: u8,
    },
    /// 控制端请求被控端重新枚举可用音频设备并刷新 `HostFeatureState`。
    RefreshAudioDevices,
    /// 被控端推送本机用户接入确认状态。
    SessionConsentState {
        status: ConsentStatus,
        host_name: String,
        client_name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    /// 应用层端到端 RTT 探测。
    PingControl { ts_ms: u64 },
    /// 应用层端到端 RTT 响应。
    PongControl { ts_ms: u64 },
    /// 超过 SCTP 单消息上限的 control JSON 分片；接收端重组后按原消息处理。
    ControlChunk {
        transfer_id: String,
        index: u32,
        count: u32,
        data: String,
    },
}

/// 控制通道单条 JSON 分片的目标负载上限（低于 SCTP 默认 65536 字节，留出 JSON 包装余量）。
pub const CONTROL_CHUNK_MAX_BYTES: usize = 48 * 1024;
/// 单个分片传输最多允许的帧数。
pub const CONTROL_CHUNK_MAX_COUNT: u32 = 4096;
/// 同时允许重组的最大分片传输数。
pub const CONTROL_CHUNK_MAX_TRANSFERS: usize = 8;
/// 全部分片重组允许占用的最大字节数。
pub const CONTROL_CHUNK_MAX_TOTAL_BYTES: usize = 12 * 1024 * 1024;
/// 分片重组超时时间。
pub const CONTROL_CHUNK_TTL: Duration = Duration::from_secs(10);

/// 将可能超过 SCTP 上限的 ControlMessage 序列化为一条或多条可发送 JSON 文本。
pub fn encode_control_message_frames(message: &ControlMessage) -> Result<Vec<String>, String> {
    let raw = serde_json::to_string(message).map_err(|err| err.to_string())?;
    if raw.len() <= CONTROL_CHUNK_MAX_BYTES {
        return Ok(vec![raw]);
    }
    let transfer_id = random_token_b64(12);
    let mut chunks = Vec::new();
    let mut current = String::new();
    for ch in raw.chars() {
        if !current.is_empty() && current.len() + ch.len_utf8() > CONTROL_CHUNK_MAX_BYTES {
            chunks.push(std::mem::take(&mut current));
        }
        current.push(ch);
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    if chunks.is_empty() || chunks.len() > CONTROL_CHUNK_MAX_COUNT as usize {
        return Err("控制消息分片数量超出协议上限".to_string());
    }
    let count = chunks.len() as u32;
    chunks
        .into_iter()
        .enumerate()
        .map(|(index, data)| {
            serde_json::to_string(&ControlMessage::ControlChunk {
                transfer_id: transfer_id.clone(),
                index: index as u32,
                count,
                data,
            })
            .map_err(|err| err.to_string())
        })
        .collect()
}

struct PendingControlChunks {
    count: u32,
    parts: Vec<Option<String>>,
    bytes: usize,
    created_at: Instant,
}

/// 控制通道分片重组器；非分片消息原样透传。
#[derive(Default)]
pub struct ControlChunkAssembler {
    pending: HashMap<String, PendingControlChunks>,
    total_bytes: usize,
}

impl ControlChunkAssembler {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, message: ControlMessage) -> Option<ControlMessage> {
        self.evict_expired();
        let ControlMessage::ControlChunk {
            transfer_id,
            index,
            count,
            data,
        } = message
        else {
            return Some(message);
        };
        if count == 0
            || count > CONTROL_CHUNK_MAX_COUNT
            || index >= count
            || data.len() > CONTROL_CHUNK_MAX_BYTES
        {
            return None;
        }
        if !self.pending.contains_key(&transfer_id) {
            while self.pending.len() >= CONTROL_CHUNK_MAX_TRANSFERS {
                let Some(oldest) = self
                    .pending
                    .iter()
                    .min_by_key(|(_, entry)| entry.created_at)
                    .map(|(id, _)| id.clone())
                else {
                    break;
                };
                if let Some(entry) = self.pending.remove(&oldest) {
                    self.total_bytes = self.total_bytes.saturating_sub(entry.bytes);
                }
            }
            self.pending.insert(
                transfer_id.clone(),
                PendingControlChunks {
                    count,
                    parts: vec![None; count as usize],
                    bytes: 0,
                    created_at: Instant::now(),
                },
            );
        }
        let entry = self.pending.get_mut(&transfer_id)?;
        if entry.count != count {
            if let Some(entry) = self.pending.remove(&transfer_id) {
                self.total_bytes = self.total_bytes.saturating_sub(entry.bytes);
            }
            return None;
        }
        let slot = entry.parts.get_mut(index as usize)?;
        if slot.is_some() {
            return None;
        }
        entry.bytes = entry.bytes.saturating_add(data.len());
        self.total_bytes = self.total_bytes.saturating_add(data.len());
        *slot = Some(data);
        if self.total_bytes > CONTROL_CHUNK_MAX_TOTAL_BYTES {
            if let Some(entry) = self.pending.remove(&transfer_id) {
                self.total_bytes = self.total_bytes.saturating_sub(entry.bytes);
            }
            return None;
        }
        if !entry.parts.iter().all(Option::is_some) {
            return None;
        }
        let parts = std::mem::take(&mut entry.parts);
        let bytes = entry.bytes;
        self.pending.remove(&transfer_id);
        self.total_bytes = self.total_bytes.saturating_sub(bytes);
        let joined: String = parts.into_iter().flatten().collect();
        serde_json::from_str::<ControlMessage>(&joined).ok()
    }

    fn evict_expired(&mut self) {
        let now = Instant::now();
        let expired: Vec<String> = self
            .pending
            .iter()
            .filter(|(_, entry)| now.duration_since(entry.created_at) > CONTROL_CHUNK_TTL)
            .map(|(id, _)| id.clone())
            .collect();
        for id in expired {
            if let Some(entry) = self.pending.remove(&id) {
                self.total_bytes = self.total_bytes.saturating_sub(entry.bytes);
            }
        }
    }
}

/// 将归一化坐标安全裁剪到 `[0.0, 1.0]`，并对 NaN/无穷大回退到 `0.0`。
pub fn clamp_normalized_coord(value: f64) -> f64 {
    if !value.is_finite() {
        return 0.0;
    }
    value.clamp(0.0, 1.0)
}

/// 清洗并去重多点触控列表：保留每个 `id` 的最新点，裁剪坐标/压力/半径并限制上限为 `MAX_TOUCH_POINTS`。
pub fn sanitize_touch_points(points: &[TouchPoint]) -> Vec<TouchPoint> {
    let mut sanitized: Vec<TouchPoint> = Vec::with_capacity(points.len().min(MAX_TOUCH_POINTS));
    for point in points {
        let cleaned = TouchPoint {
            id: point.id,
            x: clamp_normalized_coord(point.x),
            y: clamp_normalized_coord(point.y),
            pressure: point
                .pressure
                .filter(|v| v.is_finite())
                .map(|v| v.clamp(0.0, 1.0)),
            radius_x: point
                .radius_x
                .filter(|v| v.is_finite())
                .map(|v| v.clamp(0.0, 200.0)),
            radius_y: point
                .radius_y
                .filter(|v| v.is_finite())
                .map(|v| v.clamp(0.0, 200.0)),
        };
        if let Some(existing) = sanitized.iter_mut().find(|item| item.id == cleaned.id) {
            *existing = cleaned;
        } else if sanitized.len() < MAX_TOUCH_POINTS {
            sanitized.push(cleaned);
        }
    }
    sanitized
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{from_value, json, to_value};

    #[test]
    fn pointer_sequences_and_cursor_round_trip() {
        for mut value in [
            json!({"type":"mouse_move","x":0.2,"y":0.4}),
            json!({"type":"mouse_move_relative","dx":1.0,"dy":-2.0}),
        ] {
            for seq in [0, 42] {
                if seq != 0 {
                    value["seq"] = json!(seq);
                }
                let msg: PointerMessage = from_value(value.clone()).unwrap();
                match msg {
                    PointerMessage::MouseMove { seq: n, .. }
                    | PointerMessage::MouseMoveRelative { seq: n, .. } => assert_eq!(n, seq),
                    _ => panic!("expected movement"),
                }
                assert_eq!(to_value(msg).unwrap(), value);
            }
        }
        let cursor = json!({"type":"cursor_state","x":0.0,"y":1.0,"shape":"text","visible":true});
        assert_eq!(
            to_value(from_value::<PointerMessage>(cursor.clone()).unwrap()).unwrap(),
            cursor
        );
    }

    #[test]
    fn optional_button_sequence_and_cursor_config_round_trip() {
        assert_eq!(crate::MEDIA_KEYFRAME_CHANNEL_LABEL, "media_key");
        for seq in [None, Some(0), Some(7)] {
            let msg = ControlMessage::MouseButton {
                button: MouseButtonKind::Left,
                pressed: true,
                x: None,
                y: None,
                seq,
            };
            let value = to_value(&msg).unwrap();
            assert_eq!(value.get("seq").cloned(), seq.map(|n| json!(n)));
            assert_eq!(from_value::<ControlMessage>(value).unwrap(), msg);
        }
        for embed in [None, Some(false), Some(true)] {
            let mut value = json!({"fps":60,"bitrate_kbps":5000});
            if let Some(b) = embed {
                value["embed_cursor"] = json!(b);
            }
            let cfg: StreamConfig = from_value(value.clone()).unwrap();
            assert_eq!(cfg.embed_cursor, embed);
            assert_eq!(to_value(cfg).unwrap(), value);
        }
    }

    #[test]
    fn control_messages_serialize_and_clamp_coords() {
        assert_eq!(clamp_normalized_coord(-0.5), 0.0);
        assert_eq!(clamp_normalized_coord(1.7), 1.0);
        assert_eq!(clamp_normalized_coord(f64::NAN), 0.0);
        assert_eq!(clamp_normalized_coord(0.42), 0.42);

        let clip = ControlMessage::ClipboardSync {
            text: "hello telekin".to_string(),
            seq: 3,
            source: ClipboardSource::Client,
            html: None,
            image_png_base64: None,
        };
        let encoded = serde_json::to_string(&clip).expect("serialize");
        let decoded: ControlMessage = serde_json::from_str(&encoded).expect("deserialize");
        assert_eq!(clip, decoded);

        let rel = PointerMessage::MouseMoveRelative {
            dx: -12.5,
            dy: 7.25,
            seq: 0,
        };
        let rel_decoded: PointerMessage =
            serde_json::from_str(&serde_json::to_string(&rel).expect("serialize rel"))
                .expect("deserialize rel");
        assert_eq!(rel, rel_decoded);

        let text = ControlMessage::TextInput {
            text: "你好 Telekin!".to_string(),
        };
        let text_decoded: ControlMessage =
            serde_json::from_str(&serde_json::to_string(&text).expect("serialize text"))
                .expect("deserialize text");
        assert_eq!(text, text_decoded);

        let locks = ControlMessage::LockKeysSync {
            caps_lock: true,
            num_lock: true,
            scroll_lock: false,
        };
        let locks_decoded: ControlMessage =
            serde_json::from_str(&serde_json::to_string(&locks).expect("serialize locks"))
                .expect("deserialize locks");
        assert_eq!(locks, locks_decoded);

        let cursor = ControlMessage::CursorShape {
            shape: CursorShapeKind::Text,
            asset: None,
        };
        let cursor_decoded: ControlMessage =
            serde_json::from_str(&serde_json::to_string(&cursor).expect("serialize cursor"))
                .expect("deserialize cursor");
        assert_eq!(cursor, cursor_decoded);

        let cursor_asset = CursorAsset {
            width: 32,
            height: 32,
            hotspot_x: 0,
            hotspot_y: 1,
            png_base64: "iVBORw0KGgo=".to_string(),
        };
        let cursor_with_asset = ControlMessage::CursorShape {
            shape: CursorShapeKind::Pointer,
            asset: Some(cursor_asset.clone()),
        };
        let cursor_with_asset_decoded: ControlMessage = serde_json::from_str(
            &serde_json::to_string(&cursor_with_asset).expect("serialize cursor asset"),
        )
        .expect("deserialize cursor asset");
        assert_eq!(cursor_with_asset, cursor_with_asset_decoded);
        // 省略 asset 时必须能从旧格式（无该字段）反序列化，保证版本兼容。
        let legacy: ControlMessage =
            serde_json::from_str(r#"{"type":"cursor_shape","shape":"pointer"}"#)
                .expect("deserialize legacy cursor shape");
        assert_eq!(
            legacy,
            ControlMessage::CursorShape {
                shape: CursorShapeKind::Pointer,
                asset: None,
            }
        );

        let sas = ControlMessage::SendSas;
        let sas_decoded: ControlMessage =
            serde_json::from_str(&serde_json::to_string(&sas).expect("serialize sas"))
                .expect("deserialize sas");
        assert_eq!(sas, sas_decoded);

        let privacy = ControlMessage::SetPrivacyScreen { enabled: true };
        let privacy_decoded: ControlMessage =
            serde_json::from_str(&serde_json::to_string(&privacy).expect("serialize privacy"))
                .expect("deserialize privacy");
        assert_eq!(privacy, privacy_decoded);

        let vdd = ControlMessage::VirtualDisplayControl {
            command: VirtualDisplayCommand::ApplyMode {
                monitor_index: 0,
                width: 2560,
                height: 1440,
                refresh_hz: 120,
            },
        };
        let vdd_decoded: ControlMessage =
            serde_json::from_str(&serde_json::to_string(&vdd).expect("serialize vdd"))
                .expect("deserialize vdd");
        assert_eq!(vdd, vdd_decoded);

        let feature_state = ControlMessage::HostFeatureState(HostFeatureState {
            privilege_level: PrivilegeLevel::SystemService,
            can_send_sas: true,
            privacy_screen: PrivacyScreenMode::DwmCurtain,
            virtual_display_driver: Some("Telekin Virtual Display".to_string()),
            virtual_monitor_count: 1,
            max_virtual_monitors: MAX_VIRTUAL_MONITORS,
            auto_restore_display_on_disconnect: true,
            active_codec: VideoCodec::H265,
            active_chroma: ChromaSubsampling::Yuv444,
            active_color_depth: ColorDepth::Bit10Hdr10,
            active_transport: MediaTransportMode::WebCodecsDataChannel,
            supported_codecs: vec![VideoCodec::H264, VideoCodec::H265, VideoCodec::Av1],
            supports_yuv444: true,
            supports_hdr10: true,
            supports_multi_touch: true,
            max_touch_points: MAX_TOUCH_POINTS as u32,
            capture_pixel_format: Some("nv12_gpu".to_string()),
            input_backend: Some("virtual_hid".to_string()),
            gpu_adapter: Some("AMD Radeon(TM) 780M".to_string()),
            codec_policy_notes: vec!["av1_disabled_by_policy".to_string()],
            supports_gamepad: true,
            max_gamepads: MAX_GAMEPAD_SLOTS,
            gamepad_driver: Some("ViGEmBus".to_string()),
            audio_devices: vec![AudioDeviceInfo {
                id: "dev-1".to_string(),
                name: "Telekin Virtual Audio".to_string(),
                is_default: true,
                is_virtual: true,
            }],
            active_audio_device_id: Some("dev-1".to_string()),
            audio_processing_mode: AudioProcessingMode::RawStereo,
            host_audio_muted: false,
        });
        let fs_decoded: ControlMessage = serde_json::from_str(
            &serde_json::to_string(&feature_state).expect("serialize feature_state"),
        )
        .expect("deserialize feature_state");
        assert_eq!(feature_state, fs_decoded);
    }

    #[test]
    fn v070_file_transfer_virtual_display_and_consent_round_trip() {
        assert_eq!(crate::FILE_CHANNEL_LABEL, "file_transfer");
        assert_eq!(crate::MAX_VIRTUAL_MONITORS, 4);
        assert_eq!(FileConflictPolicy::default(), FileConflictPolicy::Rename);

        for (policy, expected) in [
            (FileConflictPolicy::Rename, "rename"),
            (FileConflictPolicy::Overwrite, "overwrite"),
            (FileConflictPolicy::Skip, "skip"),
        ] {
            let val = to_value(policy).unwrap();
            assert_eq!(val, json!(expected));
            assert_eq!(from_value::<FileConflictPolicy>(val).unwrap(), policy);
        }

        for (status, expected) in [
            (ConsentStatus::Pending, "pending"),
            (ConsentStatus::Approved, "approved"),
            (ConsentStatus::Rejected, "rejected"),
        ] {
            let val = to_value(status).unwrap();
            assert_eq!(val, json!(expected));
            assert_eq!(from_value::<ConsentStatus>(val).unwrap(), status);
        }

        let create_vdd = ControlMessage::VirtualDisplayControl {
            command: VirtualDisplayCommand::CreateVirtualDisplay {
                width: 1920,
                height: 1080,
                refresh_hz: 60,
            },
        };
        assert_eq!(
            from_value::<ControlMessage>(to_value(&create_vdd).unwrap()).unwrap(),
            create_vdd
        );

        let remove_vdd = ControlMessage::VirtualDisplayControl {
            command: VirtualDisplayCommand::RemoveVirtualDisplay { monitor_index: 2 },
        };
        assert_eq!(
            from_value::<ControlMessage>(to_value(&remove_vdd).unwrap()).unwrap(),
            remove_vdd
        );

        // Offer without explicit conflict_policy defaults to Rename.
        let offer_minimal = json!({
            "type": "file_transfer_offer",
            "transfer_id": "tx-1",
            "file_name": "report.pdf",
            "file_size": 4096
        });
        assert_eq!(
            from_value::<ControlMessage>(offer_minimal).unwrap(),
            ControlMessage::FileTransferOffer {
                transfer_id: "tx-1".into(),
                file_name: "report.pdf".into(),
                file_size: 4096,
                conflict_policy: FileConflictPolicy::Rename,
            }
        );

        // Complete without skipped defaults to false.
        let complete_minimal = json!({
            "type": "file_transfer_complete",
            "transfer_id": "tx-1",
            "saved_path": "C:\\Users\\demo\\Downloads\\Telekin\\report.pdf",
            "bytes_written": 4096
        });
        assert_eq!(
            from_value::<ControlMessage>(complete_minimal).unwrap(),
            ControlMessage::FileTransferComplete {
                transfer_id: "tx-1".into(),
                saved_path: "C:\\Users\\demo\\Downloads\\Telekin\\report.pdf".into(),
                bytes_written: 4096,
                skipped: false,
            }
        );

        let messages = [
            ControlMessage::FileTransferOffer {
                transfer_id: "tx-2".into(),
                file_name: "clip.mp4".into(),
                file_size: 1_048_576,
                conflict_policy: FileConflictPolicy::Overwrite,
            },
            ControlMessage::FileTransferAccept {
                transfer_id: "tx-2".into(),
                offset: 0,
                resolved_name: "clip.mp4".into(),
                receive_dir: "C:\\Downloads\\Telekin".into(),
            },
            ControlMessage::FileTransferComplete {
                transfer_id: "tx-2".into(),
                saved_path: "C:\\Downloads\\Telekin\\clip.mp4".into(),
                bytes_written: 0,
                skipped: true,
            },
            ControlMessage::FileTransferError {
                transfer_id: "tx-2".into(),
                reason: "disk full".into(),
            },
            ControlMessage::FileTransferCancel {
                transfer_id: "tx-2".into(),
            },
            ControlMessage::SessionConsentState {
                status: ConsentStatus::Pending,
                host_name: "Workstation".into(),
                client_name: "Laptop".into(),
                reason: None,
            },
            ControlMessage::SessionConsentState {
                status: ConsentStatus::Rejected,
                host_name: "Workstation".into(),
                client_name: "Laptop".into(),
                reason: Some("denied by host user".into()),
            },
        ];

        for msg in messages {
            let encoded = to_value(&msg).unwrap();
            if matches!(
                msg,
                ControlMessage::SessionConsentState { reason: None, .. }
            ) {
                assert!(encoded.get("reason").is_none());
            }
            let decoded: ControlMessage = from_value(encoded).unwrap();
            assert_eq!(decoded, msg);
        }
    }

    #[test]
    fn host_feature_state_deserializes_legacy_json_without_v070_fields() {
        let legacy = json!({
            "privilege_level": "standard_user",
            "can_send_sas": false,
            "privacy_screen": "off",
            "virtual_monitor_count": 0,
            "active_codec": "h264",
            "active_chroma": "yuv420",
            "active_color_depth": "bit8",
            "active_transport": "webrtc_rtp",
            "supported_codecs": ["h264"],
            "supports_yuv444": false,
            "supports_hdr10": false
        });
        let parsed: HostFeatureState = from_value(legacy).unwrap();
        assert_eq!(parsed.max_virtual_monitors, 0);
        assert!(!parsed.auto_restore_display_on_disconnect);
        assert_eq!(parsed.virtual_display_driver, None);
        assert!(!parsed.supports_multi_touch);
        assert_eq!(parsed.max_touch_points, 0);
    }

    #[test]
    fn v080_touch_messages_and_sanitization_round_trip() {
        assert_eq!(crate::MAX_TOUCH_POINTS, 10);
        let point = TouchPoint {
            id: 7,
            x: 0.25,
            y: 0.75,
            pressure: Some(0.6),
            radius_x: Some(12.0),
            radius_y: None,
        };
        let move_msg = PointerMessage::TouchMove {
            seq: 11,
            points: vec![point],
        };
        let move_val = to_value(&move_msg).unwrap();
        assert_eq!(move_val["type"], "touch_move");
        assert_eq!(move_val["seq"], 11);
        assert!(move_val["points"][0].get("radius_y").is_none());
        assert_eq!(from_value::<PointerMessage>(move_val).unwrap(), move_msg);

        for phase in [
            TouchEventPhase::Down,
            TouchEventPhase::Move,
            TouchEventPhase::Up,
            TouchEventPhase::Cancel,
        ] {
            let ev = ControlMessage::TouchEvent {
                seq: 0,
                phase,
                points: vec![point],
            };
            let val = to_value(&ev).unwrap();
            assert_eq!(val["type"], "touch_event");
            assert!(val.get("seq").is_none());
            assert_eq!(from_value::<ControlMessage>(val).unwrap(), ev);
        }

        // Sanitization deduplicates IDs (keeping latest), clamps values, and enforces MAX_TOUCH_POINTS.
        let mut raw = vec![
            TouchPoint {
                id: 1,
                x: -0.5,
                y: 1.5,
                pressure: Some(2.5),
                radius_x: Some(f32::NAN),
                radius_y: Some(-4.0),
            },
            TouchPoint {
                id: 1,
                x: 0.4,
                y: 0.6,
                pressure: Some(0.5),
                radius_x: Some(500.0),
                radius_y: Some(10.0),
            },
        ];
        for id in 2..20 {
            raw.push(TouchPoint {
                id,
                x: 0.5,
                y: 0.5,
                pressure: None,
                radius_x: None,
                radius_y: None,
            });
        }
        let cleaned = sanitize_touch_points(&raw);
        assert_eq!(cleaned.len(), MAX_TOUCH_POINTS);
        assert_eq!(cleaned[0].id, 1);
        assert_eq!(cleaned[0].x, 0.4);
        assert_eq!(cleaned[0].y, 0.6);
        assert_eq!(cleaned[0].pressure, Some(0.5));
        assert_eq!(cleaned[0].radius_x, Some(200.0));
        assert_eq!(cleaned[0].radius_y, Some(10.0));
    }

    #[test]
    fn v090_gamepad_audio_rich_clipboard_and_pause_resume_round_trip() {
        assert_eq!(crate::MAX_GAMEPAD_SLOTS, 4);

        // Legacy ClipboardSync without html/image fields deserializes cleanly.
        let legacy_clip = json!({
            "type": "clipboard_sync",
            "text": "plain",
            "seq": 1,
            "source": "client"
        });
        assert_eq!(
            from_value::<ControlMessage>(legacy_clip).unwrap(),
            ControlMessage::ClipboardSync {
                text: "plain".into(),
                seq: 1,
                source: ClipboardSource::Client,
                html: None,
                image_png_base64: None,
            }
        );

        let rich_clip = ControlMessage::ClipboardSync {
            text: "hello".into(),
            seq: 2,
            source: ClipboardSource::Host,
            html: Some("<b>hello</b>".into()),
            image_png_base64: Some("iVBORw0KGgo=".into()),
        };
        assert_eq!(
            from_value::<ControlMessage>(to_value(&rich_clip).unwrap()).unwrap(),
            rich_clip
        );

        let gp = PointerMessage::GamepadState(GamepadState {
            slot: 0,
            seq: 19,
            buttons: 0x1001,
            left_trigger: 128,
            right_trigger: 255,
            thumb_lx: -12000,
            thumb_ly: 24000,
            thumb_rx: 500,
            thumb_ry: -500,
        });
        let gp_val = to_value(&gp).unwrap();
        assert_eq!(gp_val["type"], "gamepad_state");
        assert_eq!(from_value::<PointerMessage>(gp_val).unwrap(), gp);

        for msg in [
            ControlMessage::FileTransferPause {
                transfer_id: "ft-1".into(),
            },
            ControlMessage::FileTransferResume {
                transfer_id: "ft-1".into(),
            },
            ControlMessage::FileTransferPaused {
                transfer_id: "ft-1".into(),
                offset: 65536,
            },
            ControlMessage::GamepadConnect {
                slot: 1,
                connected: true,
            },
            ControlMessage::GamepadRumble {
                slot: 1,
                large_motor: 200,
                small_motor: 80,
            },
            ControlMessage::RefreshAudioDevices,
        ] {
            let val = to_value(&msg).unwrap();
            assert_eq!(from_value::<ControlMessage>(val).unwrap(), msg);
        }

        let stream_cfg = StreamConfig {
            fps: 60,
            bitrate_kbps: 8000,
            quality_tier: Some(QualityTier::Hd),
            monitor_index: Some(1),
            audio_enabled: Some(true),
            max_width: Some(1920),
            codec: Some(VideoCodec::H264),
            chroma: None,
            color_depth: None,
            transport_mode: None,
            embed_cursor: Some(false),
            audio_device_id: Some("wasapi-id".into()),
            audio_processing_mode: Some(AudioProcessingMode::VoiceAec),
            mute_host_audio: Some(true),
        };
        assert_eq!(
            from_value::<StreamConfig>(to_value(&stream_cfg).unwrap()).unwrap(),
            stream_cfg
        );
    }

    #[test]
    fn chunks_large_control_message_and_reassembles() {
        let message = ControlMessage::ClipboardSync {
            text: "a".repeat(120_000),
            seq: 7,
            source: ClipboardSource::Host,
            html: None,
            image_png_base64: None,
        };
        let frames = encode_control_message_frames(&message).expect("encode chunks");
        assert!(frames.len() > 1, "large message should be split");
        assert!(frames
            .iter()
            .all(|frame| frame.len() < 65536), "each frame must fit SCTP limit");
        let mut assembler = ControlChunkAssembler::new();
        let mut reassembled = None;
        for frame in frames {
            let parsed: ControlMessage = serde_json::from_str(&frame).expect("parse frame");
            if let Some(done) = assembler.push(parsed) {
                reassembled = Some(done);
            }
        }
        assert_eq!(reassembled, Some(message));
    }
}
