//! Windows 被控端配置解析与本地会话令牌缓存模块。
//!
//! 职责：
//! - 支持从 TOML 配置文件、环境变量与命令行参数加载信令地址、邮箱/密码或令牌、设备标识及音视频参数；
//! - 校验 `host_id` 与邮箱格式，对帧率/码率进行安全区间裁剪；
//! - 管理本地持久化会话令牌文件（首次邮箱登录成功后自动保存，后续重启无需重复输入密码）。
//!
//! `clap` 读取启动参数和环境变量，`serde` 处理 TOML 配置与 JSON 缓存。协议库提供标识校验，
//! 令牌签发和失效处理由信令层驱动。

use std::fs;
use std::path::{Path, PathBuf};

use clap::{Parser, Subcommand, ValueEnum};
use serde::{Deserialize, Serialize};
use telekin_protocol::{DEFAULT_WINDOWS_IPC_PIPE, VideoCodec, validate_email, validate_host_id};

/// 启动配置、运行期画质调整和信令能力通告共用的视频帧率上限。
pub const MAX_STREAM_FPS: u32 = 120;

/// 启动配置与运行期画质调整共用的视频码率上限，单位为 kbps。
pub const MAX_STREAM_BITRATE_KBPS: u32 = 50_000;

/// 视频硬件/软件编码器偏好。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, ValueEnum, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum EncoderPreference {
    /// 自动探测可用硬件编码器（AMF -> NVENC -> QSV -> MF -> libx264）。
    #[default]
    Auto,
    /// AMD AMF 硬件 H.264 编码。
    Amf,
    /// NVIDIA NVENC 硬件 H.264 编码。
    Nvenc,
    /// Intel Quick Sync 硬件 H.264 编码。
    Qsv,
    /// Windows Media Foundation H.264 编码。
    Mf,
    /// 软件 libx264 极速零延迟编码。
    X264,
}

/// 被控端的可选管理命令。
#[derive(Debug, Clone, Subcommand)]
pub enum HostCommand {
    /// 管理以 SYSTEM 身份运行的 Windows 服务。
    Service {
        #[command(subcommand)]
        action: ServiceAction,
    },
}

/// Windows 服务管理操作。
#[derive(Debug, Clone, Subcommand)]
pub enum ServiceAction {
    /// 安装或更新以 SYSTEM 身份运行的自动启动服务。
    Install,
    /// 停止并卸载 Windows 服务。
    Uninstall,
    /// 查询 Windows 服务和虚拟显示器状态。
    Status,
    /// 由 Windows 服务管理器启动被控端。
    Run,
}

