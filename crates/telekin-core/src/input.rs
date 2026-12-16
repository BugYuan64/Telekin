//! 控制端输入事件编码器、文件分片封包与触控模式归一化。
//!
//! 职责：
//! - 维护单调递增且回绕跳过 0 的 32 位原子输入序号 (`u32::MAX -> 1`)；
//! - 将键鼠、触控、快捷键、文本、剪贴板、画质与系统控制指令编码为 `telekin-protocol` 合法 JSON；
//! - 严格执行触控模式白名单，将历史遗留的 `"direct"` / `"tablet_touch"` 归一化为 `TouchMode::Trackpad`。

use std::sync::atomic::{AtomicU32, Ordering};

use telekin_protocol::{
    ClipboardSource, ControlMessage, FileConflictPolicy, MouseButtonKind, PointerMessage,
    StreamConfig, TouchEventPhase, TouchPoint, clamp_normalized_coord, sanitize_touch_points,
};

use crate::types::{StreamOptions, TouchMode};

/// 文件传输 ID 的 UTF-8 字节长度上限（与 `telekin-host/src/file_transfer.rs` 对齐）。
pub const MAX_FILE_TRANSFER_ID_LEN: usize = 64;

/// 规范化配置或 UI 传入的触控模式字符串。
///
/// 严格只支持 `Immersive` 与 `Trackpad` 两种模式；
/// 任何旧版本遗留值（如 `"direct"`、`"tablet_touch"`）或未知值一律安全回退为 `TouchMode::Trackpad`。
pub fn normalize_touch_mode(raw: &str) -> TouchMode {
    match raw.trim().to_ascii_lowercase().as_str() {
        "immersive" => TouchMode::Immersive,
        "trackpad" | "direct" | "tablet_touch" => TouchMode::Trackpad,
        _ => TouchMode::Trackpad,
    }
}

/// 编码 `file_transfer` DataChannel 二进制分片帧：
/// `[u16 LE id_len][id_utf8][u64 LE offset][chunk]`。
///
/// 当 `transfer_id` 为空或超过 64 字节时返回 `None`。
pub fn encode_file_chunk_packet(
    transfer_id: &str,
    offset: u64,
    chunk: &[u8],
) -> Option<Vec<u8>> {
    let id_bytes = transfer_id.as_bytes();
    if id_bytes.is_empty() || id_bytes.len() > MAX_FILE_TRANSFER_ID_LEN {
        return None;
    }
    let id_len = u16::try_from(id_bytes.len()).ok()?;
    let mut out = Vec::with_capacity(2 + id_bytes.len() + 8 + chunk.len());
    out.extend_from_slice(&id_len.to_le_bytes());
    out.extend_from_slice(id_bytes);
    out.extend_from_slice(&offset.to_le_bytes());
    out.extend_from_slice(chunk);
    Some(out)
}

/// 线程安全的控制端输入编码器，负责生成单调序号并序列化 `PointerMessage` / `ControlMessage`。
#[derive(Debug, Default)]
pub struct InputEncoder {
    seq: AtomicU32,
}

impl InputEncoder {
    /// 创建初始序号为 0 的输入编码器（首次调用 `next_seq()` 返回 1）。
    pub fn new() -> Self {
        Self {
            seq: AtomicU32::new(0),
        }
    }

    /// 原子生成下一个非零单调序号，从 `0xFFFF_FFFF` 安全回绕到 `1`。
    pub fn next_seq(&self) -> u32 {
        let mut current = self.seq.load(Ordering::Relaxed);
        loop {
            let next = if current == u32::MAX { 1 } else { current + 1 };
            match self.seq.compare_exchange_weak(
                current,
                next,
                Ordering::AcqRel,
                Ordering::Relaxed,
            ) {
                Ok(_) => return next,
                Err(actual) => current = actual,
            }
        }
    }

    /// 使用显式序号编码归一化绝对鼠标移动消息（坐标自动裁剪至 `0.0..=1.0`）。
    pub fn encode_mouse_move_with_seq(x: f64, y: f64, seq: u32) -> String {
        let msg = PointerMessage::MouseMove {
            x: clamp_normalized_coord(x),
            y: clamp_normalized_coord(y),
            seq,
        };
        serde_json::to_string(&msg).expect("PointerMessage::MouseMove serialization never fails")
    }

    /// 编码归一化绝对鼠标移动消息（坐标自动裁剪至 `0.0..=1.0`）。
    pub fn encode_mouse_move(&self, x: f64, y: f64) -> String {
        Self::encode_mouse_move_with_seq(x, y, self.next_seq())
    }

