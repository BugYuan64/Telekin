//! GPU 适配器枚举与按 GPU 型号/驱动下发的编解码黑名单策略模块。
//!
//! 职责：
//! - 在 Windows 上通过 DXGI (`CreateDXGIFactory1` / `EnumAdapters1` / `GetDesc1`) 枚举全部 GPU 适配器，
//!   自动按真实硬件 GPU 优先、高显存优先、虚拟显示与软件渲染垫底排序；
//! - 过滤虚拟显示器驱动（如 GameViewer、Parsec、MuMu、IddCx、Telekin 虚拟屏）与 Microsoft Basic Render Driver，
//!   定位用于硬件编码决策的主 GPU；
//! - 内置覆盖 NVIDIA（Fermi/Kepler/Maxwell/Pascal/Turing/Ampere）、AMD（Pre-Polaris GCN/Polaris/Vega/RDNA1/RDNA2）、
//!   Intel（Legacy/Gen9-Gen12）与软件渲染适配器的编解码黑名单规则；
//! - 支持通过自定义 JSON 策略文件及配置项/CLI 显式追加或覆写禁用列表。

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use telekin_protocol::VideoCodec;
use tracing::{info, warn};

use crate::encoder::ResolvedEncoder;

/// PCI 厂商 ID：NVIDIA。
pub const PCI_VENDOR_NVIDIA: u32 = 0x10DE;
/// PCI 厂商 ID：AMD / ATI。
pub const PCI_VENDOR_AMD: u32 = 0x1002;
/// PCI 厂商 ID：Intel。
pub const PCI_VENDOR_INTEL: u32 = 0x8086;
/// PCI 厂商 ID：Microsoft（WARP / Basic Render Driver）。
pub const PCI_VENDOR_MICROSOFT: u32 = 0x1414;

/// 常见虚拟显示器与软件渲染驱动名称关键字（小写匹配）。
const VIRTUAL_ADAPTER_KEYWORDS: &[&str] = &[
    "basic render",
    "virtual display",
    "gameviewer",
    "mumu",
    "parsec",
    "idd",
    "telekin",
];

/// GPU 厂商分类，由 PCI Vendor ID 映射得到。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum GpuVendor {
    Nvidia,
    Amd,
    Intel,
    Microsoft,
    Other(u32),
}

impl GpuVendor {
    /// 将 PCI Vendor ID 映射为标准化厂商枚举。
    pub fn from_vendor_id(vendor_id: u32) -> Self {
        match vendor_id {
            PCI_VENDOR_NVIDIA => Self::Nvidia,
            PCI_VENDOR_AMD => Self::Amd,
            PCI_VENDOR_INTEL => Self::Intel,
            PCI_VENDOR_MICROSOFT => Self::Microsoft,
            other => Self::Other(other),
        }
    }
}

impl From<u32> for GpuVendor {
    fn from(vendor_id: u32) -> Self {
        Self::from_vendor_id(vendor_id)
    }
}

/// DXGI 枚举得到的单个 GPU 适配器描述。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GpuAdapterInfo {
    pub name: String,
    pub vendor_id: u32,
    pub device_id: u32,
    pub dedicated_vram_mb: u64,
    pub is_software: bool,
}

impl GpuAdapterInfo {
    /// 返回适配器对应的 GPU 厂商分类。
    pub fn vendor(&self) -> GpuVendor {
        GpuVendor::from_vendor_id(self.vendor_id)
    }
}

/// 判断适配器名称是否匹配虚拟显示器或软件渲染驱动特征。
fn is_virtual_display_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    VIRTUAL_ADAPTER_KEYWORDS.iter().any(|kw| lower.contains(kw))
}

/// 判断适配器是否为软件渲染器（DXGI 标志、Microsoft 厂商 ID 或 Basic Render 名称）。
fn is_software_adapter(adapter: &GpuAdapterInfo) -> bool {
    adapter.is_software
        || adapter.vendor_id == PCI_VENDOR_MICROSOFT
        || adapter.name.to_ascii_lowercase().contains("basic render")
}

/// 排序规则：真实硬件 GPU 优先（按专用显存降序），其次非软件虚拟显示适配器，最后软件渲染器。
#[cfg(any(windows, test))]
fn sort_gpu_adapters(adapters: &mut [GpuAdapterInfo]) {
    use std::cmp::Reverse;

    adapters.sort_by_key(|adapter| {
        let tier = if is_software_adapter(adapter) {
            2u8
        } else if is_virtual_display_name(&adapter.name) {
            1u8
        } else {
            0u8
        };
        (tier, Reverse(adapter.dedicated_vram_mb))
    });
}

/// 枚举本机 GPU 适配器列表。
///
/// Windows 上使用 DXGI `CreateDXGIFactory1` -> `EnumAdapters1` -> `GetDesc1`，
/// 并按真实硬件 GPU 优先、显存降序排序；非 Windows 平台返回空列表。
#[cfg(windows)]
pub fn enumerate_gpu_adapters() -> Vec<GpuAdapterInfo> {
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1,
    };

    let mut adapters = Vec::new();
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
            return adapters;
        };
        let mut index = 0u32;
        while let Ok(adapter) = factory.EnumAdapters1(index) {
            index += 1;
            let Ok(desc) = adapter.GetDesc1() else {
                continue;
            };
            let end = desc
                .Description
                .iter()
                .position(|&ch| ch == 0)
                .unwrap_or(desc.Description.len());
            let name = String::from_utf16_lossy(&desc.Description[..end])
                .trim()
                .to_string();
            let is_software = (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0
                || desc.VendorId == PCI_VENDOR_MICROSOFT;
            let dedicated_vram_mb = (desc.DedicatedVideoMemory as u64) / (1024 * 1024);
            adapters.push(GpuAdapterInfo {
                name,
                vendor_id: desc.VendorId,
                device_id: desc.DeviceId,
                dedicated_vram_mb,
                is_software,
            });
        }
    }
    sort_gpu_adapters(&mut adapters);
    adapters
}