/// 由 `clap` 解析的启动参数，支持为指定选项从环境变量取值。
#[derive(Debug, Parser)]
#[command(
    name = "telekin-host",
    about = "Telekin Windows Rust 远程桌面被控端（邮箱账号自动绑定）"
)]
pub struct HostCli {
    #[command(subcommand)]
    pub command: Option<HostCommand>,
    /// 可选 TOML 配置文件路径。
    #[arg(short, long, global = true, env = "TELEKIN_HOST_CONFIG")]
    pub config: Option<PathBuf>,
    /// 信令服务 WebSocket 地址（例如 `wss://<SIGNALING_HOST>/ws`）。
    #[arg(long, env = "TELEKIN_SIGNALING_URL")]
    pub signaling_url: Option<String>,
    /// 账号登录邮箱（登录后自动绑定本机至该账号）。
    #[arg(long, env = "TELEKIN_EMAIL")]
    pub email: Option<String>,
    /// 账号登录密码（首次登录或令牌失效时使用）。
    #[arg(long, env = "TELEKIN_PASSWORD")]
    pub password: Option<String>,
    /// 若邮箱尚未注册，是否在首次启动时自动注册该账号。
    #[arg(long)]
    pub register: bool,
    /// 直接提供已签发的访问令牌（跳过邮箱密码登录）。
    #[arg(long, env = "TELEKIN_ACCESS_TOKEN")]
    pub token: Option<String>,
    /// 本地令牌缓存文件路径（用于断线或重启后免密自动重连）。
    #[arg(long, env = "TELEKIN_TOKEN_FILE")]
    pub token_file: Option<PathBuf>,
    /// 被控端唯一标识。
    #[arg(long, env = "TELEKIN_HOST_ID")]
    pub host_id: Option<String>,
    /// 展示名称。
    #[arg(long, env = "TELEKIN_DISPLAY_NAME")]
    pub display_name: Option<String>,
    /// 目标视频帧率（5~120）。
    #[arg(long, env = "TELEKIN_FPS")]
    pub fps: Option<u32>,
    /// 目标码率（kbps，300~50000）。
    #[arg(long, env = "TELEKIN_BITRATE_KBPS")]
    pub bitrate_kbps: Option<u32>,
    /// 最大输出宽度（0 表示原始分辨率）。
    #[arg(long, env = "TELEKIN_MAX_WIDTH")]
    pub max_width: Option<u32>,
    /// 默认捕获显示器索引。
    #[arg(long, env = "TELEKIN_MONITOR")]
    pub monitor_index: Option<u32>,
    /// 编码器偏好。
    #[arg(long, value_enum, env = "TELEKIN_ENCODER")]
    pub encoder: Option<EncoderPreference>,
    /// 禁用系统音频回采。
    #[arg(long)]
    pub no_audio: bool,
    /// 禁用剪贴板同步。
    #[arg(long)]
    pub no_clipboard: bool,
    /// 禁用远程键鼠注入（仅观摩模式，常用于自动化测试）。
    #[arg(long)]
    pub disable_input: bool,
    /// 使用内置合成动画测试画面替代物理屏采集（用于自动化联调测试）。
    #[arg(long)]
    pub test_pattern: bool,
    /// FFmpeg 可执行路径。
    #[arg(long, env = "TELEKIN_FFMPEG_PATH")]
    pub ffmpeg_path: Option<String>,
    /// 本机 MCP 外部 Agent 接入的 IPC 管道名称（Windows 命名管道）。
    #[arg(long, env = "TELEKIN_IPC_PIPE")]
    pub ipc_pipe: Option<String>,
    /// 禁用本机外部 MCP Agent IPC 监听服务。
    #[arg(long)]
    pub no_ipc: bool,
    /// 禁用 D3D11 GPU NV12 转换，强制使用 BGRA 采集路径。
    #[arg(long)]
    pub no_gpu_nv12: bool,
    /// 可选自定义 GPU 编解码黑名单策略 JSON 文件路径。
    #[arg(long, env = "TELEKIN_CODEC_POLICY")]
    pub codec_policy: Option<PathBuf>,
    /// 默认回采的系统音频播放设备 ID（为空时跟随系统默认设备）。
    #[arg(long, env = "TELEKIN_AUDIO_DEVICE")]
    pub audio_device_id: Option<String>,
}

/// 被控端 TOML 配置及启动后的生效值，供信令和媒体会话使用。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostConfig {
    #[serde(default = "default_signaling_url")]
    pub signaling_url: String,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub register_if_missing: bool,
    #[serde(default)]
    pub access_token: Option<String>,
    #[serde(default = "default_token_file")]
    pub token_file: PathBuf,
    #[serde(default = "default_host_id")]
    pub host_id: String,
    #[serde(default = "default_display_name")]
    pub display_name: String,
    #[serde(default = "default_fps")]
    pub fps: u32,
    #[serde(default = "default_bitrate_kbps")]
    pub bitrate_kbps: u32,
    #[serde(default = "default_max_width")]
    pub max_width: u32,
    #[serde(default)]
    pub monitor_index: u32,
    #[serde(default)]
    pub encoder: EncoderPreference,
    #[serde(default = "default_true")]
    pub audio_enabled: bool,
    #[serde(default = "default_true")]
    pub clipboard_enabled: bool,
    #[serde(default)]
    pub disable_input: bool,
    #[serde(default)]
    pub test_pattern: bool,
    #[serde(default = "default_ffmpeg_path")]
    pub ffmpeg_path: String,
    #[serde(default = "default_ipc_pipe")]
    pub ipc_pipe: String,
    #[serde(default)]
    pub disable_ipc: bool,
    /// 是否要求本机用户确认后才允许控制端接入（默认关闭，保留同账号无人值守直连）。
    #[serde(default)]
    pub require_consent: bool,
    /// 已永久信任的控制端名称列表（开启本机确认时自动放行）。
    #[serde(default)]
    pub trusted_clients: Vec<String>,
    /// 远程文件传输默认接收目录（为空时默认保存到用户 Downloads\Telekin）。
    #[serde(default)]
    pub file_receive_dir: Option<PathBuf>,
    /// 是否优先启用 D3D11 GPU NV12 色彩转换与缩放（默认开启）。
    #[serde(default = "default_true")]
    pub prefer_gpu_nv12: bool,
    /// 可选 JSON GPU 编解码策略覆盖文件路径。
    #[serde(default)]
    pub codec_policy_path: Option<PathBuf>,
    /// 运维显式禁用的硬件/FFmpeg 编码器列表（例如 `["amf"]` 或 `["hevc_nvenc"]`）。
    #[serde(default)]
    pub disabled_encoders: Vec<String>,
    /// 运维显式禁用的视频编解码器列表（例如 `["h265"]`）。
    #[serde(default)]
    pub disabled_codecs: Vec<VideoCodec>,
    /// 默认捕获的 WASAPI 音频播放设备 ID。
    #[serde(default)]
    pub audio_device_id: Option<String>,
    /// 二维码一次性配对码有效期（秒，30~900）。
    #[serde(default = "default_pair_ttl_secs")]
    pub pair_ttl_secs: u64,
}

