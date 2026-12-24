//! 设备身份、二维码配对载荷与 Ed25519 签名辅助。
//!
//! 职责：
//! - 定义 Windows 端展示、Android 端扫描的 `telekin://pair` 载荷；
//! - 生成/加载 Ed25519 设备密钥并提供签名/验签与公钥指纹；
//! - 定义主机配对确认、控制端挑战应答使用的签名消息格式。
//!
//! 本模块不引入网络或平台依赖，服务端、被控端、Android 内核共用同一套格式。

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use rand::RngCore;
use rand::rngs::OsRng;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// 二维码载荷版本。
pub const QR_PAYLOAD_VERSION: u8 = 1;
/// 二维码自定义 URI 前缀。
pub const PAIR_URI_PREFIX: &str = "telekin://pair?d=";
/// 主机 Hello 签名前缀。
pub const HOST_HELLO_SIG_PREFIX: &str = "TELEKIN-HOST-HELLO-v1";
/// 配对确认签名前缀。
pub const PAIR_SIG_PREFIX: &str = "TELEKIN-PAIR-v1";
/// 控制端挑战应答签名前缀。
pub const AUTH_SIG_PREFIX: &str = "TELEKIN-AUTH-v1";
/// 主机授权确认签名前缀。
pub const AUTHORIZED_SIG_PREFIX: &str = "TELEKIN-AUTHORIZED-v1";

/// 设备标识格式校验错误。
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum PairingValidationError {
    #[error("设备标识必须为 3~64 位字母、数字、连字符或下划线")]
    InvalidDeviceId,
    #[error("二维码载荷格式无效: {0}")]
    InvalidQrPayload(String),
    #[error("信令地址必须是 wss://（本地开发允许 ws://127.0.0.1）")]
    InvalidSignalingUrl,
}

/// 校验主机或控制端设备标识（3~64 位 ASCII 字母、数字、`-` 或 `_`）。
pub fn validate_device_id(device_id: &str) -> Result<(), PairingValidationError> {
    let len = device_id.len();
    if !(3..=64).contains(&len) {
        return Err(PairingValidationError::InvalidDeviceId);
    }
    if !device_id
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(PairingValidationError::InvalidDeviceId);
    }
    Ok(())
}

/// 兼容旧名称的主机 ID 校验。
pub fn validate_host_id(host_id: &str) -> Result<(), PairingValidationError> {
    validate_device_id(host_id)
}

/// 校验信令 WebSocket 地址：生产必须 `wss://`，仅允许本机回环使用 `ws://`。
pub fn validate_signaling_url(raw: &str) -> Result<(), PairingValidationError> {
    let url = raw.trim();
    if url.is_empty() || url.chars().any(char::is_whitespace) {
        return Err(PairingValidationError::InvalidSignalingUrl);
    }
    if let Some(rest) = url.strip_prefix("wss://") {
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        if authority.is_empty() || authority.contains('@') {
            return Err(PairingValidationError::InvalidSignalingUrl);
        }
        return Ok(());
    }
    // 仅允许精确回环 authority（可带端口/路径），拒绝 localhost.evil.com 之类前缀绕过。
    let Some(rest) = url.strip_prefix("ws://") else {
        return Err(PairingValidationError::InvalidSignalingUrl);
    };
    let host_port = rest.split(['/', '?', '#']).next().unwrap_or("");
    let (host, port) = if let Some(rest) = host_port.strip_prefix("[::1]") {
        let port = if rest.is_empty() {
            None
        } else if let Some(port) = rest.strip_prefix(':') {
            Some(port)
        } else {
            return Err(PairingValidationError::InvalidSignalingUrl);
        };
        ("[::1]", port)
    } else {
        match host_port.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (host_port, None),
        }
    };
    let loopback = matches!(host, "127.0.0.1" | "localhost" | "[::1]");
    if !loopback {
        return Err(PairingValidationError::InvalidSignalingUrl);
    }
    if let Some(port) = port
        && (port.is_empty() || port.parse::<u16>().is_err())
    {
        return Err(PairingValidationError::InvalidSignalingUrl);
    }
    Ok(())
}

/// Windows 端二维码载荷；Android 解析后用于连接信令、验证主机签名和固定主机公钥。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PairingQrPayload {
    /// 二维码载荷版本。
    #[serde(rename = "v")]
    pub version: u8,
    /// 信令 WebSocket 地址。
    #[serde(rename = "srv")]
    pub signaling_url: String,
    /// 被控端主机 ID。
    #[serde(rename = "hid")]
    pub host_id: String,
    /// 被控端 Ed25519 公钥（Base64URL 无填充）。
    #[serde(rename = "hpk")]
    pub host_public_key: String,
    /// 被控端展示名称。
    #[serde(rename = "name")]
    pub host_name: String,
    /// 一次性随机配对码（Base64URL 无填充）。
    #[serde(rename = "nonce")]
    pub pair_nonce: String,
    /// 配对码过期时间（Unix 毫秒）。
    #[serde(rename = "exp")]
    pub expires_at_ms: u64,
}

