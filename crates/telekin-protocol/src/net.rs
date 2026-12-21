//! ICE 候选收集的通用地址/网卡过滤纯函数（被被控端与控制端共享）。
//!
//! 这里只做只读判断，不修改系统代理、TUN 配置或路由表。

use std::net::IpAddr;

/// 过滤虚拟网卡/隧道/代理 TUN 接口，避免发布 Fake-IP 或不可达候选；保留真实 Wi-Fi/有线/移动数据网卡。
///
/// 例：Windows 的 `WLAN`、`以太网` 保留；`Meta`、`Meta Tunnel`、`vEthernet (...)`、
/// `VMware Network Adapter`、`Wintun` 过滤。Android 的 `wlan0`、`rmnet_data0`、`ccmni0` 保留，
/// `tun0`、`ppp0`、`wg0` 过滤。
pub fn is_usable_interface(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    // 精确/前缀匹配（避免误伤 "Local Area Connection" 之类的真实网卡名）
    const BLOCKED_PREFIXES: &[&str] = &[
        "loopback",
        "tun",
        "tap",
        "utun",
        "ppp",
        "wg",
        "zt",
        "docker",
        "br-",
        "veth",
        "virbr",
        "tailscale",
        "zerotier",
        "awdl",
        "llw",
        "dummy",
        "npcap",
        "clash",
        "mihomo",
        "wintun",
        "vethernet",
        "vmnet",
        "vmware",
        "vbox",
        "virtualbox",
        "hyper-v",
        "wireguard",
        "vpn",
        "sing-box",
        "singbox",
        "gameviewer",
        "meta tunnel",
        "meta-tun",
    ];
    if BLOCKED_PREFIXES
        .iter()
        .any(|prefix| lower == *prefix || lower.starts_with(prefix))
    {
        return false;
    }
    if lower == "meta" || lower.starts_with("meta ") {
        return false;
    }
    // 常见的虚拟网卡描述片段
    const BLOCKED_FRAGMENTS: &[&str] = &[
        "hyper-v",
        "virtual ethernet",
        "virtual adapter",
        "vmware",
        "virtualbox",
        "tailscale",
        "zerotier",
        "wintun",
        "clash",
        "mihomo",
        "wireguard",
        "loopback",
        "virtual",
    ];
    !BLOCKED_FRAGMENTS
        .iter()
        .any(|fragment| lower.contains(fragment))
}

/// 仅匹配代理 TUN / VPN / 隧道类网卡（不含 Hyper-V/VMware 等普通虚拟机虚拟网卡）。
///
/// 当系统存在真实物理网卡时，这些代理网卡的候选应被过滤；当系统只有唯一一块
/// 虚拟机网卡（例如 CI 运行器或虚拟机）时，仍允许其作为连通路径。
pub fn is_proxy_or_tunnel_interface(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    const BLOCKED_PREFIXES: &[&str] = &[
        "meta tunnel",
        "meta-tun",
        "tun",
        "tap",
        "utun",
        "ppp",
        "wg",
        "wintun",
        "clash",
        "mihomo",
        "tailscale",
        "zerotier",
        "wireguard",
        "sing-box",
        "singbox",
        "openvpn",
        "anyconnect",
        "npcap",
        "loopback",
        "vpn",
    ];
    if BLOCKED_PREFIXES
        .iter()
        .any(|prefix| lower == *prefix || lower.starts_with(prefix))
    {
        return true;
    }
    if lower == "meta" || lower.starts_with("meta ") {
        return true;
    }
    const BLOCKED_FRAGMENTS: &[&str] = &[
        "wintun",
        "wireguard",
        "tailscale",
        "zerotier",
        "clash",
        "mihomo",
        "sing-box",
        "singbox",
        "openvpn",
        "anyconnect",
        "vpn",
        "proxy",
        "tunnel",
        "tap-windows",
    ];
    BLOCKED_FRAGMENTS
        .iter()
        .any(|fragment| lower.contains(fragment))
}

/// 过滤 Fake-IP / 链路本地 / 回环 / 组播 / 非全局 IPv6 地址。
pub fn is_usable_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            !(o[0] == 0
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_multicast()
                || v4.is_unspecified()
                || matches!(o, [198, 18 | 19, ..]))
        }
        IpAddr::V6(v6) => {
            if v6.is_loopback() || v6.is_unspecified() || v6.is_multicast() {
                return false;
            }
            let first = v6.segments()[0];
            let is_link_local = (first & 0xffc0) == 0xfe80;
            let is_unique_local = (first & 0xfe00) == 0xfc00;
            let is_global_unicast = (first & 0xe000) == 0x2000;
            !is_link_local && !is_unique_local && is_global_unicast
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};

    #[test]
    fn keeps_physical_interfaces_and_blocks_proxy_virtual_adapters() {
        for name in ["WLAN", "以太网", "Ethernet", "wlan0", "rmnet_data0", "eth0", "en0"] {
            assert!(is_usable_interface(name), "expected usable: {name}");
        }
        for name in [
            "Meta",
            "Meta Tunnel",
            "vEthernet (FSE HostVnic)",
            "VMware Network Adapter VMnet8",
            "Wintun",
            "tun0",
            "Clash",
            "Tailscale",
            "ZeroTier One",
            "docker0",
            "br-1234",
            "Loopback Pseudo-Interface 1",
            "Cisco AnyConnect Virtual Miniport Adapter",
        ] {
            assert!(!is_usable_interface(name), "expected filtered: {name}");
        }
    }

    #[test]
    fn distinguishes_proxy_tunnels_from_generic_vm_adapters() {
        for name in [
            "Meta",
            "Meta Tunnel",
            "Wintun",
            "tun0",
            "Clash",
            "Tailscale",
            "ZeroTier One",
            "TAP-Windows Adapter V9",
            "Cisco AnyConnect Virtual Miniport Adapter",
        ] {
            assert!(is_proxy_or_tunnel_interface(name), "expected proxy/tunnel: {name}");
        }
        for name in [
            "WLAN",
            "Ethernet",
            "vEthernet (FSE HostVnic)",
            "Hyper-V Virtual Ethernet Adapter",
            "VMware Virtual Ethernet Adapter for VMnet8",
            "VirtualBox Host-Only Ethernet Adapter",
        ] {
            assert!(!is_proxy_or_tunnel_interface(name), "expected non-tunnel: {name}");
        }
    }

    #[test]
    fn filters_fake_ip_and_non_global_ipv6() {
        assert!(is_usable_ip(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 20))));
        assert!(is_usable_ip(IpAddr::V4(Ipv4Addr::new(203, 0, 113, 9))));
        assert!(!is_usable_ip(IpAddr::V4(Ipv4Addr::new(198, 18, 0, 1))));
        assert!(!is_usable_ip(IpAddr::V4(Ipv4Addr::new(198, 19, 5, 6))));
        assert!(!is_usable_ip(IpAddr::V4(Ipv4Addr::new(169, 254, 1, 1))));
        assert!(!is_usable_ip(IpAddr::V4(Ipv4Addr::LOCALHOST)));

        let global_v6: Ipv6Addr = "2408:8207:1234::1".parse().unwrap();
        let link_local_v6: Ipv6Addr = "fe80::1".parse().unwrap();
        let ula_v6: Ipv6Addr = "fd00::1".parse().unwrap();
        assert!(is_usable_ip(IpAddr::V6(global_v6)));
        assert!(!is_usable_ip(IpAddr::V6(link_local_v6)));
        assert!(!is_usable_ip(IpAddr::V6(ula_v6)));
    }
}
