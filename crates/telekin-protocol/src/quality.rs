//! 跨端统一的画质档位与帧率解耦模型（唯一数据源：`quality-presets.json`）。
//!
//! 职责：
//! - 定义 4 档画质（`smooth` / `hd` / `qhd` / `native`），每档仅决定分辨率上限与 @30fps 基准码率；
//! - 定义独立帧率滑块范围（常规 15–60 fps，高级解锁 120 fps）与有效码率自动缩放公式；
//! - 通过单测强制校验 Rust 常量与 `quality-presets.json` 字节级一致，杜绝跨端漂移。

use serde::{Deserialize, Serialize};

/// 仓库内三端（Rust / Web / Android）共享的画质与帧率预设 JSON 原始文本。
pub const QUALITY_PRESETS_JSON: &str = include_str!("../quality-presets.json");

pub const QUALITY_SCHEMA_VERSION: u32 = 2;

pub const QUALITY_FPS_MIN: u32 = 15;
pub const QUALITY_FPS_MAX: u32 = 60;
pub const QUALITY_FPS_STEP: u32 = 15;
pub const QUALITY_HIGH_FPS_MAX: u32 = 120;
pub const QUALITY_PROTOCOL_FPS_MIN: u32 = 5;
pub const QUALITY_PROTOCOL_FPS_MAX: u32 = 120;

pub const QUALITY_BITRATE_MIN_KBPS: u32 = 300;
pub const QUALITY_BITRATE_MAX_KBPS: u32 = 50_000;
pub const QUALITY_BITRATE_ROUND_STEP_KBPS: u32 = 100;
pub const QUALITY_REFERENCE_FPS: f64 = 30.0;
pub const QUALITY_FPS_EXPONENT: f64 = 0.7;
pub const QUALITY_MIN_FACTOR: f64 = 0.6;
pub const QUALITY_MAX_FACTOR: f64 = 2.0;

/// 跨端统一的 4 档视频画质枚举（仅决定分辨率上限、@30fps 基准码率与主机编码质量分级）。
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum QualityTier {
    /// 流畅：720p (1280)，基准码率 2000 kbps @30fps。
    Smooth,
    /// 高清：1080p (1920)，基准码率 4500 kbps @30fps（桌面/移动默认档）。
    #[default]
    Hd,
    /// 超清：2K (2560)，基准码率 9000 kbps @30fps（兼容早期草案别名 `fhd`）。
    #[serde(alias = "fhd")]
    Qhd,
    /// 原画：不主动降采样 (`max_width = 0`，受设备解码上限封顶)，基准码率 16000 kbps @30fps。
    Native,
}

impl QualityTier {
    pub const ALL: [QualityTier; 4] = [
        QualityTier::Smooth,
        QualityTier::Hd,
        QualityTier::Qhd,
        QualityTier::Native,
    ];

    /// 返回稳定协议 ID 字符串（与 `quality-presets.json` 中 `tiers[].id` 一致）。
    pub const fn id(self) -> &'static str {
        match self {
            Self::Smooth => "smooth",
            Self::Hd => "hd",
            Self::Qhd => "qhd",
            Self::Native => "native",
        }
    }

    /// 返回面向用户的中文名称。
    pub const fn label(self) -> &'static str {
        match self {
            Self::Smooth => "流畅",
            Self::Hd => "高清",
            Self::Qhd => "超清",
            Self::Native => "原画",
        }
    }

    /// 返回该画质档位的最大输出宽度（`0` 表示原始分辨率不缩放）。
    pub const fn max_width(self) -> u32 {
        match self {
            Self::Smooth => 1280,
            Self::Hd => 1920,
            Self::Qhd => 2560,
            Self::Native => 0,
        }
    }

    /// 返回该画质档位在 30fps 下的基准目标码率（kbps）。
    pub const fn base_bitrate_kbps(self) -> u32 {
        match self {
            Self::Smooth => 2000,
            Self::Hd => 4500,
            Self::Qhd => 9000,
            Self::Native => 16000,
        }
    }

    /// 从历史或自定义 `max_width` 推断最接近的画质档位（用于旧配置迁移）。
    pub const fn from_max_width(max_width: u32) -> Self {
        if max_width == 0 || max_width > 2560 {
            Self::Native
        } else if max_width <= 1280 {
            Self::Smooth
        } else if max_width <= 1920 {
            Self::Hd
        } else {
            Self::Qhd
        }
    }
}