/// 非 Windows 平台占位实现，返回空 GPU 列表。
#[cfg(not(windows))]
pub fn enumerate_gpu_adapters() -> Vec<GpuAdapterInfo> {
    Vec::new()
}

/// 从适配器列表中选择用于编码策略判定的主硬件 GPU。
///
/// 当存在真实硬件 GPU 时自动跳过软件渲染器与虚拟显示器驱动（名称包含
/// `"basic render"`、`"virtual display"`、`"gameviewer"`、`"mumu"`、`"parsec"`、`"idd"`、`"telekin"`），
/// 并优先选取专用显存最大的硬件 GPU；若仅有软件渲染器则返回 `None`。
pub fn primary_hardware_gpu(adapters: &[GpuAdapterInfo]) -> Option<&GpuAdapterInfo> {
    fn pick_highest_vram<'a>(candidates: Vec<&'a GpuAdapterInfo>) -> Option<&'a GpuAdapterInfo> {
        candidates.into_iter().reduce(|best, cand| {
            if cand.dedicated_vram_mb > best.dedicated_vram_mb {
                cand
            } else {
                best
            }
        })
    }

    let real_gpus: Vec<&GpuAdapterInfo> = adapters
        .iter()
        .filter(|adapter| {
            !is_software_adapter(adapter) && !is_virtual_display_name(&adapter.name)
        })
        .collect();
    if let Some(best) = pick_highest_vram(real_gpus) {
        return Some(best);
    }

    // 仅存在非软件的虚拟显示适配器且无真实硬件 GPU 时回退到其中显存最大者。
    let non_software: Vec<&GpuAdapterInfo> = adapters
        .iter()
        .filter(|adapter| !is_software_adapter(adapter))
        .collect();
    pick_highest_vram(non_software)
}

/// 单条按 GPU 厂商与型号关键字匹配的编解码黑名单规则。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CodecBlacklistRule {
    pub id: String,
    #[serde(default)]
    pub vendor_id: Option<u32>,
    #[serde(default)]
    pub name_contains_any: Vec<String>,
    #[serde(default)]
    pub disable_codecs: Vec<VideoCodec>,
    #[serde(default)]
    pub disable_hw_encoders: Vec<String>,
    #[serde(default)]
    pub disable_hdr10: bool,
    #[serde(default)]
    pub disable_yuv444: bool,
    #[serde(default)]
    pub reason: String,
}

impl CodecBlacklistRule {
    /// 判断规则是否命中指定 GPU 适配器（`vendor_id` 精确匹配，`name_contains_any` 不区分大小写子串匹配）。
    pub fn matches(&self, adapter: &GpuAdapterInfo) -> bool {
        if let Some(expected_vendor) = self.vendor_id
            && adapter.vendor_id != expected_vendor
        {
            return false;
        }
        if self.name_contains_any.is_empty() {
            return true;
        }
        let lower_name = adapter.name.to_ascii_lowercase();
        self.name_contains_any.iter().any(|pattern| {
            let pat = pattern.trim().to_ascii_lowercase();
            !pat.is_empty() && lower_name.contains(&pat)
        })
    }
}

/// 可选 JSON 自定义编解码策略文件结构。
///
/// `rules` 中与内置规则同名 `id` 的条目将覆写内置规则，新 `id` 则追加评估；
/// 顶层 `disable_codecs` 与 `disable_hw_encoders` 对所有硬件无条件生效。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct CodecPolicyFile {
    #[serde(default)]
    pub rules: Vec<CodecBlacklistRule>,
    #[serde(default)]
    pub disable_codecs: Vec<VideoCodec>,
    #[serde(default)]
    pub disable_hw_encoders: Vec<String>,
}

/// 针对当前宿主机 GPU 与运维覆写项综合求值后的最终编解码策略。
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct EvaluatedCodecPolicy {
    pub primary_gpu: Option<String>,
    pub disabled_codecs: Vec<VideoCodec>,
    pub disabled_hw_encoders: Vec<String>,
    pub disable_hdr10: bool,
    pub disable_yuv444: bool,
    pub notes: Vec<String>,
}

impl EvaluatedCodecPolicy {
    /// 判断指定视频编解码器是否未被黑名单禁用。
    pub fn is_codec_allowed(&self, codec: VideoCodec) -> bool {
        !self.disabled_codecs.contains(&codec)
    }

    /// 判断指定硬件后端族（如 `"nvenc"`、`"amf"`）或具体 FFmpeg 编码器名（如 `"hevc_nvenc"`）是否允许使用。
    pub fn is_hw_encoder_allowed(&self, encoder_key: &str) -> bool {
        let key = normalize_encoder_key(encoder_key);
        if key.is_empty() {
            return true;
        }
        if self.disabled_hw_encoders.iter().any(|item| item == &key) {
            return false;
        }
        if let Some(family) = encoder_backend_family(&key)
            && self.disabled_hw_encoders.iter().any(|item| item == family)
        {
            return false;
        }
        true
    }

