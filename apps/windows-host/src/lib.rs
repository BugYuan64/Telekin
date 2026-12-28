//! Telekin Windows 极简被控端 Tauri 壳。
//!
//! 仅提供：
//! - 暖白极简主界面：设备状态、允许远程连接开关与「绑定设备」二维码绑定码弹窗；
//! - 配对弹窗确认（允许本次 / 始终信任 / 拒绝）；
//! - 齿轮设置抽屉：已绑定手机管理、Windows 服务/Agent IPC 与高级文件目录；
//! - 固定内置信令服务器与内置裁剪 FFmpeg，普通用户无需修改服务器、编码器或工具路径。
//! 所有网络、配对、媒体与输入逻辑都在 Rust 内核 `telekin-host` 中，无网页控制端。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State, WindowEvent};
use telekin_host::capture::enumerate_monitors;
use telekin_host::config::{DEFAULT_SIGNALING_URL, EncoderPreference, HostConfig};
use telekin_host::encoder::probe_encoder;
use telekin_host::identity::TrustedControllerStore;
use telekin_host::signaling::{
    HostAgentStatus, HostCommand, HostRunOptions, PairingDecision, PairingPromptKind,
    run_host_agent,
};
use telekin_protocol::{DEFAULT_WINDOWS_IPC_PIPE, MonitorInfo, public_key_fingerprint, validate_signaling_url};
use tokio::sync::{mpsc, oneshot, watch};

mod system_bridge;

/// 桌面端仅持久化用户真正需要的选项：是否允许远程连接、Agent IPC 开关与高级文件目录。
/// 信令服务器、显示名、编码器、FFmpeg 路径和画质参数均固定/自动处理，不再暴露给用户。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
struct HostSettings {
    allow_remote: bool,
    ipc_enabled: bool,
    file_receive_dir: String,
}

impl Default for HostSettings {
    fn default() -> Self {
        Self {
            allow_remote: true,
            ipc_enabled: true,
            file_receive_dir: String::new(),
        }
    }
}

fn settings_path() -> std::path::PathBuf {
    telekin_host::config::state_dir().join(telekin_host::config::HOST_SETTINGS_FILE)
}

fn load_settings() -> HostSettings {
    let path = settings_path();
    match std::fs::read_to_string(&path) {
        Ok(raw) => serde_json::from_str::<HostSettings>(&raw).unwrap_or_else(|_| HostSettings {
            allow_remote: false,
            ..HostSettings::default()
        }),
        Err(_) => HostSettings::default(),
    }
}

fn save_settings_file(settings: &HostSettings) -> Result<(), String> {
    let dir = telekin_host::config::state_dir();
    std::fs::create_dir_all(&dir).map_err(|err| format!("创建状态目录失败: {err}"))?;
    let path = settings_path();
    let tmp = path.with_extension("json.tmp");
    let raw = serde_json::to_vec_pretty(settings).map_err(|err| format!("序列化设置失败: {err}"))?;
    std::fs::write(&tmp, raw).map_err(|err| format!("写入设置失败: {err}"))?;
    std::fs::rename(&tmp, &path).map_err(|err| format!("保存设置失败: {err}"))?;
    Ok(())
}

fn build_config(settings: &HostSettings) -> Result<HostConfig, String> {
    // 桌面端固定使用内置信令服务器与自动探测参数，避免普通用户误改导致无法连接。
    let signaling_url = DEFAULT_SIGNALING_URL.to_string();
    validate_signaling_url(&signaling_url)
        .map_err(|_| "内置信令地址无效".to_string())?;
    Ok(HostConfig {
        signaling_url,
        host_id: telekin_host::config::default_host_id_for_machine(),
        display_name: telekin_host::config::default_display_name(),
        fps: 30,
        bitrate_kbps: 4000,
        max_width: 1920,
        monitor_index: 0,
        encoder: EncoderPreference::Auto,
        audio_enabled: true,
        clipboard_enabled: true,
        disable_input: false,
        test_pattern: false,
        ffmpeg_path: "ffmpeg".to_string(),
        ipc_pipe: DEFAULT_WINDOWS_IPC_PIPE.to_string(),
        disable_ipc: !settings.ipc_enabled,
        require_consent: false,
        trusted_clients: Vec::new(),
        file_receive_dir: if settings.file_receive_dir.trim().is_empty() {
            None
        } else {
            Some(std::path::PathBuf::from(settings.file_receive_dir.trim()))
        },
        prefer_gpu_nv12: true,
        codec_policy_path: None,
        disabled_encoders: Vec::new(),
        disabled_codecs: Vec::new(),
        audio_device_id: None,
        pair_ttl_secs: 180,
    })
}

