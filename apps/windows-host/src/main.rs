#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    #[cfg(target_os = "windows")]
    if let Some(result) = run_service_command() {
        if let Err(error) = result {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return;
    }
    #[cfg(target_os = "windows")]
    if std::env::args_os().skip(1).next().as_deref()
        == Some(std::ffi::OsStr::new("--service-worker"))
    {
        // 由 Windows 服务在活动用户会话中启动，隐藏主窗口并在托盘/配对提示时显示。
        // SAFETY: 在创建任何线程/Tauri 运行时之前设置进程级环境变量。
        unsafe {
            std::env::set_var("TELEKIN_SERVICE_WORKER", "1");
        }
    }
    telekin_windows_host_lib::run();
}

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
    Some(telekin_windows_host_lib::run_embedded_service(config_path))
}
