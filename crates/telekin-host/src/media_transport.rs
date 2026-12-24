//! 探测 FFmpeg 编码器清单，并经 `media_raw` 发送协议定义的二进制帧分片。

use std::collections::HashSet;

use bytes::Bytes;
use serde::Serialize;
use telekin_protocol::{
    ChromaSubsampling, ColorDepth, DEFAULT_MEDIA_CHUNK_PAYLOAD, VideoCodec,
    encode_media_frame_chunks,
};
use webrtc::data_channel::RTCDataChannel;
use webrtc::data_channel::data_channel_state::RTCDataChannelState;

use crate::config::{new_hidden_command, resolve_ffmpeg_binary};
use crate::gpu_policy::EvaluatedCodecPolicy;

pub const MEDIA_DC_MAX_BUFFERED_BYTES: usize = 64 * 1024;
pub const MAX_DELTA_FRAME_AGE: std::time::Duration = std::time::Duration::from_millis(100);

#[derive(Debug, Clone)]
pub struct EncodedVideoFrame {
    pub data: Bytes,
    pub keyframe: bool,
    pub codec: VideoCodec,
    pub chroma: ChromaSubsampling,
    pub color_depth: ColorDepth,
    pub width: u32,
    pub height: u32,
    pub timestamp_us: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct HostCodecCapabilities {
    pub supported_codecs: Vec<VideoCodec>,
    pub supports_yuv444: bool,
    pub supports_hdr10: bool,
    /// 实际存在的 HEVC 编码器名（按硬件到软件优先级选择），避免用 H.264 后端误推断。
    #[serde(skip)]
    pub hevc_encoder: Option<String>,
    /// 实际存在的 AV1 编码器名。
    #[serde(skip)]
    pub av1_encoder: Option<String>,
}

impl Default for HostCodecCapabilities {
    fn default() -> Self {
        Self {
            supported_codecs: vec![VideoCodec::H264],
            supports_yuv444: false,
            supports_hdr10: false,
            hevc_encoder: None,
            av1_encoder: None,
        }
    }
}

/// 读取一次编码器清单。命令无法执行或退出失败时保留基础 H.264 能力。
pub fn probe_codec_capabilities(ffmpeg_path: &str) -> HostCodecCapabilities {
    match new_hidden_command(resolve_ffmpeg_binary(ffmpeg_path))
        .args(["-hide_banner", "-encoders"])
        .output()
    {
        Ok(output) if output.status.success() => {
            parse_ffmpeg_encoder_capabilities(&String::from_utf8_lossy(&output.stdout))
        }
        _ => HostCodecCapabilities::default(),
    }
}

/// 在 FFmpeg 编码器探测结果上同时应用 GPU 编解码策略（包含编码器级与编解码器级过滤）。
pub fn probe_codec_capabilities_with_policy(
    ffmpeg_path: &str,
    policy: &EvaluatedCodecPolicy,
) -> HostCodecCapabilities {
    match new_hidden_command(resolve_ffmpeg_binary(ffmpeg_path))
        .args(["-hide_banner", "-encoders"])
        .output()
    {
        Ok(output) if output.status.success() => parse_ffmpeg_encoder_capabilities_with_policy(
            &String::from_utf8_lossy(&output.stdout),
            policy,
        ),
        _ => apply_gpu_policy(&HostCodecCapabilities::default(), policy),
    }
}

/// 将 GPU 策略应用到已探测的编解码能力上，过滤禁用编解码器与 HDR10/YUV444，并始终保留 H.264 兜底。
pub fn apply_gpu_policy(
    caps: &HostCodecCapabilities,
    policy: &EvaluatedCodecPolicy,
) -> HostCodecCapabilities {
    let mut supported_codecs = Vec::new();
    for &codec in &caps.supported_codecs {
        if (codec == VideoCodec::H264 || policy.is_codec_allowed(codec))
            && !supported_codecs.contains(&codec)
        {
            supported_codecs.push(codec);
        }
    }
    if !supported_codecs.contains(&VideoCodec::H264) {
        supported_codecs.insert(0, VideoCodec::H264);
    }

    HostCodecCapabilities {
        supported_codecs,
        supports_yuv444: caps.supports_yuv444 && !policy.disable_yuv444,
        supports_hdr10: caps.supports_hdr10 && !policy.disable_hdr10,
        hevc_encoder: caps.hevc_encoder.clone(),
        av1_encoder: caps.av1_encoder.clone(),
    }
}

/// 只读取视频编码器行的名称列，避免把说明里的别名识别成已安装编码器。
fn extract_ffmpeg_video_encoders(output: &str) -> HashSet<&str> {
    output
        .lines()
        .filter_map(|line| {
            let mut columns = line.split_whitespace();
            let flags = columns.next()?;
            (flags.len() == 6 && flags.starts_with('V')).then_some(columns.next()?)
        })
        .collect()
}

/// 根据筛选后的 FFmpeg 视频编码器集合计算宿主机对外通告的编码能力。
fn build_capabilities_from_encoders(encoders: &HashSet<&str>) -> HostCodecCapabilities {
    let has = |names: &[&str]| names.iter().any(|name| encoders.contains(name));
    let h264 = ["h264_amf", "h264_nvenc", "h264_qsv", "h264_mf", "libx264"];
    let hevc = ["hevc_amf", "hevc_nvenc", "hevc_qsv", "hevc_mf", "libx265"];
    let av1 = [
        "av1_amf",
        "av1_nvenc",
        "av1_qsv",
        "av1_mf",
        "libsvtav1",
        "libaom-av1",
    ];
    let pick = |names: &[&str]| {
        names
            .iter()
            .find(|name| encoders.contains(*name))
            .map(|name| (*name).to_string())
    };
    HostCodecCapabilities {
        supported_codecs: [
            (VideoCodec::H264, has(&h264)),
            (VideoCodec::H265, has(&hevc)),
            (VideoCodec::Av1, has(&av1)),
        ]
        .into_iter()
        .filter_map(|(codec, supported)| supported.then_some(codec))
        .collect(),
        supports_yuv444: has(&["libx264", "h264_nvenc", "libx265", "hevc_nvenc"]),
        supports_hdr10: has(&hevc) || has(&["av1_amf", "av1_nvenc", "av1_qsv", "libsvtav1"]),
        hevc_encoder: pick(&["hevc_amf", "hevc_nvenc", "hevc_qsv", "hevc_mf", "libx265"]),
        av1_encoder: pick(&[
            "av1_amf",
            "av1_nvenc",
            "av1_qsv",
            "av1_mf",
            "libsvtav1",
            "libaom-av1",
        ]),
    }
}

/// 只读取视频编码器行的名称列，避免把说明里的别名识别成已安装编码器。
pub fn parse_ffmpeg_encoder_capabilities(output: &str) -> HostCodecCapabilities {
    let encoders = extract_ffmpeg_video_encoders(output);
    build_capabilities_from_encoders(&encoders)
}

/// 解析 FFmpeg 编码器清单并按 GPU 策略过滤被禁用的硬件编码器、编解码器及 HDR10/YUV444。
pub fn parse_ffmpeg_encoder_capabilities_with_policy(
    output: &str,
    policy: &EvaluatedCodecPolicy,
) -> HostCodecCapabilities {
    let allowed_encoders: HashSet<&str> = extract_ffmpeg_video_encoders(output)
        .into_iter()
        .filter(|encoder| policy.is_hw_encoder_allowed(encoder))
        .collect();
    let raw = build_capabilities_from_encoders(&allowed_encoders);
    apply_gpu_policy(&raw, policy)
}

/// 按协议发送完整的一帧。通道积压时整帧丢弃非关键帧，返回零个分片。
pub async fn send_frame_over_data_channel(
    dc: &RTCDataChannel,
    frame_id: u32,
    frame: &EncodedVideoFrame,
) -> Result<usize, String> {
    if dc.ready_state() != RTCDataChannelState::Open {
        return Err("视频数据通道未打开".into());
    }
    if !frame.keyframe && dc.buffered_amount().await > MEDIA_DC_MAX_BUFFERED_BYTES {
        return Ok(0);
    }
    let chunks = encode_media_frame_chunks(
        frame.codec,
        frame.keyframe,
        frame.chroma,
        frame.color_depth,
        frame_id,
        frame.timestamp_us,
        frame.width,
        frame.height,
        &frame.data,
        DEFAULT_MEDIA_CHUNK_PAYLOAD,
    )
    .ok_or_else(|| "视频帧分片数量超出协议限制".to_string())?;
    let count = chunks.len();
    for chunk in chunks {
        dc.send(&Bytes::from(chunk))
            .await
            .map_err(|err| format!("发送视频分片失败: {err}"))?;
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hardware_encoder_list() {
        let output = " V....D h264_amf AMD\n V....D h264_nvenc Nvidia\n V..... h264_qsv Intel\n V..... h264_mf MF\n V..... hevc_amf AMD\n V....D hevc_nvenc Nvidia\n V..... hevc_qsv Intel\n V..... hevc_mf MF\n V..... av1_amf AMD\n V..... av1_nvenc Nvidia\n V..... av1_qsv Intel\n V..... av1_mf MF";
        let caps = parse_ffmpeg_encoder_capabilities(output);
        assert_eq!(
            caps.supported_codecs,
            [VideoCodec::H264, VideoCodec::H265, VideoCodec::Av1]
        );
        assert!(caps.supports_yuv444 && caps.supports_hdr10);
    }

    #[test]
    fn parses_libx264_without_matching_descriptions_or_other_encoders() {
        let caps = parse_ffmpeg_encoder_capabilities(
            " V....D libx264 H.264 fallback\n V..... libx265_alt hevc_nvenc libsvtav1\n A..... hevc_amf fake",
        );
        assert_eq!(caps.supported_codecs, [VideoCodec::H264]);
        assert!(caps.supports_yuv444);
        assert!(!caps.supports_hdr10);
    }

    #[test]
    fn empty_listing_has_no_encoders() {
        let caps = parse_ffmpeg_encoder_capabilities("");
        assert!(caps.supported_codecs.is_empty());
        assert!(!caps.supports_yuv444 && !caps.supports_hdr10);
    }

    #[test]
    fn apply_gpu_policy_filters_codecs_flags_and_preserves_h264_baseline() {
        let caps = HostCodecCapabilities {
            supported_codecs: vec![VideoCodec::H264, VideoCodec::H265, VideoCodec::Av1],
            supports_yuv444: true,
            supports_hdr10: true,
            ..HostCodecCapabilities::default()
        };
        let policy = EvaluatedCodecPolicy {
            primary_gpu: Some("NVIDIA GeForce GTX 970".to_string()),
            disabled_codecs: vec![VideoCodec::H264, VideoCodec::H265, VideoCodec::Av1],
            disabled_hw_encoders: Vec::new(),
            disable_hdr10: true,
            disable_yuv444: false,
            notes: vec!["nvidia_maxwell_no_h265".to_string()],
        };

        let filtered = apply_gpu_policy(&caps, &policy);
        assert_eq!(filtered.supported_codecs, vec![VideoCodec::H264]);
        assert!(filtered.supports_yuv444);
        assert!(!filtered.supports_hdr10);

        let kepler_policy = EvaluatedCodecPolicy {
            disable_hdr10: true,
            disable_yuv444: true,
            ..Default::default()
        };
        let kepler_caps = apply_gpu_policy(&caps, &kepler_policy);
        assert_eq!(
            kepler_caps.supported_codecs,
            vec![VideoCodec::H264, VideoCodec::H265, VideoCodec::Av1]
        );
        assert!(!kepler_caps.supports_yuv444);
        assert!(!kepler_caps.supports_hdr10);
    }

    #[test]
    fn parse_ffmpeg_encoder_capabilities_with_policy_filters_blocked_hw_encoders() {
        // 仅有 hevc_nvenc（无 libx265）时禁用 hevc_nvenc，应不再通告 HEVC/HDR10。
        let nvenc_only = " V....D h264_nvenc Nvidia\n V....D hevc_nvenc Nvidia\n V....D libx264 SW";
        let block_hevc_nvenc = EvaluatedCodecPolicy {
            disabled_hw_encoders: vec!["hevc_nvenc".to_string()],
            ..Default::default()
        };
        let caps_no_sw = parse_ffmpeg_encoder_capabilities_with_policy(nvenc_only, &block_hevc_nvenc);
        assert_eq!(caps_no_sw.supported_codecs, vec![VideoCodec::H264]);
        assert!(caps_no_sw.supports_yuv444);
        assert!(!caps_no_sw.supports_hdr10);

        // 若同时存在允许使用的 libx265，即使禁用 hevc_nvenc 仍保留 H265 与 HDR10。
        let nvenc_with_x265 =
            " V....D h264_nvenc Nvidia\n V....D hevc_nvenc Nvidia\n V....D libx265 SW";
        let caps_with_sw =
            parse_ffmpeg_encoder_capabilities_with_policy(nvenc_with_x265, &block_hevc_nvenc);
        assert_eq!(
            caps_with_sw.supported_codecs,
            vec![VideoCodec::H264, VideoCodec::H265]
        );
        assert!(caps_with_sw.supports_hdr10);

        // 当全部编码器均被禁用时，仍保证返回 H.264 兜底能力。
        let hw_only = " V....D h264_nvenc Nvidia\n V....D hevc_nvenc Nvidia";
        let block_all_nvenc = EvaluatedCodecPolicy {
            disabled_hw_encoders: vec!["nvenc".to_string()],
            ..Default::default()
        };
        let fallback_caps =
            parse_ffmpeg_encoder_capabilities_with_policy(hw_only, &block_all_nvenc);
        assert_eq!(fallback_caps.supported_codecs, vec![VideoCodec::H264]);
        assert!(!fallback_caps.supports_yuv444);
        assert!(!fallback_caps.supports_hdr10);
    }
}