#[derive(Debug, Clone, Serialize)]
struct HostStatusSnapshot {
    lifecycle: String,
    message: Option<String>,
    host_id: Option<String>,
    display_name: Option<String>,
    signaling_url: String,
    qr_svg: Option<String>,
    qr_uri: Option<String>,
    expires_at_ms: Option<u64>,
    fingerprint: Option<String>,
    trusted_controller_count: usize,
    encoder_label: Option<String>,
    monitor_count: usize,
    active_controller_name: Option<String>,
}

impl HostStatusSnapshot {
    fn initial(monitor_count: usize) -> Self {
        Self {
            lifecycle: "stopped".to_string(),
            message: None,
            host_id: None,
            display_name: Some(telekin_host::config::default_display_name()),
            signaling_url: DEFAULT_SIGNALING_URL.to_string(),
            qr_svg: None,
            qr_uri: None,
            expires_at_ms: None,
            fingerprint: None,
            trusted_controller_count: 0,
            encoder_label: None,
            monitor_count,
            active_controller_name: None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
struct MonitorDto {
    index: u32,
    name: String,
    width: u32,
    height: u32,
    left: i32,
    top: i32,
    primary: bool,
}

impl From<MonitorInfo> for MonitorDto {
    fn from(monitor: MonitorInfo) -> Self {
        Self {
            index: monitor.index,
            name: monitor.name,
            width: monitor.width,
            height: monitor.height,
            left: monitor.left,
            top: monitor.top,
            primary: monitor.primary,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
struct EnvInfo {
    supported: bool,
    ffmpeg_available: bool,
    detected_encoder: Option<String>,
    error: Option<String>,
    monitors: Vec<MonitorDto>,
}

#[derive(Debug, Clone, Serialize)]
struct RuntimePlatformInfo {
    os: String,
    app_version: String,
    can_embed_host: bool,
    /// 当前实例是否由 Windows 服务在用户会话中启动（此时 UI 负责运行被控端）。
    service_managed: bool,
}

#[derive(Debug, Clone, Serialize)]
struct TrustedControllerDto {
    controller_id: String,
    controller_name: String,
    controller_public_key: String,
    fingerprint: String,
    paired_at_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
struct PairingAlreadyBoundEvent {
    controller_id: String,
    controller_name: String,
}

#[derive(Debug, Clone, Serialize)]
struct PairingPromptEvent {
    request_id: String,
    kind: String,
    host_id: String,
    controller_id: String,
    controller_name: String,
    controller_public_key: String,
    fingerprint: String,
}

struct ManagerInner {
    app: Mutex<Option<AppHandle>>,
    status: Mutex<HostStatusSnapshot>,
    pending_prompts: Mutex<HashMap<String, oneshot::Sender<PairingDecision>>>,
}

impl ManagerInner {
    fn emit(&self, event: &str, payload: impl Serialize + Clone) {
        let app = self.app.lock().unwrap_or_else(|err| err.into_inner()).clone();
        if let Some(app) = app {
            let _ = app.emit(event, payload);
        }
    }

    fn update_status(&self, mutate: impl FnOnce(&mut HostStatusSnapshot)) {
        let snapshot = {
            let mut guard = self.status.lock().unwrap_or_else(|err| err.into_inner());
            mutate(&mut guard);
            guard.clone()
        };
        self.emit("host-status", snapshot);
    }
}

pub struct HostManager {
    inner: Arc<ManagerInner>,
    shutdown_tx: Mutex<Option<watch::Sender<bool>>>,
    command_tx: Mutex<Option<mpsc::Sender<HostCommand>>>,
}

impl HostManager {
    fn new() -> Self {
        let monitor_count = enumerate_monitors(false).len();
        Self {
            inner: Arc::new(ManagerInner {
                app: Mutex::new(None),
                status: Mutex::new(HostStatusSnapshot::initial(monitor_count)),
                pending_prompts: Mutex::new(HashMap::new()),
            }),
            shutdown_tx: Mutex::new(None),
            command_tx: Mutex::new(None),
        }
    }

    fn attach(&self, app: AppHandle) {
        *self.inner.app.lock().unwrap_or_else(|err| err.into_inner()) = Some(app);
    }

    fn snapshot(&self) -> HostStatusSnapshot {
        self.inner
            .status
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .clone()
    }

    async fn start(&self, settings: HostSettings) -> Result<HostStatusSnapshot, String> {
        if !settings.allow_remote {
            return Err("远程连接已关闭，请先打开「允许远程连接」".into());
        }
        self.stop();
        let config = build_config(&settings)?;
        let monitors_snapshot = enumerate_monitors(config.test_pattern);
        let encoder_info = {
            let ffmpeg_path = config.ffmpeg_path.clone();
            let encoder_pref = config.encoder;
            tokio::task::spawn_blocking(move || {
                (
                    enumerate_monitors(false),
                    probe_encoder(&ffmpeg_path, encoder_pref),
                )
            })
            .await
            .map_err(|err| format!("环境探测失败: {err}"))?
        };
        let (monitors, encoder_result) = encoder_info;
        let monitors = if monitors.is_empty() {
            monitors_snapshot
        } else {
            monitors
        };
        let encoder = encoder_result?;
        let monitor_count = monitors.len();

        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let (command_tx, command_rx) = mpsc::channel::<HostCommand>(16);
        *self.shutdown_tx.lock().unwrap_or_else(|err| err.into_inner()) = Some(shutdown_tx);
        *self.command_tx.lock().unwrap_or_else(|err| err.into_inner()) = Some(command_tx);

        {
            self.inner.update_status(|status| {
                status.lifecycle = "connecting".to_string();
                status.message = None;
                status.host_id = None;
                status.display_name = Some(config.display_name.clone());
                status.signaling_url = config.signaling_url.clone();
                status.qr_svg = None;
                status.qr_uri = None;
                status.expires_at_ms = None;
                status.fingerprint = None;
                status.encoder_label = Some(encoder.label().to_string());
                status.monitor_count = monitor_count;
                status.active_controller_name = None;
            });
        }

        let inner_status = Arc::clone(&self.inner);
        let inner_prompt = Arc::clone(&self.inner);
        let options = HostRunOptions {
            shutdown: shutdown_rx,
            commands: Some(command_rx),
            on_status: Arc::new(move |status| match status {
                HostAgentStatus::Stopped => {
                    inner_status.update_status(|s| {
                        s.lifecycle = "stopped".to_string();
                        s.qr_svg = None;
                        s.qr_uri = None;
                        s.expires_at_ms = None;
                        s.active_controller_name = None;
                    });
                }
                HostAgentStatus::Connecting => {
                    inner_status.update_status(|s| {
                        s.lifecycle = "connecting".to_string();
                        s.message = None;
                    });
                }
                HostAgentStatus::Online {
                    host_id,
                    display_name,
                    signaling_url,
                    qr_uri,
                    qr_svg,
                    expires_at_ms,
                    fingerprint,
                    trusted_controller_count,
                    qr_payload: _,
                } => {
                    inner_status.update_status(|s| {
                        s.lifecycle = "online".to_string();
                        s.message = None;
                        s.host_id = Some(host_id);
                        s.display_name = Some(display_name);
                        s.signaling_url = signaling_url;
                        s.qr_svg = Some(qr_svg);
                        s.qr_uri = Some(qr_uri);
                        s.expires_at_ms = Some(expires_at_ms);
                        s.fingerprint = Some(fingerprint);
                        s.trusted_controller_count = trusted_controller_count;
                        s.active_controller_name = None;
                    });
                }
                HostAgentStatus::Controlling {
                    host_id,
                    controller_name,
                    ..
                } => {
                    inner_status.update_status(|s| {
                        s.lifecycle = "controlling".to_string();
                        s.message = None;
                        s.host_id = Some(host_id);
                        s.active_controller_name = Some(controller_name);
                    });
                }
                HostAgentStatus::AlreadyBound {
                    controller_id,
                    controller_name,
                } => {
                    inner_status.emit(
                        "host-pairing-already-bound",
                        PairingAlreadyBoundEvent {
                            controller_id,
                            controller_name,
                        },
                    );
                }
                HostAgentStatus::Error { message } => {
                    inner_status.update_status(|s| {
                        s.lifecycle = "error".to_string();
                        s.message = Some(message);
                    });
                }
            }),
            on_prompt: Some(Arc::new(move |prompt, reply| {
                let kind = match prompt.kind {
                    PairingPromptKind::NewPairing => "new_pairing",
                    PairingPromptKind::Reconnect => "reconnect",
                    PairingPromptKind::SessionConsent => "session_consent",
                }
                .to_string();
                let event = PairingPromptEvent {
                    request_id: prompt.request_id.clone(),
                    kind,
                    host_id: prompt.host_id,
                    controller_id: prompt.controller_id,
                    controller_name: prompt.controller_name,
                    controller_public_key: prompt.controller_public_key,
                    fingerprint: prompt.fingerprint,
                };
                inner_prompt
                    .pending_prompts
                    .lock()
                    .unwrap_or_else(|err| err.into_inner())
                    .insert(event.request_id.clone(), reply);
                // 即使主窗口已最小化到托盘，配对/接入确认弹窗也要自动唤起主窗口。
                let prompt_app = {
                    let guard = inner_prompt.app.lock().unwrap_or_else(|err| err.into_inner());
                    guard.clone()
                };
                if let Some(app) = prompt_app {
                    show_main_window(&app);
                }
                inner_prompt.emit("host-prompt", event);
            })),
        };

        tauri::async_runtime::spawn(async move {
            run_host_agent(config, monitors, encoder, options).await;
        });

        Ok(self.snapshot())
    }

    fn stop(&self) -> HostStatusSnapshot {
        if let Some(tx) = self
            .shutdown_tx
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .take()
        {
            let _ = tx.send(true);
        }
        *self
            .command_tx
            .lock()
            .unwrap_or_else(|err| err.into_inner()) = None;
        self.inner
            .pending_prompts
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .clear();
        self.inner.update_status(|s| {
            s.lifecycle = "stopped".to_string();
            s.message = None;
            s.qr_svg = None;
            s.qr_uri = None;
            s.expires_at_ms = None;
            s.active_controller_name = None;
        });
        self.snapshot()
    }

    fn send_command(&self, command: HostCommand) -> bool {
        if let Some(tx) = self
            .command_tx
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .as_ref()
        {
            tx.try_send(command).is_ok()
        } else {
            false
        }
    }

    fn respond_prompt(&self, request_id: &str, decision: &str) -> bool {
        let decision = match decision {
            "allow_once" => PairingDecision::AllowOnce,
            "always" | "always_trust" => PairingDecision::AlwaysTrust,
            _ => PairingDecision::Reject,
        };
        let sender = self
            .inner
            .pending_prompts
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .remove(request_id);
        if let Some(sender) = sender {
            let _ = sender.send(decision);
            true
        } else {
            false
        }
    }
}

#[derive(Debug, Clone, Serialize)]
struct HostDataInfo {
    state_dir: String,
    legacy_state_dir: Option<String>,
    host_id: Option<String>,
    trusted_controller_count: usize,
}

fn host_data_info(manager: &Arc<HostManager>) -> HostDataInfo {
    HostDataInfo {
        state_dir: telekin_host::config::state_dir()
            .display()
            .to_string(),
        legacy_state_dir: telekin_host::config::legacy_state_dir()
            .filter(|legacy| *legacy != telekin_host::config::state_dir())
            .map(|legacy| legacy.display().to_string()),
        host_id: manager.snapshot().host_id,
        trusted_controller_count: trusted_controllers().len(),
    }
}

fn trusted_controllers() -> Vec<TrustedControllerDto> {
    let store = TrustedControllerStore::load(&telekin_host::config::state_dir());
    store
        .controllers
        .into_iter()
        .map(|entry| TrustedControllerDto {
            fingerprint: public_key_fingerprint(&entry.controller_public_key).unwrap_or_default(),
            controller_id: entry.controller_id,
            controller_name: entry.controller_name,
            controller_public_key: entry.controller_public_key,
            paired_at_ms: entry.paired_at_ms,
        })
        .collect()
}

#[cfg(target_os = "windows")]
pub fn run_embedded_service(config_path: Option<std::path::PathBuf>) -> Result<(), String> {
    let _ = tracing_subscriber::fmt().try_init();
    let (result_tx, result_rx) = std::sync::mpsc::sync_channel(1);
    telekin_host::service::run_windows_service_dispatcher(move |shutdown| {
        let result = telekin_host::service::run_service_host_session(
            config_path.as_deref(),
            shutdown,
        );
        let _ = result_tx.send(result);
    })?;
    result_rx
        .recv()
        .map_err(|_| "Windows 服务未返回被控端运行结果".to_string())?
}

#[tauri::command]
async fn probe_stage3_capabilities(
    _ffmpeg_path: Option<String>,
) -> Result<system_bridge::Stage3CapabilitiesSnapshot, String> {
    // 忽略 WebView 传入的可执行路径，只使用内置/系统解析的 FFmpeg，避免任意程序执行面。
    tokio::task::spawn_blocking(|| system_bridge::probe_stage3_capabilities_sync(None))
        .await
        .map_err(|err| format!("能力探测失败: {err}"))
}

#[tauri::command]
async fn manage_windows_service(action: String) -> Result<system_bridge::ServiceActionResult, String> {
    tokio::task::spawn_blocking(move || system_bridge::manage_windows_service_sync(&action))
        .await
        .map_err(|err| format!("服务管理任务失败: {err}"))
}

fn service_worker_mode() -> bool {
    std::env::var("TELEKIN_SERVICE_WORKER")
        .map(|value| value == "1")
        .unwrap_or(false)
}

#[tauri::command]
fn get_runtime_platform() -> RuntimePlatformInfo {
    RuntimePlatformInfo {
        os: std::env::consts::OS.to_string(),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        can_embed_host: cfg!(target_os = "windows"),
        service_managed: service_worker_mode(),
    }
}

#[tauri::command]
async fn probe_env(_ffmpeg_path: Option<String>) -> Result<EnvInfo, String> {
    // 忽略 WebView 传入的可执行路径，只使用内置/系统解析的 FFmpeg。
    let ffmpeg = "ffmpeg".to_string();
    let prefer = EncoderPreference::Auto;
    tokio::task::spawn_blocking(move || {
        let monitors = enumerate_monitors(false)
            .into_iter()
            .map(MonitorDto::from)
            .collect();
        match probe_encoder(&ffmpeg, prefer) {
            Ok(encoder) => EnvInfo {
                supported: true,
                ffmpeg_available: true,
                detected_encoder: Some(encoder.label().to_string()),
                error: None,
                monitors,
            },
            Err(err) => EnvInfo {
                supported: true,
                ffmpeg_available: false,
                detected_encoder: None,
                error: Some(err),
                monitors,
            },
        }
    })
    .await
    .map_err(|err| format!("环境探测失败: {err}"))
}

#[tauri::command]
fn get_host_settings() -> HostSettings {
    load_settings()
}

#[tauri::command]
fn save_host_settings(settings: HostSettings) -> Result<HostSettings, String> {
    build_config(&settings)?;
    save_settings_file(&settings)?;
    Ok(settings)
}

#[tauri::command]
fn get_host_status(manager: State<'_, Arc<HostManager>>) -> HostStatusSnapshot {
    manager.snapshot()
}

#[tauri::command]
async fn start_host(
    manager: State<'_, Arc<HostManager>>,
    settings: HostSettings,
) -> Result<HostStatusSnapshot, String> {
    if !settings.allow_remote {
        return Err("远程连接已关闭，请先打开「允许远程连接」".into());
    }
    build_config(&settings)?;
    save_settings_file(&settings)?;
    let manager = Arc::clone(manager.inner());
    manager.start(settings).await
}

#[tauri::command]
fn stop_host(manager: State<'_, Arc<HostManager>>) -> HostStatusSnapshot {
    manager.stop()
}

#[tauri::command]
fn refresh_qr(manager: State<'_, Arc<HostManager>>) -> bool {
    manager.send_command(HostCommand::RefreshQr)
}

#[tauri::command]
fn list_trusted_controllers() -> Vec<TrustedControllerDto> {
    trusted_controllers()
}

#[tauri::command]
fn get_host_data_info(manager: State<'_, Arc<HostManager>>) -> HostDataInfo {
    host_data_info(manager.inner())
}

#[tauri::command]
fn clear_host_identity_and_bindings(
    manager: State<'_, Arc<HostManager>>,
) -> Result<HostDataInfo, String> {
    let _ = manager.stop();
    let dir = telekin_host::config::state_dir();
    let mut targets = vec![dir];
    if let Some(legacy) = telekin_host::config::legacy_state_dir()
        && legacy != telekin_host::config::state_dir()
    {
        targets.push(legacy);
    }
    for target in targets {
        for name in [
            telekin_host::config::HOST_IDENTITY_FILE,
            telekin_host::config::TRUSTED_CONTROLLERS_FILE,
        ] {
            let path = target.join(name);
            if path.is_file() {
                std::fs::remove_file(&path)
                    .map_err(|err| format!("删除 {} 失败: {err}", path.display()))?;
            }
        }
    }
    manager.inner.update_status(|status| {
        status.host_id = None;
        status.fingerprint = None;
        status.qr_svg = None;
        status.qr_uri = None;
        status.expires_at_ms = None;
        status.trusted_controller_count = 0;
    });
    Ok(host_data_info(manager.inner()))
}

#[tauri::command]
fn revoke_controller(manager: State<'_, Arc<HostManager>>, controller_id: String) -> bool {
    let sent = manager.send_command(HostCommand::RevokeController(controller_id.clone()));
    if !sent {
        let dir = telekin_host::config::state_dir();
        let mut store = TrustedControllerStore::load(&dir);
        if store.remove(&controller_id) {
            let _ = store.save(&dir);
        }
        manager.inner.update_status(|status| {
            status.trusted_controller_count = trusted_controllers().len();
        });
        return true;
    }
    sent
}

#[tauri::command]
fn revoke_all_controllers(manager: State<'_, Arc<HostManager>>) -> bool {
    let sent = manager.send_command(HostCommand::RevokeAllControllers);
    if !sent {
        let dir = telekin_host::config::state_dir();
        let mut store = TrustedControllerStore::load(&dir);
        store.clear();
        let _ = store.save(&dir);
        manager.inner.update_status(|status| {
            status.trusted_controller_count = 0;
        });
        return true;
    }
    sent
}

#[tauri::command]
fn respond_pairing(
    manager: State<'_, Arc<HostManager>>,
    request_id: String,
    decision: String,
) -> bool {
    manager.respond_prompt(&request_id, &decision)
}

fn setup_tray(app: &AppHandle, manager: Arc<HostManager>) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, "show", "显示 Telekin 被控端", true, None::<&str>)?;
    let stop = MenuItem::with_id(app, "stop", "停止被控服务", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "完全退出", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &stop, &quit])?;
    let mut builder = TrayIconBuilder::new()
        .menu(&menu)
        .tooltip("Telekin 被控端")
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, event| match event.id().as_ref() {
            "show" => show_main_window(app),
            "stop" => {
                let _ = manager.stop();
            }
            "quit" => {
                let _ = manager.stop();
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }
    builder.build(app)?;
    Ok(())
}

fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

pub fn run() {
    let _ = tracing_subscriber::fmt().try_init();
    let manager = Arc::new(HostManager::new());
    let setup_manager = Arc::clone(&manager);

    tauri::Builder::default()
        .manage(Arc::clone(&manager))
        .setup(move |app| {
            if let Err(err) = telekin_host::config::migrate_legacy_state() {
                tracing::warn!(%err, "迁移旧版主机状态目录失败");
            }
            setup_manager.attach(app.handle().clone());
            setup_tray(app.handle(), Arc::clone(&setup_manager))?;
            if service_worker_mode()
                && let Some(window) = app.get_webview_window("main")
            {
                let _ = window.hide();
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_runtime_platform,
            probe_env,
            get_host_settings,
            save_host_settings,
            get_host_status,
            start_host,
            stop_host,
            refresh_qr,
            list_trusted_controllers,
            get_host_data_info,
            clear_host_identity_and_bindings,
            revoke_controller,
            revoke_all_controllers,
            respond_pairing,
            probe_stage3_capabilities,
            manage_windows_service,
        ])
        .run(tauri::generate_context!())
        .expect("无法运行 Telekin Windows 被控端");
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_config_uses_fixed_server_and_auto_defaults() {
        let config = build_config(&HostSettings::default()).expect("config");
        assert_eq!(config.signaling_url, DEFAULT_SIGNALING_URL);
        assert_eq!(config.display_name, telekin_host::config::default_display_name());
        assert_eq!(config.encoder, EncoderPreference::Auto);
        assert_eq!(config.ffmpeg_path, "ffmpeg");
        assert_eq!(config.fps, 30);
        assert_eq!(config.bitrate_kbps, 4000);
        assert_eq!(config.max_width, 1920);
        assert_eq!(config.monitor_index, 0);
        assert!(config.audio_enabled);
        assert!(config.clipboard_enabled);
        assert!(!config.test_pattern);
        assert!(!config.disable_ipc);
        assert_eq!(config.pair_ttl_secs, 180);
        assert!(config.file_receive_dir.is_none());
    }

    #[test]
    fn build_config_keeps_advanced_ipc_and_file_settings() {
        let settings = HostSettings {
            allow_remote: false,
            ipc_enabled: false,
            file_receive_dir: "D:\\TelekinDrops".to_string(),
        };
        let config = build_config(&settings).expect("config");
        assert!(config.disable_ipc);
        assert_eq!(
            config.file_receive_dir.as_deref(),
            Some(std::path::Path::new("D:\\TelekinDrops"))
        );
    }
}