    /// 使用显式序号编码相对鼠标移动增量；非有限值或 `(0, 0)` 位移返回 `None`。
    pub fn encode_mouse_move_relative_with_seq(dx: f64, dy: f64, seq: u32) -> Option<String> {
        if !dx.is_finite() || !dy.is_finite() || (dx == 0.0 && dy == 0.0) {
            return None;
        }
        let msg = PointerMessage::MouseMoveRelative { dx, dy, seq };
        serde_json::to_string(&msg).ok()
    }

    /// 编码相对鼠标移动增量；非有限值或 `(0, 0)` 位移返回 `None`。
    pub fn encode_mouse_move_relative(&self, dx: f64, dy: f64) -> Option<String> {
        if !dx.is_finite() || !dy.is_finite() || (dx == 0.0 && dy == 0.0) {
            return None;
        }
        Self::encode_mouse_move_relative_with_seq(dx, dy, self.next_seq())
    }

    /// 编码鼠标滚轮滚动消息（非有限增量安全归零）。
    pub fn encode_mouse_wheel_values(dx: f64, dy: f64) -> String {
        let msg = PointerMessage::MouseWheel {
            delta_x: if dx.is_finite() { dx } else { 0.0 },
            delta_y: if dy.is_finite() { dy } else { 0.0 },
        };
        serde_json::to_string(&msg).expect("PointerMessage::MouseWheel serialization never fails")
    }

    /// 编码鼠标滚轮滚动消息（非有限增量安全归零）。
    pub fn encode_mouse_wheel(&self, dx: f64, dy: f64) -> String {
        Self::encode_mouse_wheel_values(dx, dy)
    }

    /// 编码鼠标按键按下/抬起消息，可选携带归一化落点坐标。
    pub fn encode_mouse_button(
        &self,
        button: MouseButtonKind,
        pressed: bool,
        x: Option<f64>,
        y: Option<f64>,
    ) -> String {
        let (x, y) = match (x, y) {
            (Some(px), Some(py)) => (
                Some(clamp_normalized_coord(px)),
                Some(clamp_normalized_coord(py)),
            ),
            _ => (None, None),
        };
        let msg = ControlMessage::MouseButton {
            button,
            pressed,
            x,
            y,
            seq: Some(self.next_seq()),
        };
        serde_json::to_string(&msg).expect("ControlMessage::MouseButton serialization never fails")
    }

    /// 使用显式序号编码已清洗的多点触控移动帧；触控点为空时返回 `None`。
    pub fn encode_touch_move_with_seq(points: Vec<TouchPoint>, seq: u32) -> Option<String> {
        let sanitized = sanitize_touch_points(&points);
        if sanitized.is_empty() {
            return None;
        }
        let msg = PointerMessage::TouchMove {
            seq,
            points: sanitized,
        };
        serde_json::to_string(&msg).ok()
    }

    /// 编码高频多点触控移动帧（用于无序 `pointer` 通道）；清洗后为空则返回 `None`。
    pub fn encode_touch_move(&self, points: &[TouchPoint]) -> Option<String> {
        let sanitized = sanitize_touch_points(points);
        if sanitized.is_empty() {
            return None;
        }
        let msg = PointerMessage::TouchMove {
            seq: self.next_seq(),
            points: sanitized,
        };
        serde_json::to_string(&msg).ok()
    }

    /// 编码可靠多点触控状态转换事件（`Down`/`Up`/`Cancel` 走 `control` 通道）。
    pub fn encode_touch_event(
        &self,
        phase: TouchEventPhase,
        points: &[TouchPoint],
    ) -> Option<String> {
        let sanitized = sanitize_touch_points(points);
        if sanitized.is_empty()
            && !matches!(phase, TouchEventPhase::Up | TouchEventPhase::Cancel)
        {
            return None;
        }
        let msg = ControlMessage::TouchEvent {
            seq: self.next_seq(),
            phase,
            points: sanitized,
        };
        serde_json::to_string(&msg).ok()
    }

    /// 编码物理键码按下/抬起事件（如 `"KeyA"`、`"Enter"`）。
    pub fn encode_key_event(&self, code: impl Into<String>, pressed: bool) -> String {
        let msg = ControlMessage::KeyEvent {
            code: code.into(),
            pressed,
        };
        serde_json::to_string(&msg).expect("ControlMessage::KeyEvent serialization never fails")
    }

    /// 编码组合快捷键；按键列表为空时返回 `None`。
    pub fn encode_shortcut(&self, codes: Vec<String>) -> Option<String> {
        let cleaned: Vec<String> = codes
            .into_iter()
            .filter(|code| !code.trim().is_empty())
            .collect();
        if cleaned.is_empty() {
            return None;
        }
        let msg = ControlMessage::Shortcut { codes: cleaned };
        serde_json::to_string(&msg).ok()
    }

    /// 编码 Unicode 文本直输指令；空文本返回 `None`。
    pub fn encode_text_input(&self, text: impl Into<String>) -> Option<String> {
        let text = text.into();
        if text.is_empty() {
            return None;
        }
        let msg = ControlMessage::TextInput { text };
        serde_json::to_string(&msg).ok()
    }

