//! Windows 主机身份、受信任手机列表与二维码生成。
//!
//! 持久化文件：
//! - `<state_dir>/host-identity.json`：host_id、Ed25519 主机密钥对、展示名；
//! - `<state_dir>/trusted-controllers.json`：用户选择「始终信任」的手机公钥列表。
//!
//! 绑定关系仅保存在 Windows 与 Android 两端，本模块不向服务端上传任何持久化数据。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use telekin_protocol::{
    PairingQrPayload, QR_PAYLOAD_VERSION, generate_ed25519_keypair, now_unix_ms,
    public_key_fingerprint, random_token_b64, validate_device_id, validate_signaling_url,
};

/// 持久化的主机身份。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostIdentity {
    pub host_id: String,
    pub host_public_key: String,
    pub host_private_key: String,
    pub display_name: String,
    pub created_at_ms: u64,
}

/// 受信任手机条目（用户选择「始终信任」时写入）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrustedController {
    pub controller_id: String,
    pub controller_name: String,
    pub controller_public_key: String,
    pub paired_at_ms: u64,
}

/// 受信任手机列表存储。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TrustedControllerStore {
    #[serde(default)]
    pub controllers: Vec<TrustedController>,
}

/// 解析并校验身份 JSON：host_id/公钥格式合法，且私钥派生公钥与 `host_public_key` 完全一致。
fn parse_valid_identity(raw: &str) -> Option<HostIdentity> {
    let identity: HostIdentity = serde_json::from_str(raw).ok()?;
    validate_device_id(&identity.host_id).ok()?;
    telekin_protocol::validate_public_key_b64(&identity.host_public_key).ok()?;
    let derived = telekin_protocol::ed25519_public_key_from_private(&identity.host_private_key).ok()?;
    if derived != identity.host_public_key {
        return None;
    }
    Some(identity)
}

impl HostIdentity {
    pub fn identity_path(state_dir: &Path) -> PathBuf {
        state_dir.join(crate::config::HOST_IDENTITY_FILE)
    }

    /// 加载本机身份；不存在时生成新的 Ed25519 身份并写入磁盘。
    pub fn load_or_create(state_dir: &Path, default_display_name: &str) -> Result<Self, String> {
        let path = Self::identity_path(state_dir);
        if path.is_file() {
            let raw = std::fs::read_to_string(&path).unwrap_or_default();
            if let Some(identity) = parse_valid_identity(&raw) {
                return Ok(identity);
            }
            // 身份文件损坏或公私钥不匹配会导致 HostHello 签名永久失败：备份损坏文件并重新生成。
            let backup = path.with_extension(format!("corrupt.{}.json.bak", std::process::id()));
            let _ = std::fs::rename(&path, &backup);
        }
        let (host_public_key, host_private_key) = generate_ed25519_keypair();
        // base64url 字符集（A-Za-z0-9-_）满足 device_id 规则
        let host_id = format!("win-{}", &random_token_b64(12)[..14]);
        let identity = Self {
            host_id,
            host_public_key,
            host_private_key,
            display_name: default_display_name.to_string(),
            created_at_ms: now_unix_ms(),
        };
        identity.save(state_dir)?;
        Ok(identity)
    }

    /// 原子写回身份文件。
    pub fn save(&self, state_dir: &Path) -> Result<(), String> {
        std::fs::create_dir_all(state_dir)
            .map_err(|err| format!("创建状态目录 {} 失败: {err}", state_dir.display()))?;
        let path = Self::identity_path(state_dir);
        let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
        let raw = serde_json::to_vec_pretty(self)
            .map_err(|err| format!("序列化主机身份失败: {err}"))?;
        std::fs::write(&tmp, raw).map_err(|err| format!("写入主机身份失败: {err}"))?;
        std::fs::rename(&tmp, &path).map_err(|err| format!("保存主机身份失败: {err}"))?;
        Ok(())
    }

    /// 生成一次性二维码载荷与 SVG 图像。
    pub fn build_pairing_qr(
        &self,
        signaling_url: &str,
        ttl_secs: u64,
    ) -> Result<PairingQr, String> {
        validate_signaling_url(signaling_url)
            .map_err(|_| "信令地址必须为 wss://（本地开发允许 ws://127.0.0.1）".to_string())?;
        let now = now_unix_ms();
        let payload = PairingQrPayload {
            version: QR_PAYLOAD_VERSION,
            signaling_url: signaling_url.to_string(),
            host_id: self.host_id.clone(),
            host_public_key: self.host_public_key.clone(),
            host_name: self.display_name.clone(),
            pair_nonce: random_token_b64(32),
            expires_at_ms: now.saturating_add(ttl_secs.saturating_mul(1000)),
        };
        let uri = payload
            .encode_uri()
            .map_err(|err| format!("编码二维码载荷失败: {err}"))?;
        let svg = render_qr_svg(&uri)?;
        let fingerprint = public_key_fingerprint(&self.host_public_key).unwrap_or_default();
        Ok(PairingQr {
            payload,
            uri,
            svg,
            fingerprint,
        })
    }
}

