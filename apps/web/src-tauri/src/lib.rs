//! Telekin 的 Tauri 应用入口。负责运行时初始化、IPC 注册和桌面窗口关闭行为。
//! Windows 支持进程内被控端和 SCM 服务入口，移动端通过共享命令读取平台及能力信息。

mod host_service;
mod system_bridge;
mod tray;

use std::sync::Arc;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};

use serde::Serialize;
use system_bridge::{ServiceActionResult, Stage3CapabilitiesSnapshot};
use tauri::{AppHandle, State};
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use tauri::{LogicalSize, Manager, PhysicalSize, Size, WebviewWindow, WindowEvent};

use host_service::{
    HostServiceManager, LocalHostEnvInfo, LocalHostStatusSnapshot, RuntimePlatformInfo,
    StartLocalHostParams,
};

/// 返回原生平台、应用版本以及当前构建是否支持内嵌被控服务。
#[tauri::command]
fn get_runtime_platform() -> RuntimePlatformInfo {
    RuntimePlatformInfo {
        is_tauri: true,
        os: std::env::consts::OS.to_string(),
        can_host_desktop: cfg!(target_os = "windows"),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
    }
}

/// 使用可选的 FFmpeg 路径探测本机环境，探测错误由返回对象携带。
#[tauri::command]
async fn probe_local_host_env(
    manager: State<'_, Arc<HostServiceManager>>,
    ffmpeg_path: Option<String>,
) -> Result<LocalHostEnvInfo, String> {
    Ok(manager.probe_env(ffmpeg_path).await)
}

/// 读取最近的服务状态，供页面初次加载或重新连接事件监听时使用。
#[tauri::command]
fn get_local_host_status(manager: State<'_, Arc<HostServiceManager>>) -> LocalHostStatusSnapshot {
    manager.snapshot()
}

/// 使用当前账号令牌启动被控服务，参数无效或无法完成环境探测时返回错误。
#[tauri::command]
async fn start_local_host(
    app: AppHandle,
    manager: State<'_, Arc<HostServiceManager>>,
    params: StartLocalHostParams,
) -> Result<LocalHostStatusSnapshot, String> {
    manager.start(app, params).await
}

/// 停止被控服务并返回最终快照，托盘和前端共享同一套停止流程。
#[tauri::command]
async fn stop_local_host(
    app: AppHandle,
    manager: State<'_, Arc<HostServiceManager>>,
) -> Result<LocalHostStatusSnapshot, String> {
    Ok(manager.stop(&app).await)
}

/// 悬浮小窗原生窗口状态快照，与前端 `MiniWindowState` 一一对应。
#[derive(Clone, Serialize)]
struct MiniWindowState {
    enabled: bool,
    always_on_top: bool,
    opacity: f64,
    supported: bool,
}

/// 记录进入悬浮小窗前的桌面窗口物理尺寸，退出时用于恢复原始尺寸。
#[cfg(not(any(target_os = "android", target_os = "ios")))]
#[derive(Default)]
struct MiniWindowRestoreState {
    inner: Mutex<MiniWindowRestoreInner>,
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
#[derive(Default)]
struct MiniWindowRestoreInner {
    previous_size: Option<(u32, u32)>,
    enabled: bool,
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
impl MiniWindowRestoreState {
    /// 仅在首次进入悬浮小窗时记录窗口原始尺寸，避免调整小窗参数时覆盖还原目标。
    fn enter_with_size(&self, capture_size: impl FnOnce() -> Option<(u32, u32)>) {
        let already_enabled = {
            let guard = self.inner.lock().unwrap_or_else(|error| error.into_inner());
            guard.enabled
        };
        if already_enabled {
            return;
        }
        let size = capture_size();
        let mut guard = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        if !guard.enabled {
            guard.previous_size = size;
            guard.enabled = true;
        }
    }