/// 根据目标帧率计算码率缩放系数：`clamp((fps / 30)^0.7, 0.6, 2.0)`。
pub fn quality_fps_factor(fps: u32) -> f64 {
    let clamped_fps = fps.clamp(QUALITY_PROTOCOL_FPS_MIN, QUALITY_PROTOCOL_FPS_MAX);
    let ratio = (clamped_fps as f64) / QUALITY_REFERENCE_FPS;
    ratio
        .powf(QUALITY_FPS_EXPONENT)
        .clamp(QUALITY_MIN_FACTOR, QUALITY_MAX_FACTOR)
}

/// 计算指定画质档位、帧率与可选手动码率覆盖下的有效目标码率（kbps）。
///
/// - 当 `custom_bitrate_kbps` 为 `Some(v)` 时直接夹取到 `[300, 50000]` 返回，不再随帧率缩放；
/// - 当为 `None`（自动模式）时按 `base_bitrate * factor(fps)` 取整到 `100 kbps` 并夹取到 `[300, 50000]`。
pub fn effective_bitrate_kbps(
    tier: QualityTier,
    fps: u32,
    custom_bitrate_kbps: Option<u32>,
) -> u32 {
    if let Some(custom) = custom_bitrate_kbps {
        return custom.clamp(QUALITY_BITRATE_MIN_KBPS, QUALITY_BITRATE_MAX_KBPS);
    }
    let raw = (tier.base_bitrate_kbps() as f64) * quality_fps_factor(fps);
    let step = QUALITY_BITRATE_ROUND_STEP_KBPS as f64;
    let rounded = ((raw / step).round() * step) as i64;
    rounded.clamp(
        i64::from(QUALITY_BITRATE_MIN_KBPS),
        i64::from(QUALITY_BITRATE_MAX_KBPS),
    ) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Deserialize)]
    struct PresetFile {
        schema_version: u32,
        fps: FpsSpec,
        bitrate: BitrateSpec,
        tiers: Vec<TierSpec>,
        defaults: DefaultsSpec,
    }

    #[derive(Debug, Deserialize)]
    struct FpsSpec {
        min: u32,
        max: u32,
        step: u32,
        high_fps_max: u32,
        protocol_min: u32,
        protocol_max: u32,
    }

    #[derive(Debug, Deserialize)]
    struct BitrateSpec {
        min_kbps: u32,
        max_kbps: u32,
        round_step_kbps: u32,
        reference_fps: f64,
        fps_exponent: f64,
        min_factor: f64,
        max_factor: f64,
    }

    #[derive(Debug, Deserialize)]
    struct TierSpec {
        id: QualityTier,
        label: String,
        max_width: u32,
        base_bitrate_kbps: u32,
    }

    #[derive(Debug, Deserialize)]
    struct DefaultsSpec {
        desktop: DefaultEntry,
        mobile_wifi: DefaultEntry,
        mobile_cellular: DefaultEntry,
        mobile_unknown: DefaultEntry,
    }

    #[derive(Debug, Deserialize)]
    struct DefaultEntry {
        tier: QualityTier,
        fps: u32,
    }

    #[test]
    fn shared_quality_presets_json_matches_rust_constants() {
        let parsed: PresetFile =
            serde_json::from_str(QUALITY_PRESETS_JSON).expect("parse quality-presets.json");
        assert_eq!(parsed.schema_version, QUALITY_SCHEMA_VERSION);
        assert_eq!(parsed.fps.min, QUALITY_FPS_MIN);
        assert_eq!(parsed.fps.max, QUALITY_FPS_MAX);
        assert_eq!(parsed.fps.step, QUALITY_FPS_STEP);
        assert_eq!(parsed.fps.high_fps_max, QUALITY_HIGH_FPS_MAX);
        assert_eq!(parsed.fps.protocol_min, QUALITY_PROTOCOL_FPS_MIN);
        assert_eq!(parsed.fps.protocol_max, QUALITY_PROTOCOL_FPS_MAX);

        assert_eq!(parsed.bitrate.min_kbps, QUALITY_BITRATE_MIN_KBPS);
        assert_eq!(parsed.bitrate.max_kbps, QUALITY_BITRATE_MAX_KBPS);
        assert_eq!(parsed.bitrate.round_step_kbps, QUALITY_BITRATE_ROUND_STEP_KBPS);
        assert!((parsed.bitrate.reference_fps - QUALITY_REFERENCE_FPS).abs() < 1e-9);
        assert!((parsed.bitrate.fps_exponent - QUALITY_FPS_EXPONENT).abs() < 1e-9);
        assert!((parsed.bitrate.min_factor - QUALITY_MIN_FACTOR).abs() < 1e-9);
        assert!((parsed.bitrate.max_factor - QUALITY_MAX_FACTOR).abs() < 1e-9);

        assert_eq!(parsed.tiers.len(), QualityTier::ALL.len());
        for (spec, &tier) in parsed.tiers.iter().zip(QualityTier::ALL.iter()) {
            assert_eq!(spec.id, tier);
            assert_eq!(spec.label, tier.label());
            assert_eq!(spec.max_width, tier.max_width());
            assert_eq!(spec.base_bitrate_kbps, tier.base_bitrate_kbps());
        }

        assert_eq!(parsed.defaults.desktop.tier, QualityTier::Hd);
        assert_eq!(parsed.defaults.desktop.fps, 60);
        assert_eq!(parsed.defaults.mobile_wifi.tier, QualityTier::Hd);
        assert_eq!(parsed.defaults.mobile_wifi.fps, 60);
        assert_eq!(parsed.defaults.mobile_cellular.tier, QualityTier::Hd);
        assert_eq!(parsed.defaults.mobile_cellular.fps, 30);
        assert_eq!(parsed.defaults.mobile_unknown.tier, QualityTier::Hd);
        assert_eq!(parsed.defaults.mobile_unknown.fps, 30);
    }

    #[test]
    fn effective_bitrate_matrix_and_override_bounds() {
        // 4 tiers x {15, 24, 30, 45, 60, 120}
        let cases: &[(QualityTier, u32, u32)] = &[
            (QualityTier::Smooth, 15, 1200),
            (QualityTier::Smooth, 24, 1700),
            (QualityTier::Smooth, 30, 2000),
            (QualityTier::Smooth, 45, 2700),
            (QualityTier::Smooth, 60, 3200),
            (QualityTier::Smooth, 120, 4000),
            (QualityTier::Hd, 15, 2800),
            (QualityTier::Hd, 24, 3800),
            (QualityTier::Hd, 30, 4500),
            (QualityTier::Hd, 45, 6000),
            (QualityTier::Hd, 60, 7300),
            (QualityTier::Hd, 120, 9000),
            (QualityTier::Qhd, 15, 5500),
            (QualityTier::Qhd, 24, 7700),
            (QualityTier::Qhd, 30, 9000),
            (QualityTier::Qhd, 45, 12000),
            (QualityTier::Qhd, 60, 14600),
            (QualityTier::Qhd, 120, 18000),
            (QualityTier::Native, 15, 9800),
            (QualityTier::Native, 24, 13700),
            (QualityTier::Native, 30, 16000),
            (QualityTier::Native, 45, 21300),
            (QualityTier::Native, 60, 26000),
            (QualityTier::Native, 120, 32000),
        ];
        for &(tier, fps, expected) in cases {
            assert_eq!(
                effective_bitrate_kbps(tier, fps, None),
                expected,
                "mismatch for {tier:?}@{fps}fps"
            );
        }

        // Manual override bypasses fps scaling and clamps to protocol bounds.
        assert_eq!(effective_bitrate_kbps(QualityTier::Smooth, 120, Some(6500)), 6500);
        assert_eq!(effective_bitrate_kbps(QualityTier::Native, 15, Some(50)), 300);
        assert_eq!(effective_bitrate_kbps(QualityTier::Native, 120, Some(99_999)), 50_000);
    }

    #[test]
    fn quality_tier_serde_supports_canonical_names_and_legacy_fhd_alias() {
        assert_eq!(serde_json::to_string(&QualityTier::Qhd).unwrap(), "\"qhd\"");
        assert_eq!(
            serde_json::from_str::<QualityTier>("\"fhd\"").unwrap(),
            QualityTier::Qhd
        );
        assert_eq!(
            serde_json::from_str::<QualityTier>("\"native\"").unwrap(),
            QualityTier::Native
        );
    }
}
