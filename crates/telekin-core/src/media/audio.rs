//! Opus RTP 音频解包辅助模块。
//!
//! 职责：
//! - 从 48kHz 立体声 Opus RTP 包中提取原始 Opus 负载；
//! - 防回绕展开 32 位 RTP 时间戳并换算为单调微秒级 `pts_us`，供平台端（如 Android MediaCodec/libopus）解码播放。

use webrtc::rtp::packet::Packet as RtpPacket;

use crate::media::h264::RtpTimestampUnwrapper;
use crate::types::AudioOpusPacket;

/// Telekin 音频轨默认采样率（48 kHz）。
pub const OPUS_SAMPLE_RATE: u32 = 48_000;
/// Telekin 音频轨默认声道数（立体声）。
pub const OPUS_CHANNELS: u8 = 2;

/// Opus RTP 时间戳展开状态。
#[derive(Debug, Default, Clone)]
pub struct OpusRtpState {
    ts_unwrapper: RtpTimestampUnwrapper,
}

impl OpusRtpState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.ts_unwrapper.reset();
    }
}

/// 从 `webrtc::rtp::packet::Packet` 提取原始 Opus 音频包与微秒级时间戳。
pub fn extract_opus_rtp_packet(
    packet: &RtpPacket,
    state: &mut OpusRtpState,
) -> Option<AudioOpusPacket> {
    extract_opus_payload(&packet.payload, packet.header.timestamp, state)
}

/// 按显式载荷与 48kHz RTP 时间戳构建 `AudioOpusPacket`（空载荷返回 `None`）。
pub fn extract_opus_payload(
    payload: &[u8],
    rtp_timestamp: u32,
    state: &mut OpusRtpState,
) -> Option<AudioOpusPacket> {
    if payload.is_empty() {
        return None;
    }
    let ticks = state.ts_unwrapper.unwrap_ticks(rtp_timestamp);
    let pts_us = ((ticks as u128) * 1_000_000 / u128::from(OPUS_SAMPLE_RATE)) as u64;
    Some(AudioOpusPacket {
        data: payload.to_vec(),
        pts_us,
        sample_rate: OPUS_SAMPLE_RATE,
        channels: OPUS_CHANNELS,
    })
}

#[cfg(test)]
mod tests {
    use bytes::Bytes;
    use webrtc::rtp::header::Header;

    use super::*;

    #[test]
    fn extracts_opus_packets_with_monotonic_48khz_pts_across_wrap() {
        let mut state = OpusRtpState::new();
        let empty = RtpPacket::default();
        assert!(extract_opus_rtp_packet(&empty, &mut state).is_none());

        let base = u32::MAX - 480;
        let pkt1 = RtpPacket {
            header: Header {
                timestamp: base,
                ..Default::default()
            },
            payload: Bytes::from_static(&[0xF8, 0xFF, 0xFE]),
        };
        let a1 = extract_opus_rtp_packet(&pkt1, &mut state).unwrap();
        assert_eq!(a1.pts_us, 0);
        assert_eq!(a1.sample_rate, 48_000);
        assert_eq!(a1.channels, 2);
        assert_eq!(a1.data, vec![0xF8, 0xFF, 0xFE]);

        // 20ms @ 48kHz = 960 ticks (crosses u32::MAX cleanly).
        let pkt2 = RtpPacket {
            header: Header {
                timestamp: base.wrapping_add(960),
                ..Default::default()
            },
            payload: Bytes::from_static(&[0xFC, 0x01, 0x02, 0x03]),
        };
        let a2 = extract_opus_rtp_packet(&pkt2, &mut state).unwrap();
        assert_eq!(a2.pts_us, 20_000);
        assert_eq!(a2.data, vec![0xFC, 0x01, 0x02, 0x03]);
    }
}
