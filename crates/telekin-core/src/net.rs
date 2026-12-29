//! 控制端 ICE 候选收集策略。
//!
//! 过滤虚拟网卡/Fake-IP 与不可达地址，并启用 IPv4 + IPv6 UDP 候选；不修改系统代理或路由。

use telekin_protocol::is_usable_ip;
#[cfg(not(target_os = "windows"))]
use telekin_protocol::is_usable_interface;
use webrtc::api::setting_engine::SettingEngine;
use webrtc_ice::network_type::NetworkType;

/// 为控制端 PeerConnection 应用统一的 ICE 候选策略。
pub fn configure_ice_setting_engine(engine: &mut SettingEngine) {
    engine.set_network_types(vec![NetworkType::Udp4, NetworkType::Udp6]);
    engine.set_include_loopback_candidate(false);
    // Windows 上 webrtc-util 返回的接口名为空，不能按名称过滤；产品控制端为 Android，
    // Windows 侧的虚拟网卡 IP 过滤由 telekin-host 的 GetAdaptersAddresses 逻辑负责。
    #[cfg(not(target_os = "windows"))]
    engine.set_interface_filter(Box::new(|name: &str| is_usable_interface(name)));
    engine.set_ip_filter(Box::new(is_usable_ip));
    // 缩短候选进入连通性检查的默认等待：默认 TURN relay 需干等 2000ms、srflx 500ms，
    // 在跨网中继兜底场景会把首连推迟数秒；放宽到 150-200ms 让可用候选立即参与检查。
    engine.set_host_acceptance_min_wait(Some(std::time::Duration::from_millis(0)));
    engine.set_srflx_acceptance_min_wait(Some(std::time::Duration::from_millis(150)));
    engine.set_prflx_acceptance_min_wait(Some(std::time::Duration::from_millis(200)));
    engine.set_relay_acceptance_min_wait(Some(std::time::Duration::from_millis(200)));
}
