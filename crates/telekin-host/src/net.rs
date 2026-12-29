//! ICE 候选收集优化：过滤代理/虚拟网卡与不可达地址，并启用 IPv4 + IPv6 UDP 候选。
//!
//! 注意：这里只影响 Telekin 自己的 WebRTC 候选，不会修改系统代理、TUN 配置或路由表。

use std::net::IpAddr;

use telekin_protocol::{is_proxy_or_tunnel_interface, is_usable_interface, is_usable_ip};
use webrtc::api::setting_engine::SettingEngine;
use webrtc_ice::network_type::NetworkType;

/// 为 PeerConnection 应用统一的 ICE 候选策略。
pub fn configure_ice_setting_engine(engine: &mut SettingEngine) {
    engine.set_network_types(vec![NetworkType::Udp4, NetworkType::Udp6]);
    engine.set_include_loopback_candidate(false);
    // webrtc-util 在 Windows 上枚举网卡时不提供接口名（全部为空字符串），
    // 因此 Windows 改用 GetAdaptersAddresses 按网卡名称/描述/类型屏蔽虚拟网卡的 IP；
    // Unix/Android 继续按接口名过滤。
    #[cfg(not(target_os = "windows"))]
    engine.set_interface_filter(Box::new(|name: &str| is_usable_interface(name)));

    #[cfg(target_os = "windows")]
    {
        let blocked = blocked_adapter_ips();
        engine.set_ip_filter(Box::new(move |ip| is_usable_ip(ip) && !blocked.contains(&ip)));
    }
    #[cfg(not(target_os = "windows"))]
    engine.set_ip_filter(Box::new(is_usable_ip));

    // 与 Android 控制端一致缩短 ICE 候选验收等待，避免 relay 候选默认空等 2s。
    engine.set_host_acceptance_min_wait(Some(std::time::Duration::from_millis(0)));
    engine.set_srflx_acceptance_min_wait(Some(std::time::Duration::from_millis(150)));
    engine.set_prflx_acceptance_min_wait(Some(std::time::Duration::from_millis(200)));
    engine.set_relay_acceptance_min_wait(Some(std::time::Duration::from_millis(200)));
}