impl PairingQrPayload {
    /// 校验载荷字段合法性。
    pub fn validate(&self) -> Result<(), PairingValidationError> {
        if self.version != QR_PAYLOAD_VERSION {
            return Err(PairingValidationError::InvalidQrPayload(format!(
                "不支持的二维码版本 {}",
                self.version
            )));
        }
        validate_signaling_url(&self.signaling_url)?;
        validate_device_id(&self.host_id)
            .map_err(|_| PairingValidationError::InvalidQrPayload("host_id 不合法".into()))?;
        validate_public_key_b64(&self.host_public_key)
            .map_err(|_| PairingValidationError::InvalidQrPayload("主机公钥不合法".into()))?;
        let nonce_len = URL_SAFE_NO_PAD
            .decode(self.pair_nonce.as_bytes())
            .map(|bytes| bytes.len())
            .map_err(|_| PairingValidationError::InvalidQrPayload("pair_nonce 编码不合法".into()))?;
        if nonce_len < 16 {
            return Err(PairingValidationError::InvalidQrPayload(
                "pair_nonce 熵不足".into(),
            ));
        }
        if self.expires_at_ms == 0 {
            return Err(PairingValidationError::InvalidQrPayload(
                "缺少过期时间".into(),
            ));
        }
        Ok(())
    }

    /// 编码为二维码 URI（JSON -> Base64URL -> `telekin://pair?d=`）。
    pub fn encode_uri(&self) -> Result<String, PairingValidationError> {
        self.validate()?;
        let json = serde_json::to_vec(self)
            .map_err(|err| PairingValidationError::InvalidQrPayload(err.to_string()))?;
        Ok(format!(
            "{PAIR_URI_PREFIX}{}",
            URL_SAFE_NO_PAD.encode(json)
        ))
    }

    /// 解析并校验二维码 URI。
    pub fn parse_uri(raw: &str) -> Result<Self, PairingValidationError> {
        let trimmed = raw.trim();
        let encoded = trimmed
            .strip_prefix(PAIR_URI_PREFIX)
            .ok_or_else(|| PairingValidationError::InvalidQrPayload("不是 Telekin 配对二维码".into()))?;
        let bytes = URL_SAFE_NO_PAD
            .decode(encoded.as_bytes())
            .map_err(|_| PairingValidationError::InvalidQrPayload("Base64 编码无效".into()))?;
        let payload: Self = serde_json::from_slice(&bytes)
            .map_err(|err| PairingValidationError::InvalidQrPayload(err.to_string()))?;
        payload.validate()?;
        Ok(payload)
    }
}

