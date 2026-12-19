//! Tauri v2 构建脚本：兼容 Windows GNU 非 ASCII 目录下的图标资源编译。
use std::path::PathBuf;

fn main() {
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let windows_gnu = target_os == "windows" && target_env == "gnu";
    if windows_gnu {
        // 桌面端仅需 rlib 链接进主程序；阻止 MinGW 为移动端保留的 cdylib 自动导出全部传递符号。
        println!("cargo:rustc-cdylib-link-arg=-Wl,--exclude-all-symbols");
    }
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let mut attrs = tauri_build::Attributes::new();
    if windows_gnu && !manifest_dir.to_string_lossy().is_ascii() {
        let src_ico = manifest_dir.join("icons").join("icon.ico");
        println!("cargo:rerun-if-changed={}", src_ico.display());
        if let Some(out_dir) = std::env::var_os("OUT_DIR")
            && out_dir.as_encoded_bytes().is_ascii()
        {
            let dst_ico = PathBuf::from(out_dir).join("telekin-icon.ico");
            if std::fs::copy(&src_ico, &dst_ico).is_ok() {
                attrs = attrs.windows_attributes(
                    tauri_build::WindowsAttributes::new().window_icon_path(dst_ico),
                );
            }
        }
    }
    tauri_build::try_build(attrs).expect("无法执行 Tauri 构建脚本");
}