    /// 编码释放所有按住按键的安全指令。
    pub fn encode_release_all_keys(&self) -> String {
        serde_json::to_string(&ControlMessage::ReleaseAllKeys)
            .expect("ControlMessage::ReleaseAllKeys serialization never fails")
    }

    /// 编码控制端向被控端推送的纯文本剪贴板同步消息。
    pub fn encode_clipboard_text(&self, text: impl Into<String>, seq: u64) -> String {
        let msg = ControlMessage::ClipboardSync {
            text: text.into(),
            seq,
            source: ClipboardSource::Client,
            html: None,
            image_png_base64: None,
        };
        serde_json::to_string(&msg)
            .expect("ControlMessage::ClipboardSync serialization never fails")
    }

    /// 编码串流画质与设备参数动态调整指令。
    pub fn encode_stream_config(&self, opts: &StreamOptions) -> String {
        let cfg = StreamConfig::from(opts);
        serde_json::to_string(&ControlMessage::StreamConfig(cfg))
            .expect("ControlMessage::StreamConfig serialization never fails")
    }

    /// 编码主动请求关键帧指令。
    pub fn encode_request_keyframe(&self) -> String {
        serde_json::to_string(&ControlMessage::RequestKeyframe)
            .expect("ControlMessage::RequestKeyframe serialization never fails")
    }

    /// 编码端到端 RTT 探测心跳指令。
    pub fn encode_ping_control(&self, ts_ms: u64) -> String {
        serde_json::to_string(&ControlMessage::PingControl { ts_ms })
            .expect("ControlMessage::PingControl serialization never fails")
    }

    /// 编码被控端隐私黑屏开关指令。
    pub fn encode_privacy_screen(&self, enabled: bool) -> String {
        serde_json::to_string(&ControlMessage::SetPrivacyScreen { enabled })
            .expect("ControlMessage::SetPrivacyScreen serialization never fails")
    }

    /// 编码触发远端 Windows 安全注意序列 (`Ctrl+Alt+Del`) 指令。
    pub fn encode_send_sas(&self) -> String {
        serde_json::to_string(&ControlMessage::SendSas)
            .expect("ControlMessage::SendSas serialization never fails")
    }

    /// 编码同步大小写/数字/滚动锁定键状态指令。
    pub fn encode_lock_keys_sync(
        &self,
        caps_lock: bool,
        num_lock: bool,
        scroll_lock: bool,
    ) -> String {
        serde_json::to_string(&ControlMessage::LockKeysSync {
            caps_lock,
            num_lock,
            scroll_lock,
        })
        .expect("ControlMessage::LockKeysSync serialization never fails")
    }

    /// 编码文件传输发起请求指令。
    pub fn encode_file_transfer_offer(
        &self,
        transfer_id: impl Into<String>,
        file_name: impl Into<String>,
        file_size: u64,
        conflict_policy: FileConflictPolicy,
    ) -> String {
        serde_json::to_string(&ControlMessage::FileTransferOffer {
            transfer_id: transfer_id.into(),
            file_name: file_name.into(),
            file_size,
            conflict_policy,
        })
        .expect("ControlMessage::FileTransferOffer serialization never fails")
    }