    /// 返回被策略禁用的 H.264 硬件编码后端列表（用于 `probe_encoder` 跳过黑名单后端）。
    pub fn disabled_h264_backends(&self) -> Vec<ResolvedEncoder> {
        let mut disabled = Vec::new();
        for backend in [
            ResolvedEncoder::Amf,
            ResolvedEncoder::Nvenc,
            ResolvedEncoder::Qsv,
            ResolvedEncoder::Mf,
        ] {
            if !self.is_hw_encoder_allowed(backend.ffmpeg_name()) {
                disabled.push(backend);
            }
        }
        disabled
    }
}

/// 标准化编码器标识（去除首尾空白并转为小写）。
fn normalize_encoder_key(raw: &str) -> String {
    raw.trim().to_ascii_lowercase()
}

/// 将具体 FFmpeg 硬件编码器名或后端简称映射到所属硬件后端族。
fn encoder_backend_family(normalized_key: &str) -> Option<&'static str> {
    if normalized_key == "amf" || normalized_key.ends_with("_amf") {
        Some("amf")
    } else if normalized_key == "nvenc" || normalized_key.ends_with("_nvenc") {
        Some("nvenc")
    } else if normalized_key == "qsv" || normalized_key.ends_with("_qsv") {
        Some("qsv")
    } else if normalized_key == "mf" || normalized_key.ends_with("_mf") {
        Some("mf")
    } else {
        None
    }
}

fn codec_label(codec: VideoCodec) -> &'static str {
    match codec {
        VideoCodec::H264 => "h264",
        VideoCodec::H265 => "h265",
        VideoCodec::Av1 => "av1",
    }
}

fn push_unique_codec(target: &mut Vec<VideoCodec>, codec: VideoCodec) {
    if !target.contains(&codec) {
        target.push(codec);
    }
}

fn push_unique_string(target: &mut Vec<String>, value: String) {
    if !value.is_empty() && !target.contains(&value) {
        target.push(value);
    }
}

