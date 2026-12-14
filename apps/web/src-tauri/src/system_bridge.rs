//! 向 Tauri 前端提供平台能力和 Windows 服务管理。

use serde::Serialize;

/// Capabilities and current service state exposed to the controller UI.
#[derive(Debug, Clone, Serialize)]
pub struct Stage3CapabilitiesSnapshot {
    pub privilege_level: String,
    pub service_installed: bool,
    pub service_running: bool,
    pub can_send_sas: bool,
    pub service_detail: String,
    pub virtual_display_driver: Option<String>,
    pub virtual_monitor_count: u32,
    pub supported_codecs: Vec<String>,
    pub supports_yuv444: bool,
    pub supports_hdr10: bool,
    pub native_platform: String,
}

/// Outcome of a service action and the capability snapshot after it completed.
#[derive(Debug, Clone, Serialize)]
pub struct ServiceActionResult {
    pub ok: bool,
    pub message: String,
    pub snapshot: Stage3CapabilitiesSnapshot,
}

#[cfg(target_os = "windows")]
mod platform {
    use std::path::{Path, PathBuf};

    use super::{ServiceActionResult, Stage3CapabilitiesSnapshot};
    use telekin_host::{
        display::DisplayTopologyManager,
        gpu_policy::detect_and_evaluate_policy,
        media_transport::probe_codec_capabilities_with_policy,
        service::{
            ServiceStatusSnapshot, install_windows_service_for_exe, query_service_status,
            uninstall_windows_service,
        },
    };
    use telekin_protocol::{PrivilegeLevel, VideoCodec};

    fn snapshot(service: ServiceStatusSnapshot, ffmpeg_path: &str) -> Stage3CapabilitiesSnapshot {
        let display = DisplayTopologyManager::probe_virtual_display();
        let gpu_policy = detect_and_evaluate_policy(None, &[], &[]);
        let codecs = probe_codec_capabilities_with_policy(ffmpeg_path, &gpu_policy);
        Stage3CapabilitiesSnapshot {
            privilege_level: match service.privilege_level {
                PrivilegeLevel::StandardUser => "standard_user",
                PrivilegeLevel::ElevatedAdmin => "elevated_admin",
                PrivilegeLevel::SystemService => "system_service",
            }
            .into(),
            service_installed: service.installed,
            service_running: service.running,
            can_send_sas: service.can_send_sas,
            service_detail: service.detail,
            virtual_display_driver: display.driver_name,
            virtual_monitor_count: display.virtual_monitor_count,
            supported_codecs: codecs
                .supported_codecs
                .into_iter()
                .map(|codec| match codec {
                    VideoCodec::H264 => "h264".into(),
                    VideoCodec::H265 => "h265".into(),
                    VideoCodec::Av1 => "av1".into(),
                })
                .collect(),
            supports_yuv444: codecs.supports_yuv444,
            supports_hdr10: codecs.supports_hdr10,
            native_platform: std::env::consts::OS.into(),
        }
    }

    /// Probe the Windows service, display topology, and FFmpeg capabilities.
    pub fn probe_stage3_capabilities_sync(
        ffmpeg_path: Option<String>,
    ) -> Stage3CapabilitiesSnapshot {
        snapshot(
            query_service_status(),
            ffmpeg_path.as_deref().unwrap_or("ffmpeg"),
        )
    }

    /// 优先选择同目录的独立被控端，缺少文件时使用桌面程序的服务入口。
    fn resolve_service_executable(current_exe: &Path) -> PathBuf {
        let host_exe = current_exe.with_file_name("telekin-host.exe");
        if host_exe.is_file() {
            host_exe
        } else {
            current_exe.to_path_buf()
        }
    }

    /// 执行 SCM 操作，完成后总是刷新能力快照。
    pub fn manage_windows_service_sync(action: &str) -> ServiceActionResult {
        let result = match action {
            "install" => std::env::current_exe()
                .map_err(|error| format!("获取桌面程序路径失败（{error}）"))
                .and_then(|exe| {
                    install_windows_service_for_exe(&resolve_service_executable(&exe), None)
                }),
            "uninstall" => uninstall_windows_service(),
            "status" => Ok("Windows service status queried.".into()),
            _ => Err(
                "Unknown Windows service action. Expected install, uninstall, or status.".into(),
            ),
        };
        let (ok, message) = match result {
            Ok(message) => (true, message),
            Err(message) => (false, message),
        };
        ServiceActionResult {
            ok,
            message,
            snapshot: probe_stage3_capabilities_sync(None),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::{fs, time::SystemTime};

        #[test]
        fn resolves_only_a_sibling_host_file() {
            let timestamp = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap();
            let dir = std::env::temp_dir().join(format!(
                "telekin-service-exe-{}-{}",
                std::process::id(),
                timestamp.as_nanos()
            ));
            fs::create_dir(&dir).unwrap();
            let app = dir.join("telekin-app.exe");
            let host = dir.join("telekin-host.exe");

            let missing_host = resolve_service_executable(&app);
            fs::create_dir(&host).unwrap();
            let directory_host = resolve_service_executable(&app);
            fs::remove_dir(&host).unwrap();
            fs::write(&host, []).unwrap();
            let existing_host = resolve_service_executable(&app);
            fs::remove_file(&host).unwrap();
            fs::remove_dir(&dir).unwrap();

            assert_eq!(missing_host, app);
            assert_eq!(directory_host, app);
            assert_eq!(existing_host, host);
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod platform {
    use super::{ServiceActionResult, Stage3CapabilitiesSnapshot};

    /// Return controller-side defaults without probing any host encoders.
    pub fn probe_stage3_capabilities_sync(
        _ffmpeg_path: Option<String>,
    ) -> Stage3CapabilitiesSnapshot {
        Stage3CapabilitiesSnapshot {
            privilege_level: "standard_user".into(),
            service_installed: false,
            service_running: false,
            can_send_sas: false,
            service_detail: "Windows service management applies only to Windows hosts. Listed codecs are negotiation options. Local codec support was not probed.".into(),
            virtual_display_driver: None,
            virtual_monitor_count: 0,
            supported_codecs: ["h264", "h265", "av1"].map(String::from).to_vec(),
            supports_yuv444: false,
            supports_hdr10: false,
            native_platform: std::env::consts::OS.into(),
        }
    }

    /// Report that Windows service operations are unavailable on this platform.
    pub fn manage_windows_service_sync(action: &str) -> ServiceActionResult {
        let message = match action {
            "install" | "uninstall" | "status" => {
                "Windows service management applies only to Windows hosts."
            }
            _ => {
                "Unknown Windows service action. Expected install, uninstall, or status. Windows service management applies only to Windows hosts."
            }
        };
        ServiceActionResult {
            ok: false,
            message: message.into(),
            snapshot: probe_stage3_capabilities_sync(None),
        }
    }
}

pub use platform::{manage_windows_service_sync, probe_stage3_capabilities_sync};
