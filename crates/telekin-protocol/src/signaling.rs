//! WebSocket 信令协议 v3：无账号、设备身份密钥与二维码配对。
//!
//! 职责：
//! - 定义主机上线、一次性二维码配对、控制端挑战应答、会话建立与 SDP/ICE 转发消息；
//! - 服务端只做在线路由，绑定关系由 Windows 与 Android 两端本地保存并通过签名校验。

use serde::{Deserialize, Serialize};

use crate::ice::IceServerConfig;


/// 兼容旧调用方的账号资料类型（v3 无账号模式不再使用，仅保留类型定义供共享模型引用）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UserProfile {
    pub user_id: String,
    pub email: String,
    pub display_name: String,
    pub created_at_ms: u64,
}

/// 控制端设备类型（历史设备目录模型，保留类型兼容）。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    Desktop,
    Mobile,
    Tablet,
}

/// 控制端操作系统（历史设备目录模型）。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DeviceOs {
    Windows,
    Macos,
    Linux,
    Android,
    Ios,
    Web,
}

/// 控制端设备信息（历史设备目录模型）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClientDeviceInfo {
    pub device_id: String,
    pub display_name: String,
    pub device_kind: DeviceKind,
    pub os: DeviceOs,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_host_id: Option<String>,
}

/// 控制端设备摘要（历史设备目录模型）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClientDeviceSummary {
    pub device_id: String,
    pub display_name: String,
    pub device_kind: DeviceKind,
    pub os: DeviceOs,
    pub online: bool,
    pub bound_at_ms: u64,
    pub last_seen_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_host_id: Option<String>,
}

/// 被控端单个显示器信息。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MonitorInfo {
    pub index: u32,
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub left: i32,
    pub top: i32,
    pub primary: bool,
}

/// 被控端能力声明。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HostCapabilities {
    /// 支持的视频编码格式列表（当前固定 H264）。
    pub video_codecs: Vec<String>,
    /// 是否启用系统音频采集。
    pub audio: bool,
    /// 是否启用纯文本剪贴板同步。
    pub clipboard: bool,
    /// 允许的最高目标帧率。
    pub max_fps: u32,
}

impl Default for HostCapabilities {
    fn default() -> Self {
        Self {
            video_codecs: vec!["H264".to_string()],
            audio: true,
            clipboard: true,
            max_fps: 120,
        }
    }
}

/// 被控端在线摘要（由 SessionAccepted 下发给控制端，不含账号语义）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HostSummary {
    pub host_id: String,
    pub display_name: String,
    pub online: bool,
    pub monitors: Vec<MonitorInfo>,
    pub capabilities: HostCapabilities,
    pub active_session: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_client_name: Option<String>,
}

/// 信令与配对流程标准错误码。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    InvalidPayload,
    InvalidHostId,
    InvalidDeviceId,
    InvalidSignature,
    InvalidPairing,
    PairingExpired,
    AuthRequired,
    Unauthorized,
    HostNotFound,
    HostBusy,
    SessionNotFound,
    RateLimited,
    UnsupportedVersion,
    InternalError,
}

