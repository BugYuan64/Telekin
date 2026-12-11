//! 高精度视频裸流（H.264 4:4:4 / H.265 10-bit HDR10 / AV1）二进制分片协议。
//!
//! 职责：
//! - 绕开浏览器原生 WebRTC RTP 管线对 8-bit 4:2:0 的硬限制，复用现有 P2P/TURN
//!   加密 WebRTC DataChannel (`media_raw`) 传输高精度编码帧；
//! - 定义固定 24 字节小端序帧头，将单帧按安全 SCTP MTU（默认 14 KiB）切片并支持确定性解包；
//! - 保持纯 Rust 零外部依赖，便于与前端 `apps/web/src/media/MediaFrameAssembler.ts` 逐字节对齐。

use crate::control::{ChromaSubsampling, ColorDepth, VideoCodec};

/// 二进制媒体分片固定帧头长度（字节）。
pub const MEDIA_FRAME_HEADER_LEN: usize = 24;

/// 帧头魔数（ASCII `"TK"`）。
pub const MEDIA_FRAME_MAGIC: [u8; 2] = [0x54, 0x4B];

/// 单片推荐最大负载字节数（留足 SCTP/DTLS 封装余量，避免超出 16 KiB 浏览器限制）。
pub const DEFAULT_MEDIA_CHUNK_PAYLOAD: usize = 14_000;

/// 标志位：是否为 IDR/关键帧。
pub const MEDIA_FLAG_KEYFRAME: u8 = 0b0000_0001;
/// 标志位：是否为 4:4:4 色度采样。
pub const MEDIA_FLAG_YUV444: u8 = 0b0000_0010;
/// 标志位：是否为 10-bit HDR10（BT.2020 PQ）。
pub const MEDIA_FLAG_HDR10: u8 = 0b0000_0100;

/// 解析后的二进制媒体分片头元数据。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MediaChunkHeader {
    pub codec: VideoCodec,
    pub keyframe: bool,
    pub chroma: ChromaSubsampling,
    pub color_depth: ColorDepth,
    pub frame_id: u32,
    pub chunk_index: u16,
    pub chunk_count: u16,
    pub timestamp_us: u64,
    pub width: u16,
    pub height: u16,
}

/// 将单帧元数据（不含负载）编码为 24 字节小端帧头，切片后拼装多个完整二进制包。
///
/// 空负载直接返回空列表；`max_payload_bytes` 为 0 时回落到 `DEFAULT_MEDIA_CHUNK_PAYLOAD`。
/// 若分片数量超出 `u16::MAX`，返回 `None`。
#[allow(clippy::too_many_arguments)]
pub fn encode_media_frame_chunks(
    codec: VideoCodec,
    keyframe: bool,
    chroma: ChromaSubsampling,
    color_depth: ColorDepth,
    frame_id: u32,
    timestamp_us: u64,
    width: u32,
    height: u32,
    payload: &[u8],
    max_payload_bytes: usize,
) -> Option<Vec<Vec<u8>>> {
    if payload.is_empty() {
        return Some(Vec::new());
    }
    let chunk_size = if max_payload_bytes == 0 {
        DEFAULT_MEDIA_CHUNK_PAYLOAD
    } else {
        max_payload_bytes
    };
    let total_chunks = payload.len().div_ceil(chunk_size);
    let chunk_count = u16::try_from(total_chunks).ok()?;

    let codec_id: u8 = match codec {
        VideoCodec::H264 => 0,
        VideoCodec::H265 => 1,
        VideoCodec::Av1 => 2,
    };
    let mut flags: u8 = 0;
    if keyframe {
        flags |= MEDIA_FLAG_KEYFRAME;
    }
    if chroma == ChromaSubsampling::Yuv444 {
        flags |= MEDIA_FLAG_YUV444;
    }
    if color_depth == ColorDepth::Bit10Hdr10 {
        flags |= MEDIA_FLAG_HDR10;
    }

    let w16 = u16::try_from(width.min(u32::from(u16::MAX))).unwrap_or(u16::MAX);
    let h16 = u16::try_from(height.min(u32::from(u16::MAX))).unwrap_or(u16::MAX);

    let mut out = Vec::with_capacity(total_chunks);
    for (idx, part) in payload.chunks(chunk_size).enumerate() {
        let mut buf = Vec::with_capacity(MEDIA_FRAME_HEADER_LEN + part.len());
        buf.extend_from_slice(&MEDIA_FRAME_MAGIC);
        buf.push(codec_id);
        buf.push(flags);
        buf.extend_from_slice(&frame_id.to_le_bytes());
        buf.extend_from_slice(&(idx as u16).to_le_bytes());
        buf.extend_from_slice(&chunk_count.to_le_bytes());
        buf.extend_from_slice(&timestamp_us.to_le_bytes());
        buf.extend_from_slice(&w16.to_le_bytes());
        buf.extend_from_slice(&h16.to_le_bytes());
        buf.extend_from_slice(part);
        out.push(buf);
    }
    Some(out)
}