/// 返回内置的 Windows GPU 编解码黑名单规则集。
pub fn builtin_gpu_rules() -> Vec<CodecBlacklistRule> {
    let owned = |items: &[&str]| items.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
    vec![
        // 1. NVIDIA Kepler / Fermi（不含 Maxwell GTX 750）
        CodecBlacklistRule {
            id: "nvidia_fermi_kepler".to_string(),
            vendor_id: Some(PCI_VENDOR_NVIDIA),
            name_contains_any: owned(&[
                "gtx 4",
                "gtx 5",
                "gtx 6",
                "gtx 760",
                "gtx 765",
                "gtx 770",
                "gtx 780",
                "gtx titan black",
                "gtx titan z",
                "gt 6",
                "gt 7",
                "quadro k",
            ]),
            disable_codecs: vec![VideoCodec::H265, VideoCodec::Av1],
            disable_hw_encoders: Vec::new(),
            disable_hdr10: true,
            disable_yuv444: true,
            reason: "NVIDIA Fermi/Kepler 架构不支持硬件 H.265/AV1、HDR10 与 NVENC YUV444"
                .to_string(),
        },
        // 2. NVIDIA Maxwell（GTX 750 / 8xx / 9xx / TITAN X Maxwell / Quadro M 系列）
        CodecBlacklistRule {
            id: "nvidia_maxwell_no_h265".to_string(),
            vendor_id: Some(PCI_VENDOR_NVIDIA),
            name_contains_any: owned(&[
                "gtx 750",
                "gtx 745",
                "gtx 8",
                "gtx 950",
                "gtx 960",
                "gtx 965",
                "gtx 970",
                "gtx 980",
                "gtx 9",
                "gtx titan x",
                "titan x (maxwell)",
                "quadro m",
            ]),
            disable_codecs: vec![VideoCodec::H265, VideoCodec::Av1],
            disable_hw_encoders: Vec::new(),
            disable_hdr10: true,
            disable_yuv444: false,
            reason: "NVIDIA Maxwell 架构（GTX 750/8xx/9xx、Quadro M）硬件 H.265/HDR10 存在兼容性或缺失问题，已禁用 H.265/AV1/HDR10"
                .to_string(),
        },
        // 3. NVIDIA Pascal / Turing / Ampere（仅 Ada RTX 40xx+ 支持 AV1 NVENC）
        CodecBlacklistRule {
            id: "nvidia_pre_ada_no_av1".to_string(),
            vendor_id: Some(PCI_VENDOR_NVIDIA),
            name_contains_any: owned(&[
                "gtx 10",
                "gtx 16",
                "rtx 2060",
                "rtx 2070",
                "rtx 2080",
                "rtx 3050",
                "rtx 3060",
                "rtx 3070",
                "rtx 3080",
                "rtx 3090",
                "titan xp",
                "titan x (pascal)",
                "titan v",
                "titan rtx",
                "quadro p",
                "quadro rtx",
                "quadro t",
                "rtx a",
                "nvidia t400",
                "nvidia t500",
                "nvidia t550",
                "nvidia t600",
                "nvidia t1000",
                "nvidia t1200",
                "nvidia t2000",
            ]),
            disable_codecs: vec![VideoCodec::Av1],
            disable_hw_encoders: Vec::new(),
            disable_hdr10: false,
            disable_yuv444: false,
            reason: "NVIDIA Pascal/Turing/Ampere 架构不支持 AV1 硬件编码（仅 Ada RTX 40xx+ 支持；注：非 Super 版 GTX 1650 使用 Volta NVENC）"
                .to_string(),
        },
        // 4. AMD Pre-Polaris GCN（Radeon HD 7xxx/8xxx、R5/R7/R9 2xx/3xx）
        CodecBlacklistRule {
            id: "amd_pre_polaris_gcn".to_string(),
            vendor_id: Some(PCI_VENDOR_AMD),
            name_contains_any: owned(&[
                "radeon hd 7",
                "radeon hd 8",
                "r5 2",
                "r5 3",
                "r5 m2",
                "r5 m3",
                "r7 2",
                "r7 3",
                "r7 m2",
                "r7 m3",
                "r9 2",
                "r9 3",
                "r9 m2",
                "r9 m3",
                "r9 fury",
                "r9 nano",
            ]),
            disable_codecs: vec![VideoCodec::H265, VideoCodec::Av1],
            disable_hw_encoders: Vec::new(),
            disable_hdr10: true,
            disable_yuv444: false,
            reason: "AMD Pre-Polaris GCN 架构缺少稳定的硬件 H.265/AV1/HDR10 编码能力".to_string(),
        },
        // 5. AMD Polaris / Vega / RDNA1 / RDNA2（RDNA3 RX 7xxx / 780M / 890M 支持 AV1）
        CodecBlacklistRule {
            id: "amd_pre_rdna3_no_av1".to_string(),
            vendor_id: Some(PCI_VENDOR_AMD),
            name_contains_any: owned(&[
                "rx 4",
                "rx 5",
                "rx 6",
                "vega",
                "radeon vii",
                "610m",
                "660m",
                "680m",
                "radeon pro wx",
                "radeon pro w5",
                "radeon pro w6",
            ]),
            disable_codecs: vec![VideoCodec::Av1],
            disable_hw_encoders: Vec::new(),
            disable_hdr10: false,
            disable_yuv444: false,
            reason: "AMD Polaris/Vega/RDNA1/RDNA2 架构不支持 AV1 硬件编码（RDNA3 RX 7xxx/780M/890M 及以上支持）"
                .to_string(),
        },
        // 6. Intel Legacy（HD Graphics 2000–6000、Iris 5100/5200/6100）
        CodecBlacklistRule {
            id: "intel_legacy_no_h265".to_string(),
            vendor_id: Some(PCI_VENDOR_INTEL),
            name_contains_any: owned(&[
                "hd graphics 2",
                "hd graphics 3",
                "hd graphics 4",
                "hd graphics 5000",
                "hd graphics 5300",
                "hd graphics 5500",
                "hd graphics 5600",
                "hd graphics 6000",
                "hd graphics p4",
                "iris graphics 5100",
                "iris pro graphics 5200",
                "iris graphics 6100",
                "iris 5100",
                "iris 5200",
                "iris 6100",
                "iris pro 5200",
                "iris pro 6200",
            ]),
            disable_codecs: vec![VideoCodec::H265, VideoCodec::Av1],
            disable_hw_encoders: Vec::new(),
            disable_hdr10: true,
            disable_yuv444: false,
            reason: "Intel 旧代核显（HD 2000–6000 / Iris 5100–6100）不支持硬件 H.265/AV1 与 HDR10"
                .to_string(),
        },
        // 7. Intel Gen9–Gen12（HD 510–630、UHD 6xx/7xx、Iris Plus/Xe；Intel Arc 支持 AV1）
        CodecBlacklistRule {
            id: "intel_gen9_gen12_no_av1".to_string(),
            vendor_id: Some(PCI_VENDOR_INTEL),
            name_contains_any: owned(&[
                "hd graphics 510",
                "hd graphics 515",
                "hd graphics 520",
                "hd graphics 530",
                "hd graphics 610",
                "hd graphics 615",
                "hd graphics 620",
                "hd graphics 630",
                "hd graphics p530",
                "hd graphics p630",
                "hd 510",
                "hd 515",
                "hd 520",
                "hd 530",
                "hd 610",
                "hd 615",
                "hd 620",
                "hd 630",
                "uhd graphics",
                "uhd 6",
                "uhd 7",
                "iris plus",
                "iris(r) plus",
                "iris xe",
                "iris(r) xe",
            ]),
            disable_codecs: vec![VideoCodec::Av1],
            disable_hw_encoders: Vec::new(),
            disable_hdr10: false,
            disable_yuv444: false,
            reason: "Intel Gen9–Gen12 核显不支持 AV1 硬件编码（Intel Arc 支持 AV1）".to_string(),
        },
        // 8. Microsoft Basic Render / WARP 软件渲染器
        CodecBlacklistRule {
            id: "microsoft_basic_render".to_string(),
            vendor_id: Some(PCI_VENDOR_MICROSOFT),
            name_contains_any: Vec::new(),
            disable_codecs: vec![VideoCodec::H265, VideoCodec::Av1],
            disable_hw_encoders: owned(&["amf", "nvenc", "qsv", "mf"]),
            disable_hdr10: true,
            disable_yuv444: false,
            reason: "Microsoft Basic Render / 软件渲染适配器不支持硬件编解码，已禁用全部硬件编码器与 H.265/AV1/HDR10"
                .to_string(),
        },
    ]
}

