//! Telekin 的 Tauri 应用入口。负责运行时初始化、IPC 注册和桌面窗口关闭行为。
//! Windows 支持进程内被控端和 SCM 服务入口，移动端通过共享命令读取平台及能力信息。

mod host_service;
mod system_bridge;
mod tray;

use std::sync::Arc;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use std::sync::atomic::{AtomicBool, Ordering};

use system_bridge::{ServiceActionResult, Stage3CapabilitiesSnapshot};
use tauri::{AppHandle, State};
#[cfg(not(any(target_os = "android", target_os = "ios")))]
use tauri::{Manager, WindowEvent};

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

/// 更新当前进程内的窗口关闭偏好并返回生效值。
#[tauri::command]
fn set_minimize_to_tray(manager: State<'_, Arc<HostServiceManager>>, enabled: bool) -> bool {
    manager.set_minimize_to_tray(enabled)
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
            probe_stage3_capabilities,
            manage_windows_service,
        ])
        .run(tauri::generate_context!())
        .expect("无法运行 Telekin 应用");
}
