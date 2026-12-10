//! Telekin 桌面应用的可执行入口。应用初始化由共享库负责，移动端由 Tauri 直接加载共享库。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

/// 启动 Telekin 原生应用并进入 Tauri 事件循环。
fn main() {
    telekin_app_lib::run();
}
