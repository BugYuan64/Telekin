//! 桌面托盘处理主窗口恢复、被控服务停止和应用退出，并根据状态显示提示。
//! Android 和 iOS 保留空实现供共享代码使用。

use crate::host_service::LocalHostStatusSnapshot;

#[cfg(not(any(target_os = "android", target_os = "ios")))]
use {
    crate::host_service::HostServiceManager,
    std::sync::Arc,
    tauri::{
        Manager,
        menu::{Menu, MenuItem},
        tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    },
};

#[cfg(not(any(target_os = "android", target_os = "ios")))]
const TRAY_ID: &str = "telekin-tray";
#[cfg(not(any(target_os = "android", target_os = "ios")))]
const DEFAULT_TOOLTIP: &str = "Telekin 远程桌面";

/// 创建桌面托盘及菜单，菜单停止和退出操作在异步运行时中等待服务收尾。
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn setup_tray<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    manager: Arc<HostServiceManager>,
) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, "show", "显示 Telekin 主窗口", true, None::<&str>)?;
    let stop_host = MenuItem::with_id(app, "stop_host", "停止本机被控服务", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "完全退出 Telekin", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &stop_host, &quit])?;

    let mut tray = TrayIconBuilder::with_id(TRAY_ID)
        .menu(&menu)
        .tooltip(DEFAULT_TOOLTIP)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, event| match event.id().as_ref() {
            "show" => show_main_window(app),
            "stop_host" | "quit" => {
                let quit = event.id().as_ref() == "quit";
                let app = app.clone();
                let manager = Arc::clone(&manager);
                tauri::async_runtime::spawn(async move {
                    manager.stop(&app).await;
                    if quit {
                        app.exit(0);
                    }
                });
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
        tray = tray.icon(icon);
    }
    tray.build(app)?;
    Ok(())
}

/// 恢复主窗口并将其置于前台。窗口已经关闭时结束操作。
#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn show_main_window<R: tauri::Runtime>(app: &tauri::AppHandle<R>) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// 将被控服务生命周期和当前控制端名称反映到桌面托盘提示。
#[cfg(not(any(target_os = "android", target_os = "ios")))]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub fn update_tray_tooltip<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    snap: &LocalHostStatusSnapshot,
) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        return;
    };
    let tooltip = match snap.lifecycle.as_str() {
        "connecting" => "Telekin · 本机正在连接".to_string(),
        "online" => "Telekin · 本机在线待控".to_string(),
        "controlling" => {
            let client = snap.active_client_name.as_deref().unwrap_or("远程设备");
            format!("Telekin · 正被 {client} 控制")
        }
        "error" => "Telekin · 本机被控服务异常".to_string(),
        _ => DEFAULT_TOOLTIP.to_string(),
    };
    if let Err(error) = tray.set_tooltip(Some(tooltip)) {
        tracing::debug!(%error, "更新 Telekin 托盘提示失败");
    }
}

/// 移动端无系统托盘，保留相同的调用签名。
#[cfg(any(target_os = "android", target_os = "ios"))]
#[allow(dead_code)]
pub fn update_tray_tooltip<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    _snap: &LocalHostStatusSnapshot,
) {
}
