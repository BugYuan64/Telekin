//! Telekin 的 Tauri 应用入口。负责运行时初始化、IPC 注册和桌面窗口关闭行为。
//! Windows 在同一进程内运行被控服务，移动端通过共享命令读取平台及能力信息。

mod host_service;
mod tray;

use std::sync::Arc;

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
        .setup(|app| {
            let manager = Arc::clone(app.state::<Arc<HostServiceManager>>().inner());
            tray::setup_tray(app.handle(), manager)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let manager = window.state::<Arc<HostServiceManager>>();
                if manager.minimize_to_tray() {
                    api.prevent_close();
                    let _ = window.hide();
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
        ])
        .run(tauri::generate_context!())
        .expect("无法运行 Telekin 应用");
}
