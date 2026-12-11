//! WebSocket 信令协议消息定义（v2 账号绑定与单设备控制）。
//!
//! 职责：
//! - 定义用户资料、同账号绑定设备摘要（含在线/离线与当前控制态）；
//! - 定义控制端令牌认证、被控端邮箱登录/令牌自动绑定上线、同账号单会话控制请求与 WebRTC SDP/ICE 转发消息；
//! - 统一标准化错误码，区分未认证、账号凭据错误、邮箱冲突、越权、限流与单控并发冲突。

use serde::{Deserialize, Serialize};

use crate::ice::IceServerConfig;

/// 对外展示的账号资料（不包含密码哈希与令牌）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UserProfile {
    /// 账号唯一 ID。
    pub user_id: String,
    /// 登录邮箱（规范化小写）。
    pub email: String,
    /// 账号展示昵称。
    pub display_name: String,
    /// 账号注册时间（Unix 毫秒时间戳）。
    pub created_at_ms: u64,
}

/// 被控端单个物理或虚拟显示器信息。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MonitorInfo {
    /// 显示器索引（从 0 开始）。
    pub index: u32,
    /// 显示器可读名称。
    pub name: String,
    /// 分辨率宽度（像素）。
    pub width: u32,
    /// 分辨率高度（像素）。
    pub height: u32,
    /// 虚拟桌面坐标系左上角 X 偏移。
    pub left: i32,
    /// 虚拟桌面坐标系左上角 Y 偏移。
    pub top: i32,
    /// 是否为主显示器。
    pub primary: bool,
}

/// 被控端能力声明，用于控制端动态呈现可用开关。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HostCapabilities {
    /// 支持的视频编码格式列表（当前阶段默认 `["H264"]`）。
    pub video_codecs: Vec<String>,
    /// 当前被控端是否启用系统音频采集。
    pub audio: bool,
    /// 当前被控端是否启用双向剪贴板同步。
    pub clipboard: bool,
    /// 被控端允许的最高目标帧率。
    pub max_fps: u32,
}

/// 绑定在当前账号下的被控端设备摘要（包含在线与离线状态）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HostSummary {
    /// 主机唯一标识（在同一账号下唯一标识该设备）。
    pub host_id: String,
    /// 展示名称。
    pub display_name: String,
    /// 当前是否在线可连接。
    pub online: bool,
    /// 当前可用显示器列表（离线时为上次在线快照）。
    pub monitors: Vec<MonitorInfo>,
    /// 主机能力摘要。
    pub capabilities: HostCapabilities,
    /// 首次绑定时间（Unix 毫秒时间戳）。
    pub bound_at_ms: u64,
    /// 最近在线或心跳时间（Unix 毫秒时间戳）。
    pub last_seen_ms: u64,
    /// 当前是否正被本账号某控制端控制。
    pub active_session: bool,
    /// 若正被控制，记录当前占用该设备的控制端名称（便于其他控制端清晰展示占用方）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_client_name: Option<String>,
}

/// 信令与账号认证过程的标准错误码。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// 消息体 JSON 或字段格式不合法。
    InvalidPayload,
    /// 主机 ID 不满足格式约束。
    InvalidHostId,
    /// 邮箱格式无效。
    InvalidEmail,
    /// 密码不符合长度/格式要求。
    InvalidPassword,
    /// 邮箱已被注册。
    EmailAlreadyExists,
    /// 未登录或会话令牌已过期/失效。
    AuthRequired,
    /// 邮箱或密码错误。
    AuthFailed,
    /// 目标主机离线或未绑定在当前账号下。
    HostNotFound,
    /// 主机 ID 已被其他在线实例占用或归属他人。
    HostIdTaken,
    /// 当前账号已在控制另一台设备，一次只能控制一台。
    AlreadyControlling,
    /// 目标设备正被另一个控制端占用，一台设备同时只能被一个控制端控制。
    HostBusy,
    /// 短时间内认证失败次数过多触发限流。
    RateLimited,
    /// 会话不存在或已结束。
    SessionNotFound,
    /// 当前账号或连接无权操作目标设备/会话。
    Unauthorized,
    /// 服务端内部错误。
    InternalError,
}

/// 控制端设备类型。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    Desktop,
    Mobile,
    Tablet,
}

/// 控制端操作系统或网页环境。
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

/// 控制端认证时可选上报的设备信息。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClientDeviceInfo {
    pub device_id: String,
    pub display_name: String,
    pub device_kind: DeviceKind,
    pub os: DeviceOs,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_host_id: Option<String>,
}

/// 已绑定控制端的设备资料和在线状态。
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