fn default_pair_ttl_secs() -> u64 {
    180
}

/// 持久化到 JSON 的登录会话缓存，通过信令服务地址和账号邮箱约束令牌复用范围。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CachedHostSession {
    pub signaling_url: String,
    pub email: String,
    pub access_token: String,
}

pub const DEFAULT_SIGNALING_URL: &str = "wss://remote.wsnbb.shop/ws";

fn default_signaling_url() -> String {
    DEFAULT_SIGNALING_URL.to_string()
}

/// 优先使用 Windows 用户应用数据目录，其次使用用户主目录，最后使用当前目录。
fn default_token_file() -> PathBuf {
    if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
        return PathBuf::from(local_app).join("Telekin").join("host-session.json");
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".telekin").join("host-session.json");
    }
    PathBuf::from("telekin-host-session.json")
}

/// 读取机器名，优先使用 Windows 的 `COMPUTERNAME`，其次使用 `HOSTNAME`。
fn machine_name() -> Option<String> {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
}

/// 提供 CLI 和 TOML 配置的默认设备标识。
fn default_host_id() -> String {
    default_host_id_for_machine()
}

/// 将机器名转为小写并裁剪为至多 48 个字符，协议不允许的字符替换为连字符。
/// 缺少机器名或结果不足 3 个字符时使用 `telekin-win`。
pub fn default_host_id_for_machine() -> String {
    let raw = machine_name().unwrap_or_else(|| "telekin-win".to_string());
    let sanitized: String = raw
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                ch.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .take(48)
        .collect();
    if sanitized.len() >= 3 {
        sanitized
    } else {
        "telekin-win".to_string()
    }
}

/// 提供 CLI、TOML 配置与前端默认展示名称。
pub fn default_display_name() -> String {
    default_display_name_for_machine()
}

/// 使用机器名作为展示名称，环境变量未提供时使用 `Windows Desktop`。
pub fn default_display_name_for_machine() -> String {
    machine_name().unwrap_or_else(|| "Windows Desktop".to_string())
}

fn default_fps() -> u32 {
    30
}

fn default_bitrate_kbps() -> u32 {
    4000
}

fn default_max_width() -> u32 {
    1920
}

fn default_true() -> bool {
    true
}

fn default_ffmpeg_path() -> String {
    "ffmpeg".to_string()
}

fn default_ipc_pipe() -> String {
    DEFAULT_WINDOWS_IPC_PIPE.to_string()
}

/// 去掉配置值首尾的空白并保留显式路径。对于空值或默认命令名，优先使用随应用打包的
/// FFmpeg（安装目录同级的 `ffmpeg.exe` 或 `resources/ffmpeg.exe`，并兼容开发目录向上查找），
/// 找不到时返回 `ffmpeg` 供系统 PATH 查找。
pub fn resolve_ffmpeg_binary(configured: &str) -> String {
    let configured = configured.trim();
    if !configured.is_empty()
        && !configured.eq_ignore_ascii_case("ffmpeg")
        && !configured.eq_ignore_ascii_case("ffmpeg.exe")
    {
        return configured.to_string();
    }

    if let Ok(exe) = std::env::current_exe()
        && let Some(found) = find_bundled_ffmpeg(&exe)
    {
        return found.to_string_lossy().into_owned();
    }

    let binary_name = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    if let Ok(cwd) = std::env::current_dir() {
        let in_resources = cwd.join("resources").join(binary_name);
        if in_resources.is_file() {
            return in_resources.to_string_lossy().into_owned();
        }
    }
    default_ffmpeg_path()
}