/// Windows 上按网卡信息找出代理/虚拟/隧道网卡的本地 IP，用于在候选收集时排除。
///
/// webrtc-util 0.10 的 Windows 接口枚举不返回接口名（始终为空），因此这里通过
/// `GetAdaptersAddresses` 读取友好名称、描述、接口类型与单播地址，再屏蔽这些网卡的 IP。
#[cfg(target_os = "windows")]
fn blocked_adapter_ips() -> Vec<IpAddr> {
    use std::net::{Ipv4Addr, Ipv6Addr};
    use std::ptr;

    use windows::Win32::NetworkManagement::IpHelper::{
        GetAdaptersAddresses, IP_ADAPTER_ADDRESSES_LH, GET_ADAPTERS_ADDRESSES_FLAGS,
    };
    use windows::Win32::Networking::WinSock::{SOCKADDR, AF_INET, AF_INET6};

    const ERROR_BUFFER_OVERFLOW: u32 = 111;
    const IF_TYPE_PPP: u32 = 23;
    const IF_TYPE_SOFTWARE_LOOPBACK: u32 = 24;
    const IF_TYPE_TUNNEL: u32 = 131;

    fn read_wide(ptr: windows::core::PWSTR) -> String {
        if ptr.is_null() {
            return String::new();
        }
        unsafe {
            let mut len = 0usize;
            while *ptr.0.add(len) != 0 {
                len += 1;
            }
            String::from_utf16_lossy(std::slice::from_raw_parts(ptr.0, len))
        }
    }

    fn read_ip(sockaddr: *const SOCKADDR) -> Option<IpAddr> {
        if sockaddr.is_null() {
            return None;
        }
        unsafe {
            let raw = sockaddr as *const u8;
            let family = (*sockaddr).sa_family;
            if family == AF_INET {
                let mut bytes = [0u8; 4];
                ptr::copy_nonoverlapping(raw.add(4), bytes.as_mut_ptr(), 4);
                Some(IpAddr::V4(Ipv4Addr::from(bytes)))
            } else if family == AF_INET6 {
                let mut bytes = [0u8; 16];
                ptr::copy_nonoverlapping(raw.add(8), bytes.as_mut_ptr(), 16);
                Some(IpAddr::V6(Ipv6Addr::from(bytes)))
            } else {
                None
            }
        }
    }

    let flags = GET_ADAPTERS_ADDRESSES_FLAGS(0);
    let mut size: u32 = 0;
    let first = unsafe { GetAdaptersAddresses(0, flags, None, None, &mut size) };
    if first != ERROR_BUFFER_OVERFLOW && first != 0 {
        return Vec::new();
    }
    if size == 0 {
        return Vec::new();
    }

    let mut buffer: Vec<u64> = vec![0; (size as usize).div_ceil(8)];
    let ret = unsafe {
        GetAdaptersAddresses(
            0,
            flags,
            None,
            Some(buffer.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH),
            &mut size,
        )
    };
    if ret != 0 {
        return Vec::new();
    }

    struct AdapterEntry {
        ips: Vec<IpAddr>,
        broad_virtual: bool,
        hard_virtual: bool,
    }

    let mut entries = Vec::new();
    let mut current = buffer.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
    unsafe {
        while !current.is_null() {
            let adapter = &*current;
            let friendly = read_wide(adapter.FriendlyName);
            let description = read_wide(adapter.Description);
            let if_type_blocked = matches!(
                adapter.IfType,
                IF_TYPE_PPP | IF_TYPE_SOFTWARE_LOOPBACK | IF_TYPE_TUNNEL
            ) || adapter.TunnelType.0 != 0;
            let hard_virtual = if_type_blocked
                || is_proxy_or_tunnel_interface(&friendly)
                || is_proxy_or_tunnel_interface(&description);
            let broad_virtual = if_type_blocked
                || !is_usable_interface(&friendly)
                || !is_usable_interface(&description);
            let mut ips = Vec::new();
            let mut unicast = adapter.FirstUnicastAddress;
            while !unicast.is_null() {
                if let Some(ip) = read_ip((*unicast).Address.lpSockaddr) {
                    ips.push(ip);
                }
                unicast = (*unicast).Next;
            }
            entries.push(AdapterEntry {
                ips,
                broad_virtual,
                hard_virtual,
            });
            current = adapter.Next;
        }
    }

    // 存在真实物理网卡时过滤所有虚拟/代理网卡；若系统只有虚拟网卡（虚拟机或 CI 运行器），
    // 只过滤代理/TUN/VPN 隧道，避免把唯一的连通网卡误过滤。
    let has_usable_physical = entries
        .iter()
        .any(|entry| !entry.broad_virtual && !entry.ips.is_empty());
    let mut blocked = Vec::new();
    for entry in entries {
        if entry.hard_virtual || (has_usable_physical && entry.broad_virtual) {
            blocked.extend(entry.ips);
        }
    }
    blocked
}

/// 启动时尽力为当前可执行文件添加 Windows Defender 防火墙 UDP 入站允许规则。
///
/// 仅影响 Telekin Host 自身；没有管理员权限时静默失败，不阻塞启动。
/// 其他用户默认会收到 Windows 首次监听询问；此函数用于安装器/管理员启动时自动化放行。
#[cfg(target_os = "windows")]
pub fn ensure_self_firewall_rule() -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};

    const RULE_NAME: &str = "Telekin Host (UDP)";
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let exe = std::env::current_exe()
        .map_err(|err| format!("获取当前程序路径失败: {err}"))?;
    let exe_text = exe.to_string_lossy().into_owned();

    let existing = Command::new("netsh")
        .args([
            "advfirewall",
            "firewall",
            "show",
            "rule",
            &format!("name={RULE_NAME}"),
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status();
    if existing.map(|status| status.success()).unwrap_or(false) {
        return Ok(());
    }

    let output = Command::new("netsh")
        .args([
            "advfirewall",
            "firewall",
            "add",
            "rule",
            &format!("name={RULE_NAME}"),
            "dir=in",
            "action=allow",
            "program=",
            &exe_text,
            "protocol=udp",
            "profile=any",
            "enable=yes",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|err| format!("执行 netsh 失败: {err}"))?;
    if output.success() {
        Ok(())
    } else {
        Err("添加防火墙规则失败（需要管理员权限）".to_string())
    }
}

#[cfg(not(target_os = "windows"))]
pub fn ensure_self_firewall_rule() -> Result<(), String> {
    Ok(())
}