    /// 退出悬浮小窗并返回进入前保存的物理尺寸。
    fn exit_and_take_size(&self) -> Option<(u32, u32)> {
        let mut guard = self.inner.lock().unwrap_or_else(|error| error.into_inner());
        guard.enabled = false;
        guard.previous_size.take()
    }
}

/// 将悬浮小窗透明度裁剪至安全范围 `0.35..=1.0`，无效值回退至 `1.0`。
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn clamp_mini_window_opacity(opacity: Option<f64>) -> f64 {
    match opacity {
        Some(value) if value.is_finite() => value.clamp(0.35, 1.0),
        _ => 1.0,
    }
}

/// 将悬浮小窗目标逻辑尺寸裁剪至可用范围（默认 520×310）。
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn clamp_mini_window_size(width: Option<u32>, height: Option<u32>) -> (u32, u32) {
    (
        width.unwrap_or(520).clamp(320, 1280),
        height.unwrap_or(310).clamp(200, 820),
    )
}

/// 尽力更新 Windows 原生窗口透明度，失败仅记录调试日志，不阻塞小窗切换。
#[cfg(target_os = "windows")]
fn apply_window_opacity(window: &WebviewWindow, opacity: f64) {
    match window.hwnd() {
        Ok(hwnd) => {
            if let Err(error) =
                telekin_host::display::set_window_opacity(hwnd.0 as isize, opacity)
            {
                tracing::debug!(%error, "设置悬浮小窗透明度失败");
            }
        }
        Err(error) => {
            tracing::debug!(%error, "获取悬浮小窗句柄失败");
        }
    }
}

/// 更新当前进程内的窗口关闭偏好并返回生效值。
#[tauri::command]
fn set_minimize_to_tray(manager: State<'_, Arc<HostServiceManager>>, enabled: bool) -> bool {
    manager.set_minimize_to_tray(enabled)
}

/// 切换桌面端原生悬浮小窗模式（置顶、最小尺寸放宽、尺寸调整与 Windows 透明度）。
#[cfg(not(any(target_os = "android", target_os = "ios")))]
#[tauri::command]
fn set_mini_window_mode(
    window: WebviewWindow,
    state: State<'_, MiniWindowRestoreState>,
    enabled: bool,
    always_on_top: bool,
    width: Option<u32>,
    height: Option<u32>,
    opacity: Option<f64>,
) -> Result<MiniWindowState, String> {
    let clamped_opacity = clamp_mini_window_opacity(opacity);
    if enabled {
        state.enter_with_size(|| {
            window
                .inner_size()
                .ok()
                .filter(|size| size.width > 0 && size.height > 0)
                .map(|size| (size.width, size.height))
        });
        if window.is_maximized().unwrap_or(false) {
            let _ = window.unmaximize();
        }
        let _ = window.set_min_size(Some(Size::Logical(LogicalSize::new(320.0, 200.0))));
        let (target_width, target_height) = clamp_mini_window_size(width, height);
        let _ = window.set_size(Size::Logical(LogicalSize::new(
            f64::from(target_width),
            f64::from(target_height),
        )));
        let _ = window.set_always_on_top(always_on_top);
        #[cfg(target_os = "windows")]
        apply_window_opacity(&window, clamped_opacity);
    } else {
        let previous_size = state.exit_and_take_size();
        let _ = window.set_always_on_top(false);
        #[cfg(target_os = "windows")]
        apply_window_opacity(&window, 1.0);
        let _ = window.set_min_size(Some(Size::Logical(LogicalSize::new(900.0, 600.0))));
        if let Some((prev_w, prev_h)) = previous_size {
            let _ = window.set_size(Size::Physical(PhysicalSize::new(prev_w, prev_h)));
        }
    }

    Ok(MiniWindowState {
        enabled,
        always_on_top: enabled && always_on_top,
        opacity: if enabled { clamped_opacity } else { 1.0 },
        supported: true,
    })
}

/// 移动端不支持桌面悬浮小窗，返回安全降级状态。
#[cfg(any(target_os = "android", target_os = "ios"))]
#[tauri::command]
fn set_mini_window_mode(
    enabled: bool,
    always_on_top: bool,
    width: Option<u32>,
    height: Option<u32>,
    opacity: Option<f64>,
) -> Result<MiniWindowState, String> {
    let _ = (enabled, always_on_top, width, height, opacity);
    Ok(MiniWindowState {
        enabled: false,
        always_on_top: false,
        opacity: 1.0,
        supported: false,
    })
}

/// 回复被控端本机接入确认弹窗的授权决定（同意、永久信任或拒绝）。
#[tauri::command]
fn respond_host_consent(
    manager: State<'_, Arc<HostServiceManager>>,
    session_id: String,
    decision: String,
    reason: Option<String>,
) -> Result<bool, String> {
    manager.respond_consent(&session_id, &decision, reason)
}

/// Read Stage 3 capabilities without blocking the IPC runtime on Windows.
#[tauri::command]
async fn probe_stage3_capabilities(
    ffmpeg_path: Option<String>,
) -> Result<Stage3CapabilitiesSnapshot, String> {
    #[cfg(target_os = "windows")]
    {
        tokio::task::spawn_blocking(move || {
            system_bridge::probe_stage3_capabilities_sync(ffmpeg_path)
        })
        .await
        .map_err(|error| format!("Stage 3 probe failed: {error}"))
    }
    #[cfg(not(target_os = "windows"))]
    {
        Ok(system_bridge::probe_stage3_capabilities_sync(ffmpeg_path))
    }
}

/// Manage the Windows service and return its resulting capability snapshot.
#[tauri::command]
async fn manage_windows_service(action: String) -> Result<ServiceActionResult, String> {
    #[cfg(target_os = "windows")]
    {
        tokio::task::spawn_blocking(move || system_bridge::manage_windows_service_sync(&action))
            .await
            .map_err(|error| format!("Windows service task failed: {error}"))
    }
    #[cfg(not(target_os = "windows"))]
    {
        Ok(system_bridge::manage_windows_service_sync(&action))
    }
}

/// 桌面退出请求共享的状态，保证服务只收尾一次。
#[cfg(not(any(target_os = "android", target_os = "ios")))]
#[derive(Default)]
struct DesktopShutdown(AtomicBool);

/// 等待本机被控任务收尾，再请求 Tauri 退出。
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn request_desktop_exit<R: tauri::Runtime>(app: &AppHandle<R>) {
    if app
        .state::<DesktopShutdown>()
        .0
        .swap(true, Ordering::Relaxed)
    {
        return;
    }

    let manager = Arc::clone(app.state::<Arc<HostServiceManager>>().inner());
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        manager.stop(&app).await;
        app.exit(0);
    });
}