/// 在可执行文件所在目录、相邻 `resources/` 子目录及开发构建的上级目录中查找内置 FFmpeg。
fn find_bundled_ffmpeg(exe: &std::path::Path) -> Option<std::path::PathBuf> {
    let binary_name = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    let mut dir = exe.parent()?;
    for _ in 0..5 {
        for candidate in [
            dir.join(binary_name),
            dir.join("resources").join(binary_name),
            dir.join("ffmpeg").join(binary_name),
        ] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        dir = dir.parent()?;
    }
    None
}

impl Default for HostConfig {
    fn default() -> Self {
        Self {
            signaling_url: default_signaling_url(),
            email: None,
            password: None,
            register_if_missing: false,
            access_token: None,
            token_file: default_token_file(),
            host_id: default_host_id(),
            display_name: default_display_name(),
            fps: default_fps(),
            bitrate_kbps: default_bitrate_kbps(),
            max_width: default_max_width(),
            monitor_index: 0,
            encoder: EncoderPreference::Auto,
            audio_enabled: true,
            clipboard_enabled: true,
            disable_input: false,
            test_pattern: false,
            ffmpeg_path: default_ffmpeg_path(),
            ipc_pipe: default_ipc_pipe(),
            disable_ipc: false,
            require_consent: false,
            trusted_clients: Vec::new(),
            file_receive_dir: None,
            prefer_gpu_nv12: true,
            codec_policy_path: None,
            disabled_encoders: Vec::new(),
            disabled_codecs: Vec::new(),
            audio_device_id: None,
            pair_ttl_secs: default_pair_ttl_secs(),
        }
    }
}

