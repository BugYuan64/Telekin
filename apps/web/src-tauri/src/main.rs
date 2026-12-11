//! Telekin 桌面应用的可执行入口。应用初始化由共享库负责，移动端由 Tauri 直接加载共享库。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

/// 在 Tauri 初始化前分派 SCM 服务命令，普通启动进入桌面事件循环。
fn main() {
    #[cfg(target_os = "windows")]
    if let Some(result) = run_service_command() {
        if let Err(error) = result {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return;
    }

    telekin_app_lib::run();
}

/// 识别 SCM 注册的命令，保留原生路径参数，参数错误时直接退出服务入口。
#[cfg(target_os = "windows")]
fn run_service_command() -> Option<Result<(), String>> {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref()? != "service" || args.next().as_deref()? != "run" {
        return None;
    }

    let config_path = match (args.next(), args.next(), args.next()) {
        (None, None, None) => None,
        (Some(flag), Some(path), None) if flag == "--config" && !path.is_empty() => {
            Some(path.into())
        }
        _ => return Some(Err("服务启动参数应为 service run [--config <路径>]".into())),
    };
    Some(telekin_app_lib::run_embedded_service(config_path))
}