    /// 编码取消文件传输指令。
    pub fn encode_file_transfer_cancel(&self, transfer_id: impl Into<String>) -> String {
        serde_json::to_string(&ControlMessage::FileTransferCancel {
            transfer_id: transfer_id.into(),
        })
        .expect("ControlMessage::FileTransferCancel serialization never fails")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sequence_wraps_from_u32_max_to_one() {
        let encoder = InputEncoder::new();
        assert_eq!(encoder.next_seq(), 1);
        assert_eq!(encoder.next_seq(), 2);

        encoder.seq.store(u32::MAX - 1, Ordering::Relaxed);
        assert_eq!(encoder.next_seq(), u32::MAX);
        assert_eq!(encoder.next_seq(), 1);
        assert_eq!(encoder.next_seq(), 2);
    }

    #[test]
    fn encodes_pointer_and_control_messages_matching_protocol() {
        let encoder = InputEncoder::new();

        let mm = encoder.encode_mouse_move(1.5, -0.2);
        let parsed: PointerMessage = serde_json::from_str(&mm).unwrap();
        assert_eq!(
            parsed,
            PointerMessage::MouseMove {
                x: 1.0,
                y: 0.0,
                seq: 1,
            }
        );

        assert!(encoder.encode_mouse_move_relative(0.0, 0.0).is_none());
        assert!(encoder.encode_mouse_move_relative(f64::NAN, 1.0).is_none());
        let rel = encoder.encode_mouse_move_relative(-4.5, 8.25).unwrap();
        assert_eq!(
            serde_json::from_str::<PointerMessage>(&rel).unwrap(),
            PointerMessage::MouseMoveRelative {
                dx: -4.5,
                dy: 8.25,
                seq: 2,
            }
        );

        let wheel = encoder.encode_mouse_wheel(f64::INFINITY, -120.0);
        assert_eq!(
            serde_json::from_str::<PointerMessage>(&wheel).unwrap(),
            PointerMessage::MouseWheel {
                delta_x: 0.0,
                delta_y: -120.0,
            }
        );

        let btn = encoder.encode_mouse_button(MouseButtonKind::Left, true, Some(0.4), Some(0.6));
        assert_eq!(
            serde_json::from_str::<ControlMessage>(&btn).unwrap(),
            ControlMessage::MouseButton {
                button: MouseButtonKind::Left,
                pressed: true,
                x: Some(0.4),
                y: Some(0.6),
                seq: Some(3),
            }
        );

        let key = encoder.encode_key_event("KeyK", true);
        assert_eq!(
            serde_json::from_str::<ControlMessage>(&key).unwrap(),
            ControlMessage::KeyEvent {
                code: "KeyK".into(),
                pressed: true,
            }
        );

        assert!(encoder.encode_shortcut(vec![]).is_none());
        let sc = encoder
            .encode_shortcut(vec!["ControlLeft".into(), "KeyC".into()])
            .unwrap();
        assert_eq!(
            serde_json::from_str::<ControlMessage>(&sc).unwrap(),
            ControlMessage::Shortcut {
                codes: vec!["ControlLeft".into(), "KeyC".into()],
            }
        );

        assert!(encoder.encode_text_input("").is_none());
        let txt = encoder.encode_text_input("你好 Telekin").unwrap();
        assert_eq!(
            serde_json::from_str::<ControlMessage>(&txt).unwrap(),
            ControlMessage::TextInput {
                text: "你好 Telekin".into(),
            }
        );

        assert_eq!(
            serde_json::from_str::<ControlMessage>(&encoder.encode_release_all_keys()).unwrap(),
            ControlMessage::ReleaseAllKeys
        );
        assert_eq!(
            serde_json::from_str::<ControlMessage>(&encoder.encode_clipboard_text("abc", 7))
                .unwrap(),
            ControlMessage::ClipboardSync {
                text: "abc".into(),
                seq: 7,
                source: ClipboardSource::Client,
                html: None,
                image_png_base64: None,
            }
        );
        assert_eq!(
            serde_json::from_str::<ControlMessage>(&encoder.encode_request_keyframe()).unwrap(),
            ControlMessage::RequestKeyframe
        );
        assert_eq!(
            serde_json::from_str::<ControlMessage>(&encoder.encode_ping_control(999)).unwrap(),
            ControlMessage::PingControl { ts_ms: 999 }
        );
        assert_eq!(
            serde_json::from_str::<ControlMessage>(&encoder.encode_privacy_screen(true)).unwrap(),
            ControlMessage::SetPrivacyScreen { enabled: true }
        );
        assert_eq!(
            serde_json::from_str::<ControlMessage>(&encoder.encode_send_sas()).unwrap(),
            ControlMessage::SendSas
        );

        let stream_cfg = encoder.encode_stream_config(&StreamOptions::default());
        assert_eq!(
            serde_json::from_str::<ControlMessage>(&stream_cfg).unwrap(),
            ControlMessage::StreamConfig(StreamConfig::from(&StreamOptions::default()))
        );
    }

    #[test]
    fn normalizes_legacy_touch_modes_strictly_to_trackpad() {
        assert_eq!(normalize_touch_mode("immersive"), TouchMode::Immersive);
        assert_eq!(normalize_touch_mode("  IMMERSIVE "), TouchMode::Immersive);
        assert_eq!(normalize_touch_mode("trackpad"), TouchMode::Trackpad);
        assert_eq!(normalize_touch_mode("direct"), TouchMode::Trackpad);
        assert_eq!(normalize_touch_mode("tablet_touch"), TouchMode::Trackpad);
        assert_eq!(normalize_touch_mode("unknown"), TouchMode::Trackpad);
    }

    #[test]
    fn encodes_file_chunk_binary_format() {
        let pkt = encode_file_chunk_packet("ft-1", 4096, &[1, 2, 3, 4]).unwrap();
        assert_eq!(u16::from_le_bytes([pkt[0], pkt[1]]), 4);
        assert_eq!(&pkt[2..6], b"ft-1");
        assert_eq!(u64::from_le_bytes(pkt[6..14].try_into().unwrap()), 4096);
        assert_eq!(&pkt[14..], &[1, 2, 3, 4]);
        assert!(encode_file_chunk_packet("", 0, &[]).is_none());
    }
}