impl HostConfig {
    /// 以 TOML 或默认值为基础，合并 `clap` 解析的命令行和环境变量，再尝试与服务地址及邮箱匹配的缓存。
    /// 校验邮箱、设备标识及登录凭据，裁剪帧率和码率，配置无效时返回错误。
    pub fn load(cli: &HostCli) -> Result<Self, String> {
        let mut cfg = if let Some(path) = &cli.config {
            Self::from_file(path)?
        } else {
            Self::default()
        };

        if let Some(url) = &cli.signaling_url {
            cfg.signaling_url = url.trim().to_string();
        }
        if let Some(email) = &cli.email {
            cfg.email = Some(email.trim().to_string());
        }
        if let Some(password) = &cli.password {
            cfg.password = Some(password.clone());
        }
        if cli.register {
            cfg.register_if_missing = true;
        }
        if let Some(token) = &cli.token {
            cfg.access_token = Some(token.trim().to_string());
        }
        if let Some(tf) = &cli.token_file {
            cfg.token_file = tf.clone();
        }
        if let Some(id) = &cli.host_id {
            cfg.host_id = id.trim().to_string();
        }
        if let Some(name) = &cli.display_name {
            cfg.display_name = name.trim().to_string();
        }
        if let Some(fps) = cli.fps {
            cfg.fps = fps;
        }
        if let Some(bitrate) = cli.bitrate_kbps {
            cfg.bitrate_kbps = bitrate;
        }
        if let Some(max_width) = cli.max_width {
            cfg.max_width = max_width;
        }
        if let Some(idx) = cli.monitor_index {
            cfg.monitor_index = idx;
        }
        if let Some(enc) = cli.encoder {
            cfg.encoder = enc;
        }
        if cli.no_audio {
            cfg.audio_enabled = false;
        }
        if cli.no_clipboard {
            cfg.clipboard_enabled = false;
        }
        if cli.disable_input {
            cfg.disable_input = true;
        }
        if cli.test_pattern {
            cfg.test_pattern = true;
        }
        if let Some(ffmpeg) = &cli.ffmpeg_path {
            cfg.ffmpeg_path.clone_from(ffmpeg);
        }
        if let Some(ipc_pipe) = &cli.ipc_pipe {
            let trimmed = ipc_pipe.trim();
            if !trimmed.is_empty() {
                cfg.ipc_pipe = trimmed.to_string();
            }
        }
        if cli.no_ipc {
            cfg.disable_ipc = true;
        }
        if cli.no_gpu_nv12 {
            cfg.prefer_gpu_nv12 = false;
        }
        if let Some(policy_path) = &cli.codec_policy {
            cfg.codec_policy_path = Some(policy_path.clone());
        }
        if let Some(audio_device_id) = &cli.audio_device_id {
            cfg.audio_device_id = Some(audio_device_id.clone());
        }

        // 过滤模板占位符
        if cfg.email.as_deref() == Some("<ACCOUNT_EMAIL>") {
            cfg.email = None;
        }
        if cfg.password.as_deref() == Some("<ACCOUNT_PASSWORD>") {
            cfg.password = None;
        }
        if let Some(email) = cfg.email.as_deref() {
            cfg.email = Some(validate_email(email).map_err(|e| e.to_string())?);
        }

        // 若未显式传入令牌且未显式要求用新邮箱密码覆盖，尝试读取本地缓存会话令牌
        if cfg.access_token.is_none()
            && cfg.password.is_none()
            && let Some(cached) = load_cached_session(&cfg.token_file)
        {
            let url_matches = cached.signaling_url == cfg.signaling_url;
            let email_matches = cfg
                .email
                .as_deref()
                .map(|e| e == cached.email)
                .unwrap_or(true);
            if url_matches && email_matches {
                cfg.access_token = Some(cached.access_token);
                if cfg.email.is_none() {
                    cfg.email = Some(cached.email);
                }
            }
        }

        validate_host_id(&cfg.host_id).map_err(|e| e.to_string())?;
        cfg.fps = cfg.fps.clamp(5, MAX_STREAM_FPS);
        cfg.bitrate_kbps = cfg.bitrate_kbps.clamp(300, MAX_STREAM_BITRATE_KBPS);
        if cfg.display_name.trim().is_empty() {
            cfg.display_name = cfg.host_id.clone();
        }
        cfg.trusted_clients = cfg
            .trusted_clients
            .into_iter()
            .map(|name| name.trim().to_string())
            .filter(|name| !name.is_empty())
            .collect();
        if cfg
            .file_receive_dir
            .as_ref()
            .is_some_and(|dir| dir.as_os_str().is_empty() || dir.to_string_lossy().trim().is_empty())
        {
            cfg.file_receive_dir = None;
        }
        if cfg
            .codec_policy_path
            .as_ref()
            .is_some_and(|path| {
                path.as_os_str().is_empty() || path.to_string_lossy().trim().is_empty()
            })
        {
            cfg.codec_policy_path = None;
        }
        cfg.disabled_encoders = cfg
            .disabled_encoders
            .into_iter()
            .map(|enc| enc.trim().to_ascii_lowercase())
            .filter(|enc| !enc.is_empty())
            .collect();
        cfg.audio_device_id = cfg
            .audio_device_id
            .map(|id| id.trim().to_string())
            .filter(|id| !id.is_empty());

        // 视频和音频共享同一可执行文件路径。
        cfg.ffmpeg_path = resolve_ffmpeg_binary(&cfg.ffmpeg_path);
        Ok(cfg)
    }

    /// 从 TOML 文件读取配置并应用字段默认值，返回包含路径的读取或解析错误。
    pub fn from_file(path: &Path) -> Result<Self, String> {
        let content = fs::read_to_string(path)
            .map_err(|err| format!("读取被控端配置 {} 失败: {}", path.display(), err))?;
        toml::from_str(&content)
            .map_err(|err| format!("解析被控端配置 {} 失败: {}", path.display(), err))
    }
}

/// 读取 JSON 登录会话缓存，文件不可读或内容无效时返回 `None`。
pub fn load_cached_session(path: &Path) -> Option<CachedHostSession> {
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str::<CachedHostSession>(&raw).ok()
}

/// 创建缓存父目录并保存服务端签发的令牌，供后续重启重连。目录、序列化或写入失败时返回错误。
pub fn save_cached_session(path: &Path, session: &CachedHostSession) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("创建令牌目录 {} 失败: {e}", parent.display()))?;
    }
    let body = serde_json::to_string_pretty(session)
        .map_err(|e| format!("序列化令牌缓存失败: {e}"))?;
    fs::write(path, body).map_err(|e| format!("写入令牌缓存 {} 失败: {e}", path.display()))?;
    Ok(())
}

