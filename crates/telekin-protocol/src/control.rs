//! WebRTC DataChannel 控制与同步消息定义。
//!
//! 职责：
//! - 区分高频低延迟指针通道 (`pointer`) 与可靠有序控制通道 (`control`)；
//! - 统一键鼠、触控、快捷键、双向剪贴板、画质调节与主机遥测的数据结构。

use serde::{Deserialize, Serialize};

use crate::agent::{
    AgentActionOutcome, AgentActionRequest, AgentReportSnapshot, AgentTaskReport,
    BuiltinAgentTaskRequest, ControlOwnershipState,
};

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

/// 单台主机允许挂载的虚拟显示器上限。
pub const MAX_VIRTUAL_MONITORS: u32 = 4;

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
        };
        let cursor_decoded: ControlMessage =
            serde_json::from_str(&serde_json::to_string(&cursor).expect("serialize cursor"))
                .expect("deserialize cursor");
        assert_eq!(cursor, cursor_decoded);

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
    }
}