/// 根据枚举到的 GPU 列表、可选自定义策略文件以及运维配置覆写项，求值最终编解码策略。
pub fn evaluate_gpu_policy(
    adapters: &[GpuAdapterInfo],
    custom_policy: Option<&CodecPolicyFile>,
    extra_disabled_encoders: &[String],
    extra_disabled_codecs: &[VideoCodec],
) -> EvaluatedCodecPolicy {
    let mut policy = EvaluatedCodecPolicy::default();

    // 存在真实硬件 GPU 时只评估主硬件 GPU，避免 Windows 必带的 Microsoft Basic Render Driver 误伤真实显卡；
    // 仅存在软件/虚拟适配器时回退到首项适配器，确保软件渲染规则生效。
    let target_adapter = primary_hardware_gpu(adapters).or_else(|| adapters.first());
    policy.primary_gpu = target_adapter.map(|adapter| adapter.name.clone());

    let mut rules = builtin_gpu_rules();
    if let Some(custom) = custom_policy {
        for custom_rule in &custom.rules {
            if let Some(existing) = rules.iter_mut().find(|r| r.id == custom_rule.id) {
                *existing = custom_rule.clone();
            } else {
                rules.push(custom_rule.clone());
            }
        }
    }

    if let Some(adapter) = target_adapter {
        for rule in &rules {
            if rule.matches(adapter) {
                for &codec in &rule.disable_codecs {
                    push_unique_codec(&mut policy.disabled_codecs, codec);
                }
                for enc in &rule.disable_hw_encoders {
                    let normalized = normalize_encoder_key(enc);
                    push_unique_string(&mut policy.disabled_hw_encoders, normalized);
                }
                policy.disable_hdr10 |= rule.disable_hdr10;
                policy.disable_yuv444 |= rule.disable_yuv444;
                let note = if rule.reason.trim().is_empty() {
                    rule.id.clone()
                } else {
                    format!("{}: {}", rule.id, rule.reason.trim())
                };
                push_unique_string(&mut policy.notes, note);
            }
        }

        // 兜底保护：若唯一适配器被 DXGI 标为软件渲染且厂商 ID 非 0x1414，同样禁用全部硬件编码器。
        if adapter.is_software && adapter.vendor_id != PCI_VENDOR_MICROSOFT {
            for codec in [VideoCodec::H265, VideoCodec::Av1] {
                push_unique_codec(&mut policy.disabled_codecs, codec);
            }
            for enc in ["amf", "nvenc", "qsv", "mf"] {
                push_unique_string(&mut policy.disabled_hw_encoders, enc.to_string());
            }
            policy.disable_hdr10 = true;
            push_unique_string(
                &mut policy.notes,
                "software_adapter: 仅检测到软件渲染适配器，已禁用硬件编码器与 H.265/AV1/HDR10"
                    .to_string(),
            );
        }

        // NVIDIA GTX 1650（非 Super）采用 Volta NVENC，补充明确诊断说明。
        if adapter.vendor_id == PCI_VENDOR_NVIDIA {
            let lower = adapter.name.to_ascii_lowercase();
            if lower.contains("gtx 1650") && !lower.contains("super") {
                push_unique_string(
                    &mut policy.notes,
                    "nvidia_gtx1650_volta_nvenc: GTX 1650 (非 Super) 采用 Volta NVENC，不含 Turing B 帧/HEVC 增强特性"
                        .to_string(),
                );
            }
        }
    }

    if let Some(custom) = custom_policy {
        for &codec in &custom.disable_codecs {
            push_unique_codec(&mut policy.disabled_codecs, codec);
            push_unique_string(
                &mut policy.notes,
                format!("custom_policy: 策略文件禁用编码 {}", codec_label(codec)),
            );
        }
        for enc in &custom.disable_hw_encoders {
            let normalized = normalize_encoder_key(enc);
            if !normalized.is_empty() {
                push_unique_string(&mut policy.disabled_hw_encoders, normalized.clone());
                push_unique_string(
                    &mut policy.notes,
                    format!("custom_policy: 策略文件禁用编码器 {normalized}"),
                );
            }
        }
    }

    for &codec in extra_disabled_codecs {
        push_unique_codec(&mut policy.disabled_codecs, codec);
        push_unique_string(
            &mut policy.notes,
            format!("config_override: 配置禁用编码 {}", codec_label(codec)),
        );
    }

    for enc in extra_disabled_encoders {
        let normalized = normalize_encoder_key(enc);
        if !normalized.is_empty() {
            push_unique_string(&mut policy.disabled_hw_encoders, normalized.clone());
            push_unique_string(
                &mut policy.notes,
                format!("config_override: 配置禁用编码器 {normalized}"),
            );
        }
    }

    policy
}

/// 从 JSON 文件读取自定义 GPU 编解码黑名单策略。
pub fn load_codec_policy_file(path: &Path) -> Result<CodecPolicyFile, String> {
    let raw = fs::read_to_string(path)
        .map_err(|err| format!("读取 GPU 编解码策略文件 {} 失败: {err}", path.display()))?;
    serde_json::from_str::<CodecPolicyFile>(&raw)
        .map_err(|err| format!("解析 GPU 编解码策略文件 {} 失败: {err}", path.display()))
}