/// 尝试删除失效的令牌缓存，删除失败也允许信令层继续处理认证。
pub fn clear_cached_session(path: &Path) {
    let _ = fs::remove_file(path);
}

/// Windows 进程创建标志 `CREATE_NO_WINDOW`，防止 GUI 桌面端拉起 `ffmpeg` 等控制台子进程时弹出终端黑窗口。
#[cfg(windows)]
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// 构造静默子进程命令：Windows 下自动附加 `CREATE_NO_WINDOW`，避免桌面端弹出终端黑窗口。
pub fn new_hidden_command(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    let mut cmd = std::process::Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}


/// 默认状态目录：`%APPDATA%\Telekin`（Windows）或 `~/.config/telekin`。
pub fn state_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("TELEKIN_STATE_DIR")
        && !dir.trim().is_empty()
    {
        return PathBuf::from(dir);
    }
    if let Ok(appdata) = std::env::var("APPDATA")
        && !appdata.trim().is_empty()
    {
        return PathBuf::from(appdata).join("Telekin");
    }
    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        return PathBuf::from(home).join(".config").join("telekin");
    }
    PathBuf::from(".telekin")
}

/// 从命令行构建配对/被控配置（用于新前端与测试）。
pub fn default_pair_ttl_secs_value() -> u64 {
    default_pair_ttl_secs()
}


