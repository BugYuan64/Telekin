//! Tauri v2 构建脚本：校验配置、图标与权限能力清单并生成编译期上下文。
//!
//! 当 Windows GNU 工具链在含非 ASCII 字符的目录中构建时，MinGW `windres` 无法直接读取
//! 非 ASCII 路径下的 `.ico` 图标；此时将图标复制到纯 ASCII 的 `OUT_DIR` 后交由 `tauri-build` 编译资源。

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
        match std::env::var_os("OUT_DIR") {
            Some(out_dir) if out_dir.as_encoded_bytes().is_ascii() => {
                let dst_ico = PathBuf::from(out_dir).join("telekin-icon.ico");
                match std::fs::copy(&src_ico, &dst_ico) {
                    Ok(_) => {
                        attrs = attrs.windows_attributes(
                            tauri_build::WindowsAttributes::new().window_icon_path(dst_ico),
                        );
                    }
                    Err(error) => println!(
                        "cargo:warning=MinGW 无法复制图标 {} 到 {}（{error}）",
                        src_ico.display(),
                        dst_ico.display()
                    ),
                }
            }
            out_dir => println!(
                "cargo:warning=MinGW 图标资源需要纯 ASCII 的 OUT_DIR。请将 CARGO_TARGET_DIR 设置为纯 ASCII 的绝对路径（当前 OUT_DIR={out_dir:?}）"
            ),
        }
    }

    tauri_build::try_build(attrs).expect("无法执行 Tauri 构建脚本");
}
