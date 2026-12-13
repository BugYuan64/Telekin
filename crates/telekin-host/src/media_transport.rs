//! 探测 FFmpeg 编码器清单，并经 `media_raw` 发送协议定义的二进制帧分片。

use std::process::Command;

use bytes::Bytes;
use serde::Serialize;
use telekin_protocol::{
    ChromaSubsampling, ColorDepth, DEFAULT_MEDIA_CHUNK_PAYLOAD, VideoCodec,
    encode_media_frame_chunks,
};
use webrtc::data_channel::RTCDataChannel;
use webrtc::data_channel::data_channel_state::RTCDataChannelState;

use crate::config::resolve_ffmpeg_binary;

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
}

impl Default for HostCodecCapabilities {
    fn default() -> Self {
        Self {
            supported_codecs: vec![VideoCodec::H264],
            supports_yuv444: false,
            supports_hdr10: false,
        }
    }
}

/// 读取一次编码器清单。命令无法执行或退出失败时保留基础 H.264 能力。
pub fn probe_codec_capabilities(ffmpeg_path: &str) -> HostCodecCapabilities {
    match Command::new(resolve_ffmpeg_binary(ffmpeg_path))
        .args(["-hide_banner", "-encoders"])
        .output()
    {
        Ok(output) if output.status.success() => {
            parse_ffmpeg_encoder_capabilities(&String::from_utf8_lossy(&output.stdout))
        }
        _ => HostCodecCapabilities::default(),
    }
}

/// 只读取视频编码器行的名称列，避免把说明里的别名识别成已安装编码器。
pub fn parse_ffmpeg_encoder_capabilities(output: &str) -> HostCodecCapabilities {
    let encoders: std::collections::HashSet<_> = output
        .lines()
        .filter_map(|line| {
            let mut columns = line.split_whitespace();
            let flags = columns.next()?;
            (flags.len() == 6 && flags.starts_with('V')).then_some(columns.next()?)
        })
        .collect();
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
    }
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
}