#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::{HostCli, HostCommand, ServiceAction, new_hidden_command, resolve_ffmpeg_binary};

    #[test]
    fn hidden_command_sets_program_without_failing_construction() {
        let cmd = new_hidden_command("ffmpeg");
        assert_eq!(cmd.get_program(), std::ffi::OsStr::new("ffmpeg"));
        #[cfg(windows)]
        {
            assert_eq!(super::CREATE_NO_WINDOW, 0x0800_0000);
            let output = new_hidden_command("cmd")
                .args(["/C", "echo", "telekin_ok"])
                .output()
                .expect("new_hidden_command should execute cmd echo on Windows");
            assert!(output.status.success());
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                stdout.contains("telekin_ok"),
                "expected hidden command output to contain telekin_ok, got: {stdout:?}"
            );
        }
        #[cfg(not(windows))]
        {
            let output = new_hidden_command("sh")
                .args(["-c", "echo telekin_ok"])
                .output()
                .expect("new_hidden_command should execute sh echo on Unix");
            assert!(output.status.success());
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                stdout.contains("telekin_ok"),
                "expected hidden command output to contain telekin_ok, got: {stdout:?}"
            );
        }
    }

    #[test]
    fn parses_foreground_cli_and_service_commands() {
        let cli = HostCli::try_parse_from(["telekin-host", "--signaling-url", "ws://localhost/ws"])
            .unwrap();
        assert!(cli.command.is_none());
        assert_eq!(cli.signaling_url.as_deref(), Some("ws://localhost/ws"));

        let cli = HostCli::try_parse_from([
            "telekin-host",
            "service",
            "run",
            "--config",
            "my config.toml",
        ])
        .unwrap();
        assert!(matches!(
            cli.command,
            Some(HostCommand::Service {
                action: ServiceAction::Run
            })
        ));
        assert_eq!(
            cli.config.as_deref(),
            Some(std::path::Path::new("my config.toml"))
        );
        let cli = HostCli::try_parse_from([
            "telekin-host",
            "--config",
            "host.toml",
            "service",
            "install",
        ])
        .unwrap();
        assert!(matches!(
            cli.command,
            Some(HostCommand::Service {
                action: ServiceAction::Install
            })
        ));
        assert_eq!(
            cli.config.as_deref(),
            Some(std::path::Path::new("host.toml"))
        );
    }

    /// 验证显式路径只裁剪空白，默认命令名在可执行文件同目录与系统路径之间选择。
    #[test]
    fn finds_bundled_ffmpeg_next_to_exe_or_in_resources() {
        let dir = std::env::temp_dir().join(format!(
            "telekin-bundled-ffmpeg-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join(if cfg!(windows) { "telekin-host.exe" } else { "telekin-host" });
        assert_eq!(super::find_bundled_ffmpeg(&exe), None);

        let resources = dir.join("resources");
        std::fs::create_dir_all(&resources).unwrap();
        let bundled = resources.join(if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" });
        std::fs::write(&bundled, b"stub").unwrap();
        assert_eq!(super::find_bundled_ffmpeg(&exe), Some(bundled.clone()));

        std::fs::remove_file(&bundled).unwrap();
        let sibling = dir.join(if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" });
        std::fs::write(&sibling, b"stub").unwrap();
        assert_eq!(super::find_bundled_ffmpeg(&exe), Some(sibling));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn resolves_ffmpeg_binary() {
        assert_eq!(
            resolve_ffmpeg_binary("  tools/ffmpeg custom.exe  "),
            "tools/ffmpeg custom.exe"
        );
        let default = resolve_ffmpeg_binary("ffmpeg");
        let binary_name = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
        let bundled = std::env::current_exe().unwrap().with_file_name(binary_name);
        if bundled.is_file() {
            assert_eq!(default, bundled.to_string_lossy().into_owned());
        } else {
            assert_eq!(default, "ffmpeg");
        }
        assert_eq!(resolve_ffmpeg_binary("  FFmpeg.ExE  "), default);
        assert_eq!(resolve_ffmpeg_binary("  "), default);
    }

    #[test]
    fn host_config_defaults_and_parses_v070_fields() {
        let legacy: super::HostConfig = toml::from_str(
            r#"
host_id = "office-pc"
fps = 60
"#,
        )
        .unwrap();
        assert!(!legacy.require_consent);
        assert!(legacy.trusted_clients.is_empty());
        assert!(legacy.file_receive_dir.is_none());
        assert!(legacy.prefer_gpu_nv12);
        assert!(legacy.codec_policy_path.is_none());
        assert!(legacy.disabled_encoders.is_empty());
        assert!(legacy.disabled_codecs.is_empty());
        assert!(legacy.audio_device_id.is_none());

        let configured: super::HostConfig = toml::from_str(
            r#"
host_id = "office-pc"
require_consent = true
trusted_clients = ["Laptop", "Tablet"]
file_receive_dir = "D:\\Drops"
prefer_gpu_nv12 = false
codec_policy_path = "C:\\ProgramData\\Telekin\\codec-policy.json"
disabled_encoders = ["amf", "hevc_nvenc"]
disabled_codecs = ["h265", "av1"]
audio_device_id = "{0.0.0.00000000}.{test-audio-endpoint}"
"#,
        )
        .unwrap();
        assert!(configured.require_consent);
        assert_eq!(configured.trusted_clients, vec!["Laptop", "Tablet"]);
        assert_eq!(
            configured.file_receive_dir.as_deref(),
            Some(std::path::Path::new(r"D:\Drops"))
        );
        assert!(!configured.prefer_gpu_nv12);
        assert_eq!(
            configured.codec_policy_path.as_deref(),
            Some(std::path::Path::new(
                r"C:\ProgramData\Telekin\codec-policy.json"
            ))
        );
        assert_eq!(configured.disabled_encoders, vec!["amf", "hevc_nvenc"]);
        assert_eq!(
            configured.disabled_codecs,
            vec![
                telekin_protocol::VideoCodec::H265,
                telekin_protocol::VideoCodec::Av1,
            ]
        );
        assert_eq!(
            configured.audio_device_id.as_deref(),
            Some("{0.0.0.00000000}.{test-audio-endpoint}")
        );
    }

    #[test]
    fn cli_flags_override_gpu_nv12_codec_policy_and_audio_device() {
        let cli = HostCli::try_parse_from([
            "telekin-host",
            "--token",
            "test-token",
            "--host-id",
            "gpu-policy-host",
            "--no-gpu-nv12",
            "--codec-policy",
            "custom-policy.json",
            "--audio-device-id",
            "  wasapi-endpoint-1  ",
        ])
        .unwrap();
        let cfg = super::HostConfig::load(&cli).unwrap();
        assert!(!cfg.prefer_gpu_nv12);
        assert_eq!(
            cfg.codec_policy_path.as_deref(),
            Some(std::path::Path::new("custom-policy.json"))
        );
        assert_eq!(cfg.audio_device_id.as_deref(), Some("wasapi-endpoint-1"));
    }
}