/// 一次二维码展示所需的完整数据。
#[derive(Debug, Clone)]
pub struct PairingQr {
    pub payload: PairingQrPayload,
    pub uri: String,
    pub svg: String,
    pub fingerprint: String,
}

/// 将二维码 URI 渲染为 SVG 字符串。
pub fn render_qr_svg(uri: &str) -> Result<String, String> {
    use qrcode::QrCode;
    use qrcode::render::svg;
    let code = QrCode::new(uri.as_bytes()).map_err(|err| format!("生成二维码失败: {err}"))?;
    Ok(code
        .render::<svg::Color>()
        .min_dimensions(280, 280)
        .quiet_zone(true)
        .dark_color(svg::Color("#0f172a"))
        .light_color(svg::Color("#ffffff"))
        .build())
}

impl TrustedControllerStore {
    pub fn store_path(state_dir: &Path) -> PathBuf {
        state_dir.join(crate::config::TRUSTED_CONTROLLERS_FILE)
    }

    pub fn load(state_dir: &Path) -> Self {
        let path = Self::store_path(state_dir);
        let Ok(raw) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str::<Self>(&raw).unwrap_or_default()
    }

    pub fn save(&self, state_dir: &Path) -> Result<(), String> {
        std::fs::create_dir_all(state_dir)
            .map_err(|err| format!("创建状态目录失败: {err}"))?;
        let path = Self::store_path(state_dir);
        let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
        let raw = serde_json::to_vec_pretty(self)
            .map_err(|err| format!("序列化受信任手机列表失败: {err}"))?;
        std::fs::write(&tmp, raw).map_err(|err| format!("写入受信任手机列表失败: {err}"))?;
        std::fs::rename(&tmp, &path).map_err(|err| format!("保存受信任手机列表失败: {err}"))?;
        Ok(())
    }

    pub fn find(&self, controller_id: &str) -> Option<&TrustedController> {
        self.controllers
            .iter()
            .find(|entry| entry.controller_id == controller_id)
    }

    pub fn upsert(&mut self, controller: TrustedController) {
        if let Some(existing) = self
            .controllers
            .iter_mut()
            .find(|entry| entry.controller_id == controller.controller_id)
        {
            *existing = controller;
        } else {
            self.controllers.push(controller);
        }
    }

    pub fn remove(&mut self, controller_id: &str) -> bool {
        let before = self.controllers.len();
        self.controllers
            .retain(|entry| entry.controller_id != controller_id);
        self.controllers.len() != before
    }

    pub fn clear(&mut self) -> Vec<String> {
        let ids = self
            .controllers
            .iter()
            .map(|entry| entry.controller_id.clone())
            .collect();
        self.controllers.clear();
        ids
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_or_create_regenerates_mismatched_or_corrupt_identity() {
        let base = std::env::temp_dir().join(format!(
            "telekin-identity-test-{}",
            std::process::id()
        ));
        let dir = base.join("a");
        let other_dir = base.join("b");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(&other_dir).unwrap();
        let first = HostIdentity::load_or_create(&dir, "PC-A").unwrap();
        let loaded = HostIdentity::load_or_create(&dir, "PC-A").unwrap();
        assert_eq!(first.host_id, loaded.host_id);

        let other = HostIdentity::load_or_create(&other_dir, "PC-B").unwrap();
        let mut tampered = loaded;
        tampered.host_public_key = other.host_public_key;
        std::fs::write(HostIdentity::identity_path(&dir), serde_json::to_string(&tampered).unwrap()).unwrap();
        let regenerated = HostIdentity::load_or_create(&dir, "PC-A").unwrap();
        assert_ne!(regenerated.host_public_key, tampered.host_public_key);
        let derived = telekin_protocol::ed25519_public_key_from_private(&regenerated.host_private_key).unwrap();
        assert_eq!(derived, regenerated.host_public_key);

        std::fs::write(HostIdentity::identity_path(&dir), b"{not valid json").unwrap();
        let recovered = HostIdentity::load_or_create(&dir, "PC-A").unwrap();
        assert_ne!(recovered.host_id, regenerated.host_id);

        std::fs::remove_dir_all(&base).unwrap();
    }
}