/// 从 SCM 运行无界面被控端，将服务停止信号交给共享信令循环。
#[cfg(target_os = "windows")]
pub fn run_embedded_service(config_path: Option<std::path::PathBuf>) -> Result<(), String> {
    use telekin_host::{
        capture::{enable_dpi_awareness, enumerate_monitors},
        encoder::probe_encoder,
        service::{load_windows_service_config, run_windows_service_dispatcher},
        signaling::run_host_agent_with_control,
    };

    let _ = tracing_subscriber::fmt().try_init();
    let (result_tx, result_rx) = std::sync::mpsc::sync_channel(1);
    run_windows_service_dispatcher(move |shutdown| {
        let result = (|| {
            enable_dpi_awareness();
            let config = load_windows_service_config(config_path.as_deref())?;
            let monitors = enumerate_monitors(config.test_pattern);
            let encoder = probe_encoder(&config.ffmpeg_path, config.encoder)?;
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .map_err(|error| format!("创建 Windows 被控服务运行时失败（{error}）"))?;
            runtime.block_on(run_host_agent_with_control(
                config,
                monitors,
                encoder,
                shutdown,
                |_| {},
            ));
            Ok(())
        })();
        let _ = result_tx.send(result);
    })?;
    result_rx
        .recv()
        .map_err(|_| "Windows 服务未返回被控端运行结果".to_string())?
}

/// 初始化日志、平台功能和命令处理器，再运行 Tauri 应用。
/// Windows 在创建主窗口前设置 DPI 感知，使采集和输入坐标使用物理像素。
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = tracing_subscriber::fmt().try_init();
    #[cfg(target_os = "windows")]
    telekin_host::capture::enable_dpi_awareness();

    let builder = tauri::Builder::default().manage(Arc::new(HostServiceManager::new()));

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    let builder = builder
        .manage(DesktopShutdown::default())
        .manage(MiniWindowRestoreState::default())
        .setup(|app| {
            let manager = Arc::clone(app.state::<Arc<HostServiceManager>>().inner());
            tray::setup_tray(app.handle(), manager)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let manager = window.state::<Arc<HostServiceManager>>();
                api.prevent_close();
                if manager.minimize_to_tray() {
                    let _ = window.hide();
                } else {
                    request_desktop_exit(window.app_handle());
                }
            }
        });

    builder
        .invoke_handler(tauri::generate_handler![
            get_runtime_platform,
            probe_local_host_env,
            get_local_host_status,
            start_local_host,
            stop_local_host,
            set_minimize_to_tray,
            set_mini_window_mode,
            respond_host_consent,
            probe_stage3_capabilities,
            manage_windows_service,
        ])
        .run(tauri::generate_context!())
        .expect("无法运行 Telekin 应用");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mini_window_state_matches_frontend_contract() {
        let payload = serde_json::to_value(MiniWindowState {
            enabled: true,
            always_on_top: true,
            opacity: 0.85,
            supported: true,
        })
        .unwrap();
        assert_eq!(payload["enabled"], true);
        assert_eq!(payload["always_on_top"], true);
        assert_eq!(payload["opacity"], 0.85);
        assert_eq!(payload["supported"], true);
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    #[test]
    fn mini_window_clamping_and_restore_state_preserve_original_size() {
        assert_eq!(clamp_mini_window_opacity(None), 1.0);
        assert_eq!(clamp_mini_window_opacity(Some(0.1)), 0.35);
        assert_eq!(clamp_mini_window_opacity(Some(0.75)), 0.75);
        assert_eq!(clamp_mini_window_opacity(Some(1.8)), 1.0);
        assert_eq!(clamp_mini_window_opacity(Some(f64::NAN)), 1.0);
        assert_eq!(clamp_mini_window_opacity(Some(f64::INFINITY)), 1.0);

        assert_eq!(clamp_mini_window_size(None, None), (520, 310));
        assert_eq!(clamp_mini_window_size(Some(100), Some(80)), (320, 200));
        assert_eq!(clamp_mini_window_size(Some(2560), Some(1440)), (1280, 820));

        let restore = MiniWindowRestoreState::default();
        restore.enter_with_size(|| Some((1280, 820)));
        // 再次调整小窗参数时不应覆盖进入前的原始窗口尺寸。
        restore.enter_with_size(|| Some((520, 310)));
        assert_eq!(restore.exit_and_take_size(), Some((1280, 820)));
        assert_eq!(restore.exit_and_take_size(), None);
    }
}
