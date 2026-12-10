//! WebRTC DataChannel 控制与同步消息定义。
//!
//! 职责：
//! - 区分高频低延迟指针通道 (`pointer`) 与可靠有序控制通道 (`control`)；
//! - 统一键鼠、触控、快捷键、双向剪贴板、画质调节与主机遥测的数据结构。

use serde::{Deserialize, Serialize};

/// 指针 DataChannel 名称（配置为无序、零重传，优先保证最新光标位置）。
pub const POINTER_CHANNEL_LABEL: &str = "pointer";

/// 控制 DataChannel 名称（配置为可靠有序，用于按键、点击、剪贴板与参数控制）。
pub const CONTROL_CHANNEL_LABEL: &str = "control";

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

/// 运行时串流画质与设备参数调整请求。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct StreamConfig {
    /// 目标视频帧率（被控端会裁剪到 `5..=120` 合理区间）。
    pub fps: u32,
    /// 目标视频码率（kbps，被控端裁剪到 `300..=50000` 区间）。
    pub bitrate_kbps: u32,
    /// 切换目标显示器索引（省略则保持当前显示器）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monitor_index: Option<u32>,
    /// 动态启停音频推流（省略则保持不变）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_enabled: Option<bool>,
    /// 期望输出最大宽度（用于手机弱网等比缩放，省略则使用原分辨率或当前配置）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_width: Option<u32>,
}

/// 高频无序 `pointer` DataChannel 消息。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PointerMessage {
    /// 鼠标移动到屏幕归一化坐标 `(x, y)`，范围 `0.0..=1.0`。
    MouseMove { x: f64, y: f64 },
    /// 指针锁定模式下的鼠标相对像素位移增量 `(dx, dy)`（用于 3D/FPS 视角与无限拖动）。
    MouseMoveRelative { dx: f64, dy: f64 },
    /// 滚轮滚动增量（正值向下/向右，遵循标准像素增量并在被控端映射为 Win32 方向）。
    MouseWheel { delta_x: f64, delta_y: f64 },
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
    /// 被控端推送当前 Windows 系统光标形态变化。
    CursorShape { shape: CursorShapeKind },
    /// 双向剪贴板纯文本同步。
    ClipboardSync {
        text: String,
        seq: u64,
        source: ClipboardSource,
    },
    /// 动态更新串流帧率、码率、显示器或音频开关。
    StreamConfig(StreamConfig),
    /// 控制端主动请求立即发送 H.264 关键帧（IDR）。
    RequestKeyframe,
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
    /// 应用层端到端 RTT 探测。
    PingControl { ts_ms: u64 },
    /// 应用层端到端 RTT 响应。
    PongControl { ts_ms: u64 },
}

/// 将归一化坐标安全裁剪到 `[0.0, 1.0]`，并对 NaN/无穷大回退到 `0.0`。
pub fn clamp_normalized_coord(value: f64) -> f64 {
    if !value.is_finite() {
        return 0.0;
    }
    value.clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        };
        let encoded = serde_json::to_string(&clip).expect("serialize");
        let decoded: ControlMessage = serde_json::from_str(&encoded).expect("deserialize");
        assert_eq!(clip, decoded);

        let rel = PointerMessage::MouseMoveRelative { dx: -12.5, dy: 7.25 };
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
        };
        let cursor_decoded: ControlMessage =
            serde_json::from_str(&serde_json::to_string(&cursor).expect("serialize cursor"))
                .expect("deserialize cursor");
        assert_eq!(cursor, cursor_decoded);
    }
}