/// 信令通道 JSON 帧（按 `type` 字段区分消息类型）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SignalingMessage {
    /// 主机连接后宣告身份与公钥（服务端登记内存在线主机，不持久化）。
    HostHello {
        host_id: String,
        host_public_key: String,
        display_name: String,
        timestamp_ms: u64,
        /// 主机私钥对 `host_hello_sig_message(...)` 的签名。
        signature: String,
        monitors: Vec<MonitorInfo>,
        capabilities: HostCapabilities,
    },
    /// 服务端确认主机上线并下发 ICE 配置。
    HostRegistered {
        host_id: String,
        ice_servers: Vec<IceServerConfig>,
    },
    /// 控制端扫码后发起配对认领（服务端按 host_id 转发给在线主机）。
    PairRequest {
        host_id: String,
        pair_nonce: String,
        controller_id: String,
        controller_name: String,
        controller_public_key: String,
    },
    /// 主机确认配对成功（附主机签名，Android 用二维码固定公钥验签）。
    PairAccepted {
        host_id: String,
        controller_id: String,
        host_signature: String,
        timestamp_ms: u64,
        monitors: Vec<MonitorInfo>,
        capabilities: HostCapabilities,
        ice_servers: Vec<IceServerConfig>,
    },
    /// 主机拒绝配对或配对码无效/过期。
    PairRejected {
        host_id: String,
        controller_id: String,
        code: ErrorCode,
        reason: String,
    },
    /// 已绑定控制端发起重连握手。
    ControllerHello {
        host_id: String,
        controller_id: String,
        controller_name: String,
        controller_public_key: String,
    },
    /// 主机下发随机挑战 nonce。
    AuthChallenge {
        host_id: String,
        controller_id: String,
        nonce: String,
    },
    /// 控制端对挑战 nonce 的 Ed25519 签名。
    AuthProof {
        host_id: String,
        controller_id: String,
        signature: String,
    },
    /// 主机验签通过后授权控制端连接（附主机对挑战的签名实现双向认证）。
    ControllerAuthorized {
        host_id: String,
        controller_id: String,
        host_signature: String,
        timestamp_ms: u64,
    },
    /// 已授权控制端请求建立控制会话。
    SessionRequest { host_id: String },
    /// 服务端通知主机有已授权控制端请求会话。
    IncomingSession {
        session_id: String,
        controller_id: String,
        controller_name: String,
        ice_servers: Vec<IceServerConfig>,
    },
    /// 服务端通知控制端会话请求已获准。
    SessionAccepted {
        session_id: String,
        host: HostSummary,
        ice_servers: Vec<IceServerConfig>,
    },
    /// 会话请求被拒绝（主机离线或正被其他控制端占用）。
    SessionRejected {
        host_id: String,
        code: ErrorCode,
        reason: String,
    },
    /// 转发 WebRTC SDP Offer（控制端 -> 主机）。
    RtcOffer { session_id: String, sdp: String },
    /// 转发 WebRTC SDP Answer（主机 -> 控制端）。
    RtcAnswer { session_id: String, sdp: String },
    /// 转发 Trickle ICE 候选（双向）。
    RtcIceCandidate {
        session_id: String,
        candidate: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sdp_mid: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sdp_mline_index: Option<u16>,
    },
    /// 结束会话或通知对端会话终止。
    SessionClose {
        session_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    /// 主机更新显示器或能力信息（在线主机元数据）。
    HostUpdate {
        host_id: String,
        monitors: Vec<MonitorInfo>,
        capabilities: HostCapabilities,
    },
    /// 控制端本地解除绑定时通知主机移除对应受信任手机。
    ControllerUnbind {
        host_id: String,
        controller_id: String,
    },
    /// 主机移除已绑定手机。
    HostRevokePairing { controller_id: String },
    /// 通知在线控制端其配对已被主机吊销。
    PairingRevoked {
        host_id: String,
        controller_id: String,
    },
    /// 应用层心跳请求。
    Ping { ts_ms: u64 },
    /// 应用层心跳响应。
    Pong { ts_ms: u64 },
    /// 通用协议错误帧。
    Error { code: ErrorCode, message: String },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v3_messages_round_trip() {
        let msg = SignalingMessage::PairRequest {
            host_id: "win-desktop-01".into(),
            pair_nonce: "nonce".into(),
            controller_id: "phone-01".into(),
            controller_name: "Android Phone".into(),
            controller_public_key: "pk".into(),
        };
        let raw = serde_json::to_string(&msg).expect("serialize");
        assert!(raw.contains(r#""type":"pair_request""#));
        assert_eq!(
            serde_json::from_str::<SignalingMessage>(&raw).expect("deserialize"),
            msg
        );
    }
}