/// 信令通道 JSON 帧（按 `type` 字段区分消息类型）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SignalingMessage {
    /// 控制端使用登录后获得的 Bearer Token 完成 WebSocket 身份认证。
    ClientAuth {
        token: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        device: Option<ClientDeviceInfo>,
    },
    /// 服务端确认控制端已通过账号认证，并下发账号信息、名下绑定设备与当前活跃会话摘要。
    ClientAuthenticated {
        user: UserProfile,
        hosts: Vec<HostSummary>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        client_devices: Vec<ClientDeviceSummary>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        active_host_id: Option<String>,
    },
    /// 被控端首次使用邮箱+密码登录并自动绑定该设备至对应账号。
    HostLoginRegister {
        email: String,
        password: String,
        #[serde(default)]
        register_if_missing: bool,
        host_id: String,
        display_name: String,
        monitors: Vec<MonitorInfo>,
        capabilities: HostCapabilities,
    },
    /// 被控端使用已持久化的账号令牌重新上线并维持绑定关系。
    HostRegister {
        token: String,
        host_id: String,
        display_name: String,
        monitors: Vec<MonitorInfo>,
        capabilities: HostCapabilities,
    },
    /// 服务端确认被控端认证与绑定成功，返回账号资料、可持久化令牌及 ICE 服务器列表。
    HostRegistered {
        host_id: String,
        user: UserProfile,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        access_token: Option<String>,
        ice_servers: Vec<IceServerConfig>,
    },
    /// 被控端在线更新显示器或能力状态。
    HostUpdate {
        host_id: String,
        monitors: Vec<MonitorInfo>,
        capabilities: HostCapabilities,
    },
    /// 已认证控制端请求刷新本账号名下的绑定设备列表。
    ClientListHosts,
    /// 服务端下发本账号名下的全部绑定设备（含在线/离线与当前被控设备标识）。
    HostList {
        hosts: Vec<HostSummary>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        client_devices: Vec<ClientDeviceSummary>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        active_host_id: Option<String>,
    },
    /// 已认证控制端请求控制本账号名下的指定在线被控端。
    ///
    /// - 当账号当前已在控制其他设备且 `force_switch` 为 `false` 时，返回 `SessionRejected(AlreadyControlling)`；
    /// - 当用户显式确认切换（`force_switch = true`）时，服务端先关闭旧会话再建立新会话，严格保证一次只控制一台。
    SessionRequest {
        host_id: String,
        client_name: String,
        #[serde(default)]
        force_switch: bool,
    },
    /// 服务端通知被控端接受来自同一账号控制端的新会话。
    IncomingSession {
        session_id: String,
        client_id: String,
        client_name: String,
        ice_servers: Vec<IceServerConfig>,
    },
    /// 服务端通知控制端会话已获批，可以开始创建 WebRTC Offer。
    SessionAccepted {
        session_id: String,
        host: HostSummary,
        ice_servers: Vec<IceServerConfig>,
    },
    /// 会话请求被拒绝（未认证、设备离线、非本账号设备、或当前已在控制其他设备）。
    SessionRejected {
        host_id: String,
        code: ErrorCode,
        reason: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        active_host_id: Option<String>,
    },
    /// 转发 WebRTC SDP Offer（控制端 -> 被控端）。
    RtcOffer { session_id: String, sdp: String },
    /// 转发 WebRTC SDP Answer（被控端 -> 控制端）。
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
    /// 主动结束指定远程会话或通知对端会话终止。
    SessionClose {
        session_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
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
    fn signaling_v2_messages_round_trip() {
        let req = SignalingMessage::SessionRequest {
            host_id: "office-pc".to_string(),
            client_name: "Mobile Chrome".to_string(),
            force_switch: true,
        };
        let raw = serde_json::to_string(&req).expect("serialize");
        assert!(raw.contains(r#""type":"session_request""#));
        assert!(raw.contains(r#""force_switch":true"#));
        let decoded: SignalingMessage = serde_json::from_str(&raw).expect("deserialize");
        assert_eq!(req, decoded);
    }
}

#[cfg(test)]
mod client_device_tests {
    use super::*;
    use serde_json::{from_value, json, to_value};

    #[test]
    fn client_device_messages_round_trip() {
        let device = ClientDeviceInfo {
            device_id: "mobile-01".to_string(),
            display_name: "Phone".to_string(),
            device_kind: DeviceKind::Mobile,
            os: DeviceOs::Android,
            linked_host_id: None,
        };
        let auth = SignalingMessage::ClientAuth {
            token: "test-token".to_string(),
            device: Some(device),
        };
        let encoded = to_value(&auth).unwrap();
        assert_eq!(encoded["device"]["device_kind"], "mobile");
        assert_eq!(encoded["device"]["os"], "android");
        assert!(encoded["device"].get("linked_host_id").is_none());
        assert_eq!(from_value::<SignalingMessage>(encoded).unwrap(), auth);

        let list = SignalingMessage::HostList {
            hosts: Vec::new(),
            client_devices: vec![ClientDeviceSummary {
                device_id: "mobile-01".to_string(),
                display_name: "Phone".to_string(),
                device_kind: DeviceKind::Mobile,
                os: DeviceOs::Android,
                online: true,
                bound_at_ms: 123,
                last_seen_ms: 456,
                linked_host_id: Some("host-01".to_string()),
            }],
            active_host_id: Some("host-01".to_string()),
        };
        let encoded = to_value(&list).unwrap();
        assert_eq!(encoded["client_devices"][0]["online"], true);
        assert_eq!(encoded["client_devices"][0]["linked_host_id"], "host-01");
        assert_eq!(from_value::<SignalingMessage>(encoded).unwrap(), list);
    }

    #[test]
    fn client_device_fields_are_optional_on_the_v2_wire() {
        let frames = [
            json!({"type": "client_auth", "token": "test-token"}),
            json!({"type": "host_list", "hosts": []}),
            json!({"type": "client_authenticated", "hosts": [], "user": {
                "user_id": "user-01", "email": "user@example.com", "display_name": "User", "created_at_ms": 0,
            }}),
        ];
        for frame in frames {
            let decoded = from_value::<SignalingMessage>(frame.clone()).unwrap();
            assert_eq!(to_value(decoded).unwrap(), frame);
        }
    }
}