/// 解析单个二进制分片，返回帧头与负载切片；魔数、长度或编解码枚举非法时返回 `None`。
pub fn decode_media_chunk(packet: &[u8]) -> Option<(MediaChunkHeader, &[u8])> {
    if packet.len() < MEDIA_FRAME_HEADER_LEN {
        return None;
    }
    if packet[0..2] != MEDIA_FRAME_MAGIC {
        return None;
    }
    let codec = match packet[2] {
        0 => VideoCodec::H264,
        1 => VideoCodec::H265,
        2 => VideoCodec::Av1,
        _ => return None,
    };
    let flags = packet[3];
    let frame_id = u32::from_le_bytes([packet[4], packet[5], packet[6], packet[7]]);
    let chunk_index = u16::from_le_bytes([packet[8], packet[9]]);
    let chunk_count = u16::from_le_bytes([packet[10], packet[11]]);
    if chunk_count == 0 || chunk_index >= chunk_count {
        return None;
    }
    let timestamp_us = u64::from_le_bytes([
        packet[12], packet[13], packet[14], packet[15], packet[16], packet[17], packet[18],
        packet[19],
    ]);
    let width = u16::from_le_bytes([packet[20], packet[21]]);
    let height = u16::from_le_bytes([packet[22], packet[23]]);

    let header = MediaChunkHeader {
        codec,
        keyframe: (flags & MEDIA_FLAG_KEYFRAME) != 0,
        chroma: if (flags & MEDIA_FLAG_YUV444) != 0 {
            ChromaSubsampling::Yuv444
        } else {
            ChromaSubsampling::Yuv420
        },
        color_depth: if (flags & MEDIA_FLAG_HDR10) != 0 {
            ColorDepth::Bit10Hdr10
        } else {
            ColorDepth::Bit8
        },
        frame_id,
        chunk_index,
        chunk_count,
        timestamp_us,
        width,
        height,
    };
    Some((header, &packet[MEDIA_FRAME_HEADER_LEN..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_and_decodes_multi_chunk_hdr10_444_frame() {
        let payload: Vec<u8> = (0..31_500usize).map(|i| (i % 251) as u8).collect();
        let chunks = encode_media_frame_chunks(
            VideoCodec::H265,
            true,
            ChromaSubsampling::Yuv444,
            ColorDepth::Bit10Hdr10,
            42,
            1_234_567_890,
            3840,
            2160,
            &payload,
            14_000,
        )
        .expect("chunks");
        assert_eq!(chunks.len(), 3);

        let mut reassembled = Vec::new();
        for (idx, pkt) in chunks.iter().enumerate() {
            let (hdr, body) = decode_media_chunk(pkt).expect("valid chunk");
            assert_eq!(hdr.codec, VideoCodec::H265);
            assert!(hdr.keyframe);
            assert_eq!(hdr.chroma, ChromaSubsampling::Yuv444);
            assert_eq!(hdr.color_depth, ColorDepth::Bit10Hdr10);
            assert_eq!(hdr.frame_id, 42);
            assert_eq!(hdr.chunk_index, idx as u16);
            assert_eq!(hdr.chunk_count, 3);
            assert_eq!(hdr.timestamp_us, 1_234_567_890);
            assert_eq!(hdr.width, 3840);
            assert_eq!(hdr.height, 2160);
            reassembled.extend_from_slice(body);
        }
        assert_eq!(reassembled, payload);
    }

    #[test]
    fn rejects_invalid_magic_or_short_packets() {
        assert!(decode_media_chunk(&[0u8; 10]).is_none());
        let mut bad = vec![0u8; MEDIA_FRAME_HEADER_LEN + 4];
        bad[0] = b'X';
        bad[1] = b'Y';
        assert!(decode_media_chunk(&bad).is_none());
    }
}