/// 枚举当前主机 GPU、加载可选自定义策略文件并综合求值编解码黑名单策略。
pub fn detect_and_evaluate_policy(
    policy_path: Option<&Path>,
    extra_disabled_encoders: &[String],
    extra_disabled_codecs: &[VideoCodec],
) -> EvaluatedCodecPolicy {
    let mut policy_load_error = None;
    let custom_policy = policy_path.and_then(|path| match load_codec_policy_file(path) {
        Ok(file) => Some(file),
        Err(err) => {
            warn!(
                path = %path.display(),
                error = %err,
                "加载自定义 GPU 编解码策略文件失败，继续使用内置策略"
            );
            policy_load_error = Some(err);
            None
        }
    });

    let adapters = enumerate_gpu_adapters();
    let mut evaluated = evaluate_gpu_policy(
        &adapters,
        custom_policy.as_ref(),
        extra_disabled_encoders,
        extra_disabled_codecs,
    );
    if let Some(err) = policy_load_error {
        push_unique_string(&mut evaluated.notes, format!("policy_file_error: {err}"));
    }

    info!(
        primary_gpu = ?evaluated.primary_gpu,
        adapter_count = adapters.len(),
        disabled_codecs = ?evaluated.disabled_codecs,
        disabled_hw_encoders = ?evaluated.disabled_hw_encoders,
        disable_hdr10 = evaluated.disable_hdr10,
        disable_yuv444 = evaluated.disable_yuv444,
        "GPU 编解码策略评估完成"
    );
    evaluated
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adapter(
        name: &str,
        vendor_id: u32,
        device_id: u32,
        vram_mb: u64,
        is_software: bool,
    ) -> GpuAdapterInfo {
        GpuAdapterInfo {
            name: name.to_string(),
            vendor_id,
            device_id,
            dedicated_vram_mb: vram_mb,
            is_software,
        }
    }

    fn basic_render() -> GpuAdapterInfo {
        adapter(
            "Microsoft Basic Render Driver",
            PCI_VENDOR_MICROSOFT,
            0x008C,
            0,
            true,
        )
    }

    #[test]
    fn maps_pci_vendor_ids() {
        assert_eq!(GpuVendor::from_vendor_id(0x10DE), GpuVendor::Nvidia);
        assert_eq!(GpuVendor::from_vendor_id(0x1002), GpuVendor::Amd);
        assert_eq!(GpuVendor::from_vendor_id(0x8086), GpuVendor::Intel);
        assert_eq!(GpuVendor::from_vendor_id(0x1414), GpuVendor::Microsoft);
        assert_eq!(GpuVendor::from_vendor_id(0x1234), GpuVendor::Other(0x1234));
        assert_eq!(basic_render().vendor(), GpuVendor::Microsoft);
    }

    #[test]
    fn nvidia_maxwell_gtx970_and_quadro_m4000_block_h265_av1_hdr10() {
        for gpu_name in ["NVIDIA GeForce GTX 970", "NVIDIA Quadro M4000"] {
            let adapters = vec![
                adapter(gpu_name, PCI_VENDOR_NVIDIA, 0x13C2, 4096, false),
                basic_render(),
            ];
            let policy = evaluate_gpu_policy(&adapters, None, &[], &[]);
            assert_eq!(policy.primary_gpu.as_deref(), Some(gpu_name));
            assert!(policy.is_codec_allowed(VideoCodec::H264));
            assert!(!policy.is_codec_allowed(VideoCodec::H265));
            assert!(!policy.is_codec_allowed(VideoCodec::Av1));
            assert!(policy.disable_hdr10);
            assert!(!policy.disable_yuv444);
            assert!(policy.is_hw_encoder_allowed("nvenc"));
            assert!(policy.disabled_h264_backends().is_empty());
            assert!(
                policy
                    .notes
                    .iter()
                    .any(|n| n.starts_with("nvidia_maxwell_no_h265:")),
                "expected Maxwell rule note for {gpu_name}, got {:?}",
                policy.notes
            );
        }
    }

    #[test]
    fn nvidia_kepler_blocks_yuv444_while_gtx750_uses_maxwell_rule() {
        let kepler = vec![adapter(
            "NVIDIA GeForce GTX 770",
            PCI_VENDOR_NVIDIA,
            0x1184,
            2048,
            false,
        )];
        let kepler_policy = evaluate_gpu_policy(&kepler, None, &[], &[]);
        assert!(!kepler_policy.is_codec_allowed(VideoCodec::H265));
        assert!(!kepler_policy.is_codec_allowed(VideoCodec::Av1));
        assert!(kepler_policy.disable_hdr10);
        assert!(kepler_policy.disable_yuv444);

        let gtx750 = vec![adapter(
            "NVIDIA GeForce GTX 750 Ti",
            PCI_VENDOR_NVIDIA,
            0x1380,
            2048,
            false,
        )];
        let gtx750_policy = evaluate_gpu_policy(&gtx750, None, &[], &[]);
        assert!(!gtx750_policy.is_codec_allowed(VideoCodec::H265));
        assert!(!gtx750_policy.is_codec_allowed(VideoCodec::Av1));
        assert!(gtx750_policy.disable_hdr10);
        assert!(!gtx750_policy.disable_yuv444);
    }

    #[test]
    fn nvidia_rtx4090_allows_all_codecs_and_features() {
        let adapters = vec![
            adapter(
                "NVIDIA GeForce RTX 4090",
                PCI_VENDOR_NVIDIA,
                0x2684,
                24576,
                false,
            ),
            basic_render(),
        ];
        let policy = evaluate_gpu_policy(&adapters, None, &[], &[]);
        assert_eq!(
            policy.primary_gpu.as_deref(),
            Some("NVIDIA GeForce RTX 4090")
        );
        assert!(policy.is_codec_allowed(VideoCodec::H264));
        assert!(policy.is_codec_allowed(VideoCodec::H265));
        assert!(policy.is_codec_allowed(VideoCodec::Av1));
        assert!(!policy.disable_hdr10);
        assert!(!policy.disable_yuv444);
        assert!(policy.disabled_hw_encoders.is_empty());
        assert!(policy.notes.is_empty());
    }

    #[test]
    fn nvidia_gtx1650_non_super_adds_volta_nvenc_note_and_blocks_av1() {
        let non_super = vec![adapter(
            "NVIDIA GeForce GTX 1650",
            PCI_VENDOR_NVIDIA,
            0x1F82,
            4096,
            false,
        )];
        let p1 = evaluate_gpu_policy(&non_super, None, &[], &[]);
        assert!(p1.is_codec_allowed(VideoCodec::H264));
        assert!(p1.is_codec_allowed(VideoCodec::H265));
        assert!(!p1.is_codec_allowed(VideoCodec::Av1));
        assert!(
            p1.notes
                .iter()
                .any(|n| n.starts_with("nvidia_gtx1650_volta_nvenc:"))
        );

        let super_card = vec![adapter(
            "NVIDIA GeForce GTX 1650 SUPER",
            PCI_VENDOR_NVIDIA,
            0x2187,
            4096,
            false,
        )];
        let p2 = evaluate_gpu_policy(&super_card, None, &[], &[]);
        assert!(!p2.is_codec_allowed(VideoCodec::Av1));
        assert!(
            !p2.notes
                .iter()
                .any(|n| n.starts_with("nvidia_gtx1650_volta_nvenc:"))
        );
    }

    #[test]
    fn amd_radeon_780m_allows_h264_h265_and_av1() {
        let adapters = vec![
            adapter(
                "AMD Radeon(TM) 780M Graphics",
                PCI_VENDOR_AMD,
                0x15BF,
                512,
                false,
            ),
            basic_render(),
        ];
        let policy = evaluate_gpu_policy(&adapters, None, &[], &[]);
        assert_eq!(
            policy.primary_gpu.as_deref(),
            Some("AMD Radeon(TM) 780M Graphics")
        );
        assert!(policy.is_codec_allowed(VideoCodec::H264));
        assert!(policy.is_codec_allowed(VideoCodec::H265));
        assert!(policy.is_codec_allowed(VideoCodec::Av1));
        assert!(!policy.disable_hdr10);
        assert!(!policy.disable_yuv444);
        assert!(policy.disabled_hw_encoders.is_empty());
    }

    #[test]
    fn amd_rx580_blocks_av1_and_allows_h264_h265() {
        let adapters = vec![
            adapter("Radeon RX 580 Series", PCI_VENDOR_AMD, 0x67DF, 8192, false),
            basic_render(),
        ];
        let policy = evaluate_gpu_policy(&adapters, None, &[], &[]);
        assert!(policy.is_codec_allowed(VideoCodec::H264));
        assert!(policy.is_codec_allowed(VideoCodec::H265));
        assert!(!policy.is_codec_allowed(VideoCodec::Av1));
        assert!(!policy.disable_hdr10);
        assert!(policy.is_hw_encoder_allowed("h264_amf"));
    }

    #[test]
    fn amd_pre_polaris_gcn_blocks_h265_av1_hdr10() {
        let adapters = vec![adapter(
            "AMD Radeon R9 290X",
            PCI_VENDOR_AMD,
            0x67B0,
            4096,
            false,
        )];
        let policy = evaluate_gpu_policy(&adapters, None, &[], &[]);
        assert!(policy.is_codec_allowed(VideoCodec::H264));
        assert!(!policy.is_codec_allowed(VideoCodec::H265));
        assert!(!policy.is_codec_allowed(VideoCodec::Av1));
        assert!(policy.disable_hdr10);
    }

    #[test]
    fn intel_uhd630_blocks_av1_and_intel_arc_allows_av1() {
        let uhd630 = vec![
            adapter(
                "Intel(R) UHD Graphics 630",
                PCI_VENDOR_INTEL,
                0x3E92,
                128,
                false,
            ),
            basic_render(),
        ];
        let policy = evaluate_gpu_policy(&uhd630, None, &[], &[]);
        assert!(policy.is_codec_allowed(VideoCodec::H264));
        assert!(policy.is_codec_allowed(VideoCodec::H265));
        assert!(!policy.is_codec_allowed(VideoCodec::Av1));
        assert!(!policy.disable_hdr10);

        let arc = vec![adapter(
            "Intel(R) Arc(TM) A770 Graphics",
            PCI_VENDOR_INTEL,
            0x56A0,
            16384,
            false,
        )];
        let arc_policy = evaluate_gpu_policy(&arc, None, &[], &[]);
        assert!(arc_policy.is_codec_allowed(VideoCodec::H264));
        assert!(arc_policy.is_codec_allowed(VideoCodec::H265));
        assert!(arc_policy.is_codec_allowed(VideoCodec::Av1));

        let legacy = vec![adapter(
            "Intel(R) HD Graphics 4600",
            PCI_VENDOR_INTEL,
            0x0412,
            128,
            false,
        )];
        let legacy_policy = evaluate_gpu_policy(&legacy, None, &[], &[]);
        assert!(legacy_policy.is_codec_allowed(VideoCodec::H264));
        assert!(!legacy_policy.is_codec_allowed(VideoCodec::H265));
        assert!(!legacy_policy.is_codec_allowed(VideoCodec::Av1));
        assert!(legacy_policy.disable_hdr10);

        let iris_xe = vec![adapter(
            "Intel(R) Iris(R) Xe Graphics",
            PCI_VENDOR_INTEL,
            0x9A49,
            128,
            false,
        )];
        let iris_xe_policy = evaluate_gpu_policy(&iris_xe, None, &[], &[]);
        assert!(iris_xe_policy.is_codec_allowed(VideoCodec::H265));
        assert!(!iris_xe_policy.is_codec_allowed(VideoCodec::Av1));
    }

    #[test]
    fn microsoft_basic_render_only_blocks_all_hw_encoders() {
        let adapters = vec![basic_render()];
        assert!(primary_hardware_gpu(&adapters).is_none());

        let policy = evaluate_gpu_policy(&adapters, None, &[], &[]);
        assert_eq!(
            policy.primary_gpu.as_deref(),
            Some("Microsoft Basic Render Driver")
        );
        assert!(policy.is_codec_allowed(VideoCodec::H264));
        assert!(!policy.is_codec_allowed(VideoCodec::H265));
        assert!(!policy.is_codec_allowed(VideoCodec::Av1));
        assert!(policy.disable_hdr10);
        assert!(!policy.is_hw_encoder_allowed("amf"));
        assert!(!policy.is_hw_encoder_allowed("h264_nvenc"));
        assert!(!policy.is_hw_encoder_allowed("hevc_qsv"));
        assert!(!policy.is_hw_encoder_allowed("h264_mf"));
        assert!(policy.is_hw_encoder_allowed("libx264"));
        assert_eq!(
            policy.disabled_h264_backends(),
            vec![
                ResolvedEncoder::Amf,
                ResolvedEncoder::Nvenc,
                ResolvedEncoder::Qsv,
                ResolvedEncoder::Mf,
            ]
        );
    }

    #[test]
    fn primary_hardware_gpu_skips_virtual_displays_and_prefers_real_gpu() {
        let mut adapters = vec![
            adapter(
                "GameViewer Virtual Display Adapter",
                0x1AB2,
                0x0001,
                2048,
                false,
            ),
            adapter(
                "Parsec Virtual Display Adapter",
                0x1AB2,
                0x0002,
                1024,
                false,
            ),
            basic_render(),
            adapter(
                "AMD Radeon(TM) 780M Graphics",
                PCI_VENDOR_AMD,
                0x15BF,
                512,
                false,
            ),
        ];
        let primary = primary_hardware_gpu(&adapters).expect("should select real AMD GPU");
        assert_eq!(primary.name, "AMD Radeon(TM) 780M Graphics");

        sort_gpu_adapters(&mut adapters);
        assert_eq!(adapters[0].name, "AMD Radeon(TM) 780M Graphics");
        assert_eq!(
            adapters.last().map(|a| a.name.as_str()),
            Some("Microsoft Basic Render Driver")
        );
    }

    #[test]
    fn custom_json_policy_file_and_extra_overrides_work() {
        let json = r#"{
            "rules": [
                {
                    "id": "custom_rtx4090_no_hevc_nvenc",
                    "vendor_id": 4318,
                    "name_contains_any": ["rtx 4090"],
                    "disable_codecs": ["av1"],
                    "disable_hw_encoders": ["HEVC_NVENC"],
                    "disable_hdr10": false,
                    "disable_yuv444": true,
                    "reason": "运维灰度禁用 RTX 4090 的 AV1、YUV444 与 hevc_nvenc"
                }
            ],
            "disable_codecs": ["h265"],
            "disable_hw_encoders": ["amf"]
        }"#;

        let temp_path = std::env::temp_dir().join(format!(
            "telekin-gpu-policy-test-{}.json",
            std::process::id()
        ));
        fs::write(&temp_path, json).expect("write temp policy file");
        let loaded = load_codec_policy_file(&temp_path).expect("parse custom policy JSON");
        let _ = fs::remove_file(&temp_path);

        let adapters = vec![adapter(
            "NVIDIA GeForce RTX 4090",
            PCI_VENDOR_NVIDIA,
            0x2684,
            24576,
            false,
        )];
        let policy = evaluate_gpu_policy(
            &adapters,
            Some(&loaded),
            &["H264_QSV".to_string()],
            &[],
        );

        assert!(policy.is_codec_allowed(VideoCodec::H264));
        assert!(!policy.is_codec_allowed(VideoCodec::H265));
        assert!(!policy.is_codec_allowed(VideoCodec::Av1));
        assert!(policy.disable_yuv444);
        assert!(!policy.is_hw_encoder_allowed("hevc_nvenc"));
        assert!(policy.is_hw_encoder_allowed("h264_nvenc"));
        assert!(!policy.is_hw_encoder_allowed("h264_amf"));
        assert!(!policy.is_hw_encoder_allowed("h264_qsv"));
        assert!(policy.is_hw_encoder_allowed("hevc_qsv"));
        assert_eq!(
            policy.disabled_h264_backends(),
            vec![ResolvedEncoder::Amf, ResolvedEncoder::Qsv]
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_dxgi_gpu_enumeration_and_policy_evaluation_succeed() {
        let adapters = enumerate_gpu_adapters();
        let policy = evaluate_gpu_policy(&adapters, None, &[], &[]);
        println!(
            "DXGI adapters ({}): {:?} -> primary_gpu={:?}, disabled_codecs={:?}, notes={:?}",
            adapters.len(),
            adapters,
            policy.primary_gpu,
            policy.disabled_codecs,
            policy.notes
        );
        // Every Windows machine has at least one DXGI adapter (hardware GPU or Basic Render).
        assert!(!adapters.is_empty());
        assert!(policy.primary_gpu.is_some());
        assert!(policy.is_codec_allowed(VideoCodec::H264));
    }
}