/// 当前 Unix 毫秒时间戳。
pub fn now_unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// 生成随机字节并返回 Base64URL 无填充字符串。
pub fn random_token_b64(byte_len: usize) -> String {
    let mut bytes = vec![0u8; byte_len];
    OsRng.fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

/// 计算 UTF-8 字符串的 SHA-256 十六进制摘要。
pub fn sha256_hex(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    hex::encode(hasher.finalize())
}

/// 生成新的 Ed25519 密钥对，返回 `(公钥 Base64URL, 私钥种子 Base64URL)`。
pub fn generate_ed25519_keypair() -> (String, String) {
    let signing = SigningKey::generate(&mut OsRng);
    let public = URL_SAFE_NO_PAD.encode(signing.verifying_key().to_bytes());
    let private = URL_SAFE_NO_PAD.encode(signing.to_bytes());
    (public, private)
}

/// 由私钥种子计算公钥 Base64URL。
pub fn ed25519_public_key_from_private(private_b64: &str) -> Result<String, String> {
    let signing = parse_signing_key(private_b64)?;
    Ok(URL_SAFE_NO_PAD.encode(signing.verifying_key().to_bytes()))
}

/// 对 UTF-8 消息签名，返回签名 Base64URL。
pub fn ed25519_sign(private_b64: &str, message: &str) -> Result<String, String> {
    let signing = parse_signing_key(private_b64)?;
    let signature = signing.sign(message.as_bytes());
    Ok(URL_SAFE_NO_PAD.encode(signature.to_bytes()))
}

/// 使用公钥验证消息签名。
pub fn ed25519_verify(public_b64: &str, message: &str, signature_b64: &str) -> Result<(), String> {
    let verifying = parse_verifying_key(public_b64)?;
    let sig_bytes = URL_SAFE_NO_PAD
        .decode(signature_b64.as_bytes())
        .map_err(|_| "签名 Base64 编码无效".to_string())?;
    let signature =
        Signature::from_slice(&sig_bytes).map_err(|_| "签名长度无效".to_string())?;
    verifying
        .verify(message.as_bytes(), &signature)
        .map_err(|_| "签名校验失败".to_string())
}

/// 校验公钥字符串可解码为 32 字节 Ed25519 公钥。
pub fn validate_public_key_b64(public_b64: &str) -> Result<(), String> {
    parse_verifying_key(public_b64).map(|_| ())
}

/// 计算公钥指纹：对公钥 32 字节取 SHA-256，返回末尾 8 位十六进制大写字符串。
pub fn public_key_fingerprint(public_b64: &str) -> Result<String, String> {
    let verifying = parse_verifying_key(public_b64)?;
    let digest = Sha256::digest(verifying.to_bytes());
    let hex_str = hex::encode(digest);
    Ok(hex_str[hex_str.len() - 8..].to_ascii_uppercase())
}

fn parse_signing_key(private_b64: &str) -> Result<SigningKey, String> {
    let bytes = URL_SAFE_NO_PAD
        .decode(private_b64.as_bytes())
        .map_err(|_| "私钥 Base64 编码无效".to_string())?;
    let seed: [u8; 32] = bytes
        .try_into()
        .map_err(|_| "私钥长度必须为 32 字节".to_string())?;
    Ok(SigningKey::from_bytes(&seed))
}

fn parse_verifying_key(public_b64: &str) -> Result<VerifyingKey, String> {
    let bytes = URL_SAFE_NO_PAD
        .decode(public_b64.as_bytes())
        .map_err(|_| "公钥 Base64 编码无效".to_string())?;
    let key_bytes: [u8; 32] = bytes
        .try_into()
        .map_err(|_| "公钥长度必须为 32 字节".to_string())?;
    VerifyingKey::from_bytes(&key_bytes).map_err(|_| "公钥格式无效".to_string())
}

/// 主机上线 Hello 的签名消息。
pub fn host_hello_sig_message(
    host_id: &str,
    host_public_key: &str,
    display_name: &str,
    timestamp_ms: u64,
) -> String {
    format!("{HOST_HELLO_SIG_PREFIX}|{host_id}|{host_public_key}|{display_name}|{timestamp_ms}")
}

/// 主机配对确认（PairAccepted）的签名消息。
pub fn pair_accepted_sig_message(
    host_id: &str,
    controller_id: &str,
    controller_public_key: &str,
    timestamp_ms: u64,
) -> String {
    format!(
        "{PAIR_SIG_PREFIX}|{host_id}|{controller_id}|{controller_public_key}|{timestamp_ms}"
    )
}

/// 控制端挑战应答（AuthProof）的签名消息。
pub fn auth_proof_sig_message(host_id: &str, controller_id: &str, nonce: &str) -> String {
    format!("{AUTH_SIG_PREFIX}|{host_id}|{controller_id}|{nonce}")
}

/// 主机授权确认（ControllerAuthorized）的签名消息。
pub fn host_authorized_sig_message(host_id: &str, controller_id: &str, nonce: &str) -> String {
    format!("{AUTHORIZED_SIG_PREFIX}|{host_id}|{controller_id}|{nonce}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qr_payload_round_trip_and_validate() {
        let (public, _private) = generate_ed25519_keypair();
        let payload = PairingQrPayload {
            version: QR_PAYLOAD_VERSION,
            signaling_url: "wss://relay.example.com/ws".into(),
            host_id: "win-desktop-01".into(),
            host_public_key: public,
            host_name: "Office PC".into(),
            pair_nonce: random_token_b64(32),
            expires_at_ms: now_unix_ms() + 120_000,
        };
        let uri = payload.encode_uri().expect("encode");
        assert!(uri.starts_with(PAIR_URI_PREFIX));
        assert_eq!(PairingQrPayload::parse_uri(&uri).expect("parse"), payload);
        assert!(PairingQrPayload::parse_uri("https://example.com")
            .is_err());
    }

    #[test]
    fn ed25519_sign_and_verify() {
        let (public, private) = generate_ed25519_keypair();
        let msg = auth_proof_sig_message("host-1", "phone-1", "nonce-1");
        let sig = ed25519_sign(&private, &msg).expect("sign");
        ed25519_verify(&public, &msg, &sig).expect("verify");
        ed25519_verify(&public, "tampered", &sig).expect_err("tampered must fail");
        assert_eq!(public_key_fingerprint(&public).unwrap().len(), 8);
    }

    #[test]
    fn rejects_insecure_signaling_urls() {
        assert!(validate_signaling_url("wss://relay.example.com/ws").is_ok());
        assert!(validate_signaling_url("ws://127.0.0.1:9000/ws").is_ok());
        assert!(validate_signaling_url("ws://localhost/ws").is_ok());
        assert!(validate_signaling_url("ws://[::1]:9000/ws").is_ok());
        assert!(validate_signaling_url("ws://localhost.evil.com/ws").is_err());
        assert!(validate_signaling_url("ws://127.0.0.1.evil.com/ws").is_err());
        assert!(validate_signaling_url("ws://localhost:notaport/ws").is_err());
        assert!(validate_signaling_url("wss://").is_err());
        assert!(validate_signaling_url("wss://user@evil.com/ws").is_err());
        assert!(validate_signaling_url("http://example.com").is_err());
        assert!(validate_signaling_url("ws://example.com/ws").is_err());
    }
}
