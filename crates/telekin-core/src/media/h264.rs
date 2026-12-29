//! RFC 6184 H.264 RTP 解包器与 Annex-B 访问单元（Access Unit）重组模块。
//!
//! 职责：
//! - 解析 Single NALU (1..=23)、STAP-A (24) 与 FU-A (28) 分片包；
//! - 检测 RTP 序列号不连续与丢包，安全丢弃残缺 FU-A，杜绝向硬解器输出损坏载荷；
//! - 缓存最新 SPS (7) / PPS (8) 并通过 Exp-Golomb 位流解析真实视频分辨率，在变更时输出 `VideoConfig`；
//! - 在 IDR (5) 关键帧访问单元前自动补齐 `00 00 00 01` Annex-B 起始码格式的缓存 SPS/PPS；
//! - 将 90kHz 32 位 RTP 时间戳防回绕展开为单调微秒级 `pts_us`。

use std::time::{Duration, Instant};

use telekin_protocol::VideoCodec;
use webrtc::rtp::packet::Packet as RtpPacket;

use crate::types::{VideoAccessUnit, VideoConfig};

/// 4 字节 H.264 Annex-B 起始码。
pub const ANNEX_B_START_CODE: [u8; 4] = [0x00, 0x00, 0x00, 0x01];

/// 单个 NALU（含 Single NALU / STAP-A 子 NALU / FU-A 重组结果）大小上限（4 MiB）。
pub const MAX_SINGLE_NALU_BYTES: usize = 4 * 1024 * 1024;

/// 单个 Annex-B 访问单元总字节上限（8 MiB，包含所有 4 字节 Annex-B 起始码）。
pub const MAX_AU_TOTAL_BYTES: usize = 8 * 1024 * 1024;

/// 单个访问单元允许包含的最大 NALU 数量上限。
pub const MAX_AU_NALUS: usize = 256;

/// SPS / PPS 参数集 NALU 最大允许字节数（4 KiB）。
pub const MAX_PARAMETER_SET_BYTES: usize = 4096;

/// 默认陈旧非关键帧丢弃阈值（350 毫秒）。
/// 仅作为极端延迟保护；TURN/WAN 链路抖动下需要给非关键帧更宽裕的组装时间，
/// 避免因单次到达延迟就丢弃参考帧并触发关键帧恢复风暴。
pub const STALE_NON_KEYFRAME_THRESHOLD: Duration = Duration::from_millis(350);

/// 解包单个 RTP 包产生的输出事件。
#[derive(Debug, Default, Clone)]
pub struct DepacketizeOutput {
    /// 当 SPS/PPS 首次集齐或发生变更时产生新的视频解码器配置。
    pub video_config: Option<VideoConfig>,
    /// 本次解包产出的完整 Annex-B 视频访问单元（通常 0 或 1 个；跨时间戳补刷时可能 2 个）。
    pub access_units: Vec<VideoAccessUnit>,
    /// 是否检测到 RTP 丢包或残缺 FU-A（调用方可据此触发 RTCP PLI）。
    pub packet_loss: bool,
    /// 本次 RTP 序列号空洞估算的丢包计数。
    pub packets_lost_count: u64,
}

/// 32 位 RTP 时间戳防回绕展开器（90kHz / 48kHz 通用）。
#[derive(Debug, Default, Clone)]
pub(crate) struct RtpTimestampUnwrapper {
    last_rtp: Option<u32>,
    extended: u64,
}

impl RtpTimestampUnwrapper {
    pub(crate) fn unwrap_ticks(&mut self, rtp_ts: u32) -> u64 {
        match self.last_rtp {
            None => {
                self.last_rtp = Some(rtp_ts);
                self.extended = 0;
                0
            }
            Some(prev) => {
                let diff = rtp_ts.wrapping_sub(prev) as i32;
                if diff >= 0 {
                    self.extended = self.extended.saturating_add(diff as u64);
                    self.last_rtp = Some(rtp_ts);
                    self.extended
                } else {
                    self.extended.saturating_sub(diff.unsigned_abs() as u64)
                }
            }
        }
    }

    pub(crate) fn reset(&mut self) {
        self.last_rtp = None;
        self.extended = 0;
    }
}

/// RFC 6184 H.264 RTP 解包器。
#[derive(Debug)]
pub struct H264RtpDepacketizer {
    last_seq: Option<u16>,
    current_ts: Option<u32>,
    current_au_started_at: Option<Instant>,
    ts_unwrapper: RtpTimestampUnwrapper,
    fu_buf: Vec<u8>,
    in_fu: bool,
    au_nalus: Vec<Vec<u8>>,
    au_total_bytes: usize,
    au_has_sps: bool,
    au_has_pps: bool,
    au_is_keyframe: bool,
    au_has_vcl: bool,
    au_corrupted: bool,
    cached_sps: Option<Vec<u8>>,
    cached_pps: Option<Vec<u8>>,
    width: u32,
    height: u32,
    config_dirty: bool,
}

impl Default for H264RtpDepacketizer {
    fn default() -> Self {
        Self::new()
    }
}

impl H264RtpDepacketizer {
    /// 创建全新的 H.264 RTP 解包器实例。
    pub fn new() -> Self {
        Self {
            last_seq: None,
            current_ts: None,
            current_au_started_at: None,
            ts_unwrapper: RtpTimestampUnwrapper::default(),
            fu_buf: Vec::new(),
            in_fu: false,
            au_nalus: Vec::new(),
            au_total_bytes: 0,
            au_has_sps: false,
            au_has_pps: false,
            au_is_keyframe: false,
            au_has_vcl: false,
            au_corrupted: false,
            cached_sps: None,
            cached_pps: None,
            width: 0,
            height: 0,
            config_dirty: false,
        }
    }

    /// 重置解包器全部内部缓冲与缓存参数集。
    pub fn reset(&mut self) {
        self.last_seq = None;
        self.current_ts = None;
        self.current_au_started_at = None;
        self.ts_unwrapper.reset();
        self.clear_au();
        self.cached_sps = None;
        self.cached_pps = None;
        self.width = 0;
        self.height = 0;
        self.config_dirty = false;
    }

    /// 返回当前已缓存的最近视频配置（SPS 与 PPS 均就绪时返回 `Some`）。
    pub fn current_config(&self) -> Option<VideoConfig> {
        Some(VideoConfig {
            codec: VideoCodec::H264,
            width: self.width,
            height: self.height,
            sps: self.cached_sps.clone()?,
            pps: self.cached_pps.clone()?,
            hdr10: false,
            yuv444: false,
        })
    }

    /// 推送一个 `webrtc::rtp::packet::Packet` 并执行解包。
    pub fn push_packet(&mut self, packet: &RtpPacket) -> DepacketizeOutput {
        self.push_rtp_fields(
            packet.header.sequence_number,
            packet.header.timestamp,
            packet.header.marker,
            &packet.payload,
        )
    }

    /// 按显式 RTP 头字段与载荷执行解包（便于金样本单元测试）。
    pub fn push_rtp_fields(
        &mut self,
        sequence_number: u16,
        timestamp: u32,
        marker: bool,
        payload: &[u8],
    ) -> DepacketizeOutput {
        self.push_rtp_fields_at(sequence_number, timestamp, marker, payload, Instant::now())
    }

    /// 指定到达时刻执行解包（支持确定性陈旧帧与组装耗时测试）。
    pub fn push_rtp_fields_at(
        &mut self,
        sequence_number: u16,
        timestamp: u32,
        marker: bool,
        payload: &[u8],
        now: Instant,
    ) -> DepacketizeOutput {
        let mut out = DepacketizeOutput::default();
        if payload.is_empty() {
            return out;
        }

        // 1. 检测重复包、乱序旧包与序列号空洞。
        let mut seq_gap = false;
        if let Some(prev_seq) = self.last_seq {
            let delta = sequence_number.wrapping_sub(prev_seq);
            if delta == 0 || delta > 0x8000 {
                // 重复包或严重滞后旧包，直接忽略以免破坏当前重组态。
                return out;
            }
            if delta > 1 {
                seq_gap = true;
                out.packet_loss = true;
                out.packets_lost_count = u64::from(delta - 1);
            }
        }
        self.last_seq = Some(sequence_number);

        // 2. 若时间戳切换，处理上一帧未完结的访问单元。
        let ts_changed = self.current_ts.is_some_and(|prev_ts| prev_ts != timestamp);
        if ts_changed {
            if seq_gap || self.in_fu || self.au_corrupted {
                // 跨帧边界期间发生丢包或残缺 FU-A，安全丢弃上一帧残片。
                if self.in_fu {
                    out.packet_loss = true;
                }
                self.clear_au();
            } else if let Some(prev_ts) = self.current_ts
                && let Some(au) = self.finalize_au(prev_ts, &mut out)
            {
                out.access_units.push(au);
            }
            self.current_ts = Some(timestamp);
            self.current_au_started_at = Some(now);
        } else if self.current_ts.is_none() {
            self.current_ts = Some(timestamp);
            self.current_au_started_at = Some(now);
        } else if seq_gap {
            // 同一访问单元内部发生丢包：立即丢弃进行中的 FU-A，并将当前 AU 标记为损坏。
            self.mark_au_corrupted(&mut out);
        }

        // 3. 解析 RFC 6184 NAL 单元类型。
        let nal_header = payload[0];
        let nal_type = nal_header & 0x1F;
        match nal_type {
            1..=23 => {
                if self.in_fu {
                    self.mark_au_corrupted(&mut out);
                }
                self.accept_complete_nalu(payload, &mut out);
            }
            24 => {
                // STAP-A: [header:1]([size:u16 BE][nalu:size])*
                if self.in_fu {
                    self.mark_au_corrupted(&mut out);
                }
                let mut offset = 1usize;
                while offset + 2 <= payload.len() {
                    let nalu_len = u16::from_be_bytes([payload[offset], payload[offset + 1]]) as usize;
                    offset += 2;
                    if nalu_len == 0 || offset + nalu_len > payload.len() {
                        self.mark_au_corrupted(&mut out);
                        break;
                    }
                    self.accept_complete_nalu(&payload[offset..offset + nalu_len], &mut out);
                    if self.au_corrupted {
                        break;
                    }
                    offset += nalu_len;
                }
            }
            28 => {
                // FU-A: [fu_indicator:1][fu_header:1][fragment...]
                if payload.len() < 2 {
                    self.mark_au_corrupted(&mut out);
                } else {
                    let fu_indicator = payload[0];
                    let fu_header = payload[1];
                    let start_bit = (fu_header & 0x80) != 0;
                    let end_bit = (fu_header & 0x40) != 0;
                    let orig_type = fu_header & 0x1F;
                    let frag = &payload[2..];

                    if start_bit {
                        if self.in_fu {
                            // 上一个 FU-A 未收到 end 位即被新分片打断。
                            self.mark_au_corrupted(&mut out);
                        }
                        let reconstructed_len = 1usize.saturating_add(frag.len());
                        let is_param_set = matches!(orig_type, 7 | 8);
                        if reconstructed_len > MAX_SINGLE_NALU_BYTES
                            || (is_param_set && reconstructed_len > MAX_PARAMETER_SET_BYTES)
                            || self.au_nalus.len() >= MAX_AU_NALUS
                            || self
                                .au_total_bytes
                                .saturating_add(ANNEX_B_START_CODE.len())
                                .saturating_add(reconstructed_len)
                                > MAX_AU_TOTAL_BYTES
                        {
                            self.mark_au_corrupted(&mut out);
                        } else if !self.au_corrupted {
                            let reconstructed_header = (fu_indicator & 0xE0) | orig_type;
                            self.fu_buf.clear();
                            self.fu_buf.reserve(reconstructed_len);
                            self.fu_buf.push(reconstructed_header);
                            self.fu_buf.extend_from_slice(frag);
                            self.in_fu = true;

                            if end_bit {
                                let nalu = std::mem::take(&mut self.fu_buf);
                                self.in_fu = false;
                                self.accept_complete_nalu(&nalu, &mut out);
                            }
                        }
                    } else if !self.in_fu {
                        // 起始分片丢失，孤立中间/尾分片必须直接丢弃。
                        self.mark_au_corrupted(&mut out);
                    } else {
                        let reconstructed_type =
                            self.fu_buf.first().map(|b| b & 0x1F).unwrap_or(orig_type);
                        let is_param_set =
                            matches!(reconstructed_type, 7 | 8) || matches!(orig_type, 7 | 8);
                        let next_len = self.fu_buf.len().saturating_add(frag.len());
                        if next_len > MAX_SINGLE_NALU_BYTES
                            || (is_param_set && next_len > MAX_PARAMETER_SET_BYTES)
                            || self
                                .au_total_bytes
                                .saturating_add(ANNEX_B_START_CODE.len())
                                .saturating_add(next_len)
                                > MAX_AU_TOTAL_BYTES
                        {
                            self.mark_au_corrupted(&mut out);
                        } else {
                            self.fu_buf.extend_from_slice(frag);
                            if end_bit {
                                let nalu = std::mem::take(&mut self.fu_buf);
                                self.in_fu = false;
                                self.accept_complete_nalu(&nalu, &mut out);
                            }
                        }
                    }
                }
            }
            _ => {
                // 忽略暂未使用的打包类型（如 FU-B / MTAP / 保留类型）。
            }
        }

        // 4. Marker 位标志当前访问单元结束，组装并输出 Annex-B AU。
        if marker {
            if let Some(au) = self.finalize_au(timestamp, &mut out) {
                out.access_units.push(au);
            }
            self.current_ts = None;
            self.current_au_started_at = None;
        }

        out
    }

    /// 返回当前正在拼装的访问单元首包到达时刻（用于判定组装/队列陈旧度）。
    pub fn current_au_started_at(&self) -> Option<Instant> {
        self.current_au_started_at
    }

    fn mark_au_corrupted(&mut self, out: &mut DepacketizeOutput) {
        self.fu_buf = Vec::new();
        self.in_fu = false;
        self.au_nalus.clear();
        self.au_total_bytes = 0;
        self.au_corrupted = true;
        out.packet_loss = true;
    }

    fn accept_complete_nalu(&mut self, nalu: &[u8], out: &mut DepacketizeOutput) {
        if nalu.is_empty() {
            return;
        }
        let nal_type = nalu[0] & 0x1F;
        if nalu.len() > MAX_SINGLE_NALU_BYTES {
            self.mark_au_corrupted(out);
            return;
        }
        if matches!(nal_type, 7 | 8) && nalu.len() > MAX_PARAMETER_SET_BYTES {
            self.mark_au_corrupted(out);
            return;
        }
        if self.au_corrupted {
            return;
        }
        let annex_b_len = ANNEX_B_START_CODE.len().saturating_add(nalu.len());
        if self.au_nalus.len() >= MAX_AU_NALUS
            || self.au_total_bytes.saturating_add(annex_b_len) > MAX_AU_TOTAL_BYTES
        {
            self.mark_au_corrupted(out);
            return;
        }

        match nal_type {
            7 => {
                // SPS
                if self.cached_sps.as_deref() != Some(nalu) {
                    self.cached_sps = Some(nalu.to_vec());
                    if let Some((w, h)) = parse_h264_sps_dimensions(nalu) {
                        self.width = w;
                        self.height = h;
                    }
                    self.config_dirty = true;
                }
                self.au_has_sps = true;
            }
            8 => {
                // PPS
                if self.cached_pps.as_deref() != Some(nalu) {
                    self.cached_pps = Some(nalu.to_vec());
                    self.config_dirty = true;
                }
                self.au_has_pps = true;
            }
            5 => {
                // IDR 关键帧切片
                self.au_is_keyframe = true;
                self.au_has_vcl = true;
            }
            1..=4 => {
                // 非 IDR VCL 切片
                self.au_has_vcl = true;
            }
            _ => {}
        }

        self.au_nalus.push(nalu.to_vec());
        self.au_total_bytes = self.au_total_bytes.saturating_add(annex_b_len);

        if self.config_dirty
            && let (Some(sps), Some(pps)) = (&self.cached_sps, &self.cached_pps)
        {
            out.video_config = Some(VideoConfig {
                codec: VideoCodec::H264,
                width: self.width,
                height: self.height,
                sps: sps.clone(),
                pps: pps.clone(),
                hdr10: false,
                yuv444: false,
            });
            self.config_dirty = false;
        }
    }

    fn finalize_au(
        &mut self,
        rtp_timestamp: u32,
        out: &mut DepacketizeOutput,
    ) -> Option<VideoAccessUnit> {
        let corrupted = self.au_corrupted || self.in_fu;
        let has_vcl = self.au_has_vcl;
        let is_keyframe = self.au_is_keyframe;
        let has_sps = self.au_has_sps;
        let has_pps = self.au_has_pps;
        let nalus = std::mem::take(&mut self.au_nalus);
        self.clear_au();

        if corrupted || nalus.is_empty() || !has_vcl {
            return None;
        }

        let prepend_sps = is_keyframe && !has_sps;
        let prepend_pps = is_keyframe && !has_pps;

        let mut total_len = 0usize;
        if prepend_sps && let Some(sps) = &self.cached_sps {
            total_len = total_len.saturating_add(ANNEX_B_START_CODE.len() + sps.len());
        }
        if prepend_pps && let Some(pps) = &self.cached_pps {
            total_len = total_len.saturating_add(ANNEX_B_START_CODE.len() + pps.len());
        }
        for nalu in &nalus {
            total_len = total_len.saturating_add(ANNEX_B_START_CODE.len() + nalu.len());
        }
        if total_len > MAX_AU_TOTAL_BYTES {
            out.packet_loss = true;
            return None;
        }

        let mut data = Vec::with_capacity(total_len);
        if prepend_sps && let Some(sps) = &self.cached_sps {
            data.extend_from_slice(&ANNEX_B_START_CODE);
            data.extend_from_slice(sps);
        }
        if prepend_pps && let Some(pps) = &self.cached_pps {
            data.extend_from_slice(&ANNEX_B_START_CODE);
            data.extend_from_slice(pps);
        }
        for nalu in nalus {
            data.extend_from_slice(&ANNEX_B_START_CODE);
            data.extend_from_slice(&nalu);
        }

        let extended_ticks = self.ts_unwrapper.unwrap_ticks(rtp_timestamp);
        let pts_us = ((extended_ticks as u128) * 1_000_000 / 90_000) as u64;

        Some(VideoAccessUnit {
            data,
            pts_us,
            keyframe: is_keyframe,
            codec: VideoCodec::H264,
            width: self.width,
            height: self.height,
        })
    }

    fn clear_au(&mut self) {
        self.fu_buf.clear();
        self.in_fu = false;
        self.au_nalus.clear();
        self.au_total_bytes = 0;
        self.au_has_sps = false;
        self.au_has_pps = false;
        self.au_is_keyframe = false;
        self.au_has_vcl = false;
        self.au_corrupted = false;
    }
}

/// 从原始 H.264 SPS NALU（不含起始码）解析编码分辨率 `(width, height)`。
pub fn parse_h264_sps_dimensions(nalu: &[u8]) -> Option<(u32, u32)> {
    if nalu.len() < 4 || (nalu[0] & 0x1F) != 7 {
        return None;
    }
    let rbsp = strip_emulation_prevention_bytes(&nalu[1..]);
    let mut br = BitReader::new(&rbsp);

    let profile_idc = br.read_bits(8)?;
    let _constraint_and_reserved = br.read_bits(8)?;
    let _level_idc = br.read_bits(8)?;
    let _sps_id = br.read_ue()?;

    let mut chroma_format_idc = 1u32;
    let mut separate_colour_plane_flag = 0u32;

    if matches!(
        profile_idc,
        100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135
    ) {
        chroma_format_idc = br.read_ue()?;
        if chroma_format_idc == 3 {
            separate_colour_plane_flag = br.read_bit()?;
        }
        let _bit_depth_luma_minus8 = br.read_ue()?;
        let _bit_depth_chroma_minus8 = br.read_ue()?;
        let _qpprime_y_zero_transform_bypass_flag = br.read_bit()?;
        let seq_scaling_matrix_present_flag = br.read_bit()?;
        if seq_scaling_matrix_present_flag == 1 {
            let count = if chroma_format_idc != 3 { 8 } else { 12 };
            for i in 0..count {
                let present = br.read_bit()?;
                if present == 1 {
                    skip_scaling_list(&mut br, if i < 6 { 16 } else { 64 })?;
                }
            }
        }
    }

    let _log2_max_frame_num_minus4 = br.read_ue()?;
    let pic_order_cnt_type = br.read_ue()?;
    match pic_order_cnt_type {
        0 => {
            let _log2_max_pic_order_cnt_lsb_minus4 = br.read_ue()?;
        }
        1 => {
            let _delta_pic_order_always_zero_flag = br.read_bit()?;
            let _offset_for_non_ref_pic = br.read_se()?;
            let _offset_for_top_to_bottom_field = br.read_se()?;
            let num_ref = br.read_ue()?;
            for _ in 0..num_ref {
                let _ = br.read_se()?;
            }
        }
        _ => {}
    }

    let _max_num_ref_frames = br.read_ue()?;
    let _gaps_in_frame_num_value_allowed_flag = br.read_bit()?;
    let pic_width_in_mbs_minus1 = br.read_ue()?;
    let pic_height_in_map_units_minus1 = br.read_ue()?;
    let frame_mbs_only_flag = br.read_bit()?;
    if frame_mbs_only_flag == 0 {
        let _mb_adaptive_frame_field_flag = br.read_bit()?;
    }
    let _direct_8x8_inference_flag = br.read_bit()?;
    let frame_cropping_flag = br.read_bit()?;
    let (crop_left, crop_right, crop_top, crop_bottom) = if frame_cropping_flag == 1 {
        (br.read_ue()?, br.read_ue()?, br.read_ue()?, br.read_ue()?)
    } else {
        (0, 0, 0, 0)
    };

    let (sub_width_c, sub_height_c) = if separate_colour_plane_flag == 1 || chroma_format_idc == 0 {
        (1u32, 1u32)
    } else {
        match chroma_format_idc {
            1 => (2, 2),
            2 => (2, 1),
            3 => (1, 1),
            _ => return None,
        }
    };
    let crop_unit_x = sub_width_c;
    let crop_unit_y = sub_height_c.checked_mul(2u32.checked_sub(frame_mbs_only_flag)?)?;

    let coded_w = pic_width_in_mbs_minus1.checked_add(1)?.checked_mul(16)?;
    let coded_h = (2u32.checked_sub(frame_mbs_only_flag)?)
        .checked_mul(pic_height_in_map_units_minus1.checked_add(1)?)?
        .checked_mul(16)?;
    let crop_w = crop_left.checked_add(crop_right)?.checked_mul(crop_unit_x)?;
    let crop_h = crop_top.checked_add(crop_bottom)?.checked_mul(crop_unit_y)?;

    let width = coded_w.checked_sub(crop_w)?;
    let height = coded_h.checked_sub(crop_h)?;
    if width == 0 || height == 0 {
        return None;
    }
    Some((width, height))
}

fn strip_emulation_prevention_bytes(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut zeros = 0u8;
    for &byte in data {
        if zeros == 2 && byte == 0x03 {
            zeros = 0;
            continue;
        }
        out.push(byte);
        if byte == 0x00 {
            zeros = zeros.saturating_add(1);
        } else {
            zeros = 0;
        }
    }
    out
}

fn skip_scaling_list(br: &mut BitReader<'_>, size: usize) -> Option<()> {
    let mut last_scale = 8i32;
    let mut next_scale = 8i32;
    for _ in 0..size {
        if next_scale != 0 {
            let delta = br.read_se()?;
            next_scale = (last_scale + delta + 256) % 256;
        }
        last_scale = if next_scale == 0 {
            last_scale
        } else {
            next_scale
        };
    }
    Some(())
}

struct BitReader<'a> {
    data: &'a [u8],
    bit_pos: usize,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, bit_pos: 0 }
    }

    fn read_bit(&mut self) -> Option<u32> {
        let byte_idx = self.bit_pos / 8;
        if byte_idx >= self.data.len() {
            return None;
        }
        let bit_idx = 7 - (self.bit_pos % 8);
        self.bit_pos += 1;
        Some(((self.data[byte_idx] >> bit_idx) & 1) as u32)
    }

    fn read_bits(&mut self, count: usize) -> Option<u32> {
        if count > 32 {
            return None;
        }
        let mut val = 0u32;
        for _ in 0..count {
            val = (val << 1) | self.read_bit()?;
        }
        Some(val)
    }

    fn read_ue(&mut self) -> Option<u32> {
        let mut leading_zeros = 0usize;
        while self.read_bit()? == 0 {
            leading_zeros += 1;
            if leading_zeros > 31 {
                return None;
            }
        }
        if leading_zeros == 0 {
            return Some(0);
        }
        let suffix = self.read_bits(leading_zeros)?;
        ((1u32 << leading_zeros) - 1).checked_add(suffix)
    }

    fn read_se(&mut self) -> Option<i32> {
        let code = self.read_ue()?;
        let magnitude = code.div_ceil(2) as i32;
        if code % 2 == 1 {
            Some(magnitude)
        } else {
            Some(-magnitude)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 构造标准 Baseline 4:2:0 编码的 1280x720 SPS NALU（与 libx264 输出等价）。
    fn sample_sps_1280x720() -> Vec<u8> {
        // profile_idc=66 (0x42), constraints=0xE0, level=31 (0x1F)
        // sps_id=0, log2_max_frame_num_minus4=0, poc_type=0, log2_max_poc_lsb_minus4=0
        // max_num_ref_frames=1, gaps=0, pic_width_in_mbs_minus1=79 (80*16=1280)
        // pic_height_in_map_units_minus1=44 (45*16=720), frame_mbs_only=1, direct_8x8=1, crop=0
        let mut bits = Vec::new();
        let push_bits = |b: &mut Vec<u8>, val: u32, n: usize| {
            for i in (0..n).rev() {
                b.push(((val >> i) & 1) as u8);
            }
        };
        let push_ue = |b: &mut Vec<u8>, val: u32| {
            let code = val + 1;
            let len = 32 - code.leading_zeros() as usize;
            for _ in 0..(len - 1) {
                b.push(0);
            }
            for i in (0..len).rev() {
                b.push(((code >> i) & 1) as u8);
            }
        };
        push_bits(&mut bits, 0x42, 8);
        push_bits(&mut bits, 0xE0, 8);
        push_bits(&mut bits, 0x1F, 8);
        push_ue(&mut bits, 0); // sps_id
        push_ue(&mut bits, 0); // log2_max_frame_num_minus4
        push_ue(&mut bits, 0); // poc_type
        push_ue(&mut bits, 0); // log2_max_pic_order_cnt_lsb_minus4
        push_ue(&mut bits, 1); // max_num_ref_frames
        push_bits(&mut bits, 0, 1); // gaps
        push_ue(&mut bits, 79); // 80 MBs = 1280
        push_ue(&mut bits, 44); // 45 MBs = 720
        push_bits(&mut bits, 1, 1); // frame_mbs_only_flag
        push_bits(&mut bits, 1, 1); // direct_8x8_inference_flag
        push_bits(&mut bits, 0, 1); // frame_cropping_flag
        push_bits(&mut bits, 0, 1); // vui_parameters_present_flag
        push_bits(&mut bits, 1, 1); // rbsp_stop_one_bit

        let mut nalu = vec![0x67]; // SPS header
        for chunk in bits.chunks(8) {
            let mut byte = 0u8;
            for (idx, &bit) in chunk.iter().enumerate() {
                byte |= bit << (7 - idx);
            }
            nalu.push(byte);
        }
        nalu
    }

    fn sample_sps_1920x1080() -> Vec<u8> {
        // High profile (100), 120 MBs = 1920, 68 MBs = 1088 with crop_bottom = 4 (4*2=8px -> 1080)
        let mut bits = Vec::new();
        let push_bits = |b: &mut Vec<u8>, val: u32, n: usize| {
            for i in (0..n).rev() {
                b.push(((val >> i) & 1) as u8);
            }
        };
        let push_ue = |b: &mut Vec<u8>, val: u32| {
            let code = val + 1;
            let len = 32 - code.leading_zeros() as usize;
            for _ in 0..(len - 1) {
                b.push(0);
            }
            for i in (0..len).rev() {
                b.push(((code >> i) & 1) as u8);
            }
        };
        push_bits(&mut bits, 100, 8);
        push_bits(&mut bits, 0x00, 8);
        push_bits(&mut bits, 40, 8);
        push_ue(&mut bits, 0); // sps_id
        push_ue(&mut bits, 1); // chroma_format_idc = 4:2:0
        push_ue(&mut bits, 0); // bit_depth_luma_minus8
        push_ue(&mut bits, 0); // bit_depth_chroma_minus8
        push_bits(&mut bits, 0, 1); // qpprime
        push_bits(&mut bits, 0, 1); // seq_scaling_matrix_present_flag
        push_ue(&mut bits, 0); // log2_max_frame_num_minus4
        push_ue(&mut bits, 2); // poc_type = 2
        push_ue(&mut bits, 1); // max_num_ref_frames
        push_bits(&mut bits, 0, 1); // gaps
        push_ue(&mut bits, 119); // 120*16 = 1920
        push_ue(&mut bits, 67); // 68*16 = 1088
        push_bits(&mut bits, 1, 1); // frame_mbs_only_flag
        push_bits(&mut bits, 1, 1); // direct_8x8
        push_bits(&mut bits, 1, 1); // frame_cropping_flag
        push_ue(&mut bits, 0); // left
        push_ue(&mut bits, 0); // right
        push_ue(&mut bits, 0); // top
        push_ue(&mut bits, 4); // bottom (4 * 2 = 8 -> 1080)
        push_bits(&mut bits, 1, 1);

        let mut nalu = vec![0x67];
        for chunk in bits.chunks(8) {
            let mut byte = 0u8;
            for (idx, &bit) in chunk.iter().enumerate() {
                byte |= bit << (7 - idx);
            }
            nalu.push(byte);
        }
        nalu
    }

    fn sample_pps() -> Vec<u8> {
        vec![0x68, 0xCE, 0x3C, 0x80]
    }

    #[test]
    fn parses_sps_dimensions_for_720p_and_cropped_1080p() {
        assert_eq!(
            parse_h264_sps_dimensions(&sample_sps_1280x720()),
            Some((1280, 720))
        );
        assert_eq!(
            parse_h264_sps_dimensions(&sample_sps_1920x1080()),
            Some((1920, 1080))
        );
    }

    #[test]
    fn depacketizes_single_nalu_and_prepends_cached_sps_pps_on_idr() {
        let mut dep = H264RtpDepacketizer::new();
        let sps = sample_sps_1280x720();
        let pps = sample_pps();

        // 发送单独的 SPS 与 PPS（无 VCL 切片，不输出空 AU，但输出 VideoConfig）。
        let out_sps = dep.push_rtp_fields(1, 9000, false, &sps);
        assert!(out_sps.video_config.is_none());
        assert!(out_sps.access_units.is_empty());

        let out_pps = dep.push_rtp_fields(2, 9000, true, &pps);
        let cfg = out_pps.video_config.expect("video config emitted");
        assert_eq!(cfg.width, 1280);
        assert_eq!(cfg.height, 720);
        assert_eq!(cfg.sps, sps);
        assert_eq!(cfg.pps, pps);
        assert!(out_pps.access_units.is_empty());

        // 发送不含带内 SPS/PPS 的单包 IDR（type 5），应自动前置缓存 SPS+PPS！
        let idr = vec![0x65, 0x88, 0x84, 0x21, 0xA0];
        let out_idr = dep.push_rtp_fields(3, 12_000, true, &idr);
        assert!(!out_idr.packet_loss);
        assert_eq!(out_idr.access_units.len(), 1);
        let au = &out_idr.access_units[0];
        assert!(au.keyframe);
        assert_eq!(au.width, 1280);
        assert_eq!(au.height, 720);
        assert_eq!(au.pts_us, 0);

        let mut expected = Vec::new();
        expected.extend_from_slice(&ANNEX_B_START_CODE);
        expected.extend_from_slice(&sps);
        expected.extend_from_slice(&ANNEX_B_START_CODE);
        expected.extend_from_slice(&pps);
        expected.extend_from_slice(&ANNEX_B_START_CODE);
        expected.extend_from_slice(&idr);
        assert_eq!(au.data, expected);

        // 发送普通 P 帧（type 1），不应前置 SPS/PPS，且 PTS 按 90kHz 精确递增。
        let p_slice = vec![0x41, 0x9A, 0x01, 0x02];
        let out_p = dep.push_rtp_fields(4, 15_000, true, &p_slice);
        assert_eq!(out_p.access_units.len(), 1);
        let au_p = &out_p.access_units[0];
        assert!(!au_p.keyframe);
        // (15000 - 12000) / 90000 = 33333 us
        assert_eq!(au_p.pts_us, 33_333);
        assert_eq!(au_p.data, [0x00, 0x00, 0x00, 0x01, 0x41, 0x9A, 0x01, 0x02]);
    }

    #[test]
    fn depacketizes_stap_a_containing_sps_pps_and_idr() {
        let mut dep = H264RtpDepacketizer::new();
        let sps = sample_sps_1280x720();
        let pps = sample_pps();
        let idr = vec![0x65, 0xAA, 0xBB, 0xCC];

        let mut stap_a = vec![0x78]; // F=0, NRI=3, Type=24 (STAP-A)
        for nalu in [&sps, &pps, &idr] {
            stap_a.extend_from_slice(&(nalu.len() as u16).to_be_bytes());
            stap_a.extend_from_slice(nalu);
        }

        let out = dep.push_rtp_fields(10, 90_000, true, &stap_a);
        assert!(out.video_config.is_some());
        assert_eq!(out.access_units.len(), 1);
        let au = &out.access_units[0];
        assert!(au.keyframe);
        // SPS/PPS 已在包内，不应重复前置。
        let mut expected = Vec::new();
        for nalu in [&sps, &pps, &idr] {
            expected.extend_from_slice(&ANNEX_B_START_CODE);
            expected.extend_from_slice(nalu);
        }
        assert_eq!(au.data, expected);
    }

    #[test]
    fn depacketizes_multi_packet_fu_a_and_discards_broken_fu_a_on_loss() {
        let mut dep = H264RtpDepacketizer::new();
        let sps = sample_sps_1280x720();
        let pps = sample_pps();
        let _ = dep.push_rtp_fields(1, 0, false, &sps);
        let _ = dep.push_rtp_fields(2, 0, true, &pps);

        // 完整 3 片 FU-A IDR：indicator = 0x7C (NRI=3, Type=28)，orig_type = 5 -> 重建头 0x65。
        let f1 = vec![0x7C, 0x85, 0x11, 0x22]; // S=1, E=0, type=5
        let f2 = vec![0x7C, 0x05, 0x33, 0x44]; // S=0, E=0, type=5
        let f3 = vec![0x7C, 0x45, 0x55, 0x66]; // S=0, E=1, type=5

        assert!(dep.push_rtp_fields(3, 9000, false, &f1).access_units.is_empty());
        assert!(dep.push_rtp_fields(4, 9000, false, &f2).access_units.is_empty());
        let out = dep.push_rtp_fields(5, 9000, true, &f3);
        assert!(!out.packet_loss);
        assert_eq!(out.access_units.len(), 1);
        let au = &out.access_units[0];
        assert!(au.keyframe);
        assert!(au.data.ends_with(&[0x00, 0x00, 0x00, 0x01, 0x65, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66]));

        // 模拟丢包：发 FU-A 开始包（seq=6），跳过中间包（seq=7），直接收到尾包（seq=8）。
        let p_start = vec![0x5C, 0x81, 0xAA, 0xBB]; // NRI=2, Type=28, S=1, orig=1
        let p_end = vec![0x5C, 0x41, 0xCC, 0xDD]; // E=1
        assert!(dep.push_rtp_fields(6, 12_000, false, &p_start).access_units.is_empty());
        let lost_out = dep.push_rtp_fields(8, 12_000, true, &p_end);
        assert!(lost_out.packet_loss);
        assert_eq!(lost_out.packets_lost_count, 1);
        // 残缺 FU-A 必须被彻底丢弃，绝不吐出半帧垃圾！
        assert!(lost_out.access_units.is_empty());

        // 丢包后的下一帧完整单包应立即恢复正常产出。
        let recover = vec![0x65, 0x99, 0x88];
        let rec_out = dep.push_rtp_fields(9, 15_000, true, &recover);
        assert!(!rec_out.packet_loss);
        assert_eq!(rec_out.access_units.len(), 1);
        assert!(rec_out.access_units[0].keyframe);
    }

    #[test]
    fn unwraps_rtp_timestamp_cleanly_across_u32_wraparound() {
        let mut dep = H264RtpDepacketizer::new();
        let near_max = u32::MAX - 1_500;
        let out1 = dep.push_rtp_fields(1, near_max, true, &[0x41, 0x01]);
        assert_eq!(out1.access_units[0].pts_us, 0);

        let wrapped = near_max.wrapping_add(3_000);
        let out2 = dep.push_rtp_fields(2, wrapped, true, &[0x41, 0x02]);
        // 3000 / 90000 s = 33_333 us
        assert_eq!(out2.access_units[0].pts_us, 33_333);
    }

    #[test]
    fn rejects_oversized_sps_and_pps_without_caching() {
        let mut dep = H264RtpDepacketizer::new();

        let mut big_sps = vec![0x67];
        big_sps.resize(MAX_PARAMETER_SET_BYTES + 1, 0xAB);
        let out_sps = dep.push_rtp_fields(1, 9000, false, &big_sps);
        assert!(out_sps.packet_loss);
        assert!(dep.cached_sps.is_none());
        assert!(dep.current_config().is_none());

        let valid_sps = sample_sps_1280x720();
        let _ = dep.push_rtp_fields(2, 12_000, false, &valid_sps);
        let mut big_pps = vec![0x68];
        big_pps.resize(MAX_PARAMETER_SET_BYTES + 1, 0xCD);
        let out_pps = dep.push_rtp_fields(3, 12_000, true, &big_pps);
        assert!(out_pps.packet_loss);
        assert!(out_pps.video_config.is_none());
        assert!(dep.cached_pps.is_none());
        assert!(dep.current_config().is_none());
        assert!(out_pps.access_units.is_empty());
    }

    #[test]
    fn corrupts_and_drops_au_exceeding_max_nalu_count() {
        let mut dep = H264RtpDepacketizer::new();
        let mut seq = 1u16;
        for _ in 0..MAX_AU_NALUS {
            let out = dep.push_rtp_fields(seq, 9000, false, &[0x41, 0x01, 0x02]);
            assert!(!out.packet_loss);
            seq = seq.wrapping_add(1);
        }
        // 第 257 个 NALU 超出上限，应清空缓冲、标记丢包并丢弃整个 AU。
        let overflow = dep.push_rtp_fields(seq, 9000, true, &[0x41, 0x03, 0x04]);
        assert!(overflow.packet_loss);
        assert!(overflow.access_units.is_empty());
        assert_eq!(dep.au_total_bytes, 0);
        assert!(dep.au_nalus.is_empty());

        // 下一个正常 AU 应可恢复输出。
        let recover = dep.push_rtp_fields(seq.wrapping_add(1), 12_000, true, &[0x65, 0xAA]);
        assert!(!recover.packet_loss);
        assert_eq!(recover.access_units.len(), 1);
    }

    #[test]
    fn corrupts_and_drops_au_exceeding_8mib_total_bytes() {
        let mut dep = H264RtpDepacketizer::new();
        let mut nalu = vec![0x41];
        nalu.resize(3 * 1024 * 1024, 0x55);

        let out1 = dep.push_rtp_fields(1, 9000, false, &nalu);
        assert!(!out1.packet_loss);
        let out2 = dep.push_rtp_fields(2, 9000, false, &nalu);
        assert!(!out2.packet_loss);
        // 第 3 个 3 MiB NALU 使 AU 总长超过 8 MiB。
        let out3 = dep.push_rtp_fields(3, 9000, true, &nalu);
        assert!(out3.packet_loss);
        assert!(out3.access_units.is_empty());
        assert_eq!(dep.au_total_bytes, 0);
        assert!(dep.au_nalus.is_empty());

        let recover = dep.push_rtp_fields(4, 12_000, true, &[0x65, 0x11, 0x22]);
        assert!(!recover.packet_loss);
        assert_eq!(recover.access_units.len(), 1);
    }

    #[test]
    fn corrupts_and_clears_fu_a_exceeding_4mib_single_nalu_cap() {
        let mut dep = H264RtpDepacketizer::new();
        // 每片携带 1 MiB 有效载荷，5 片合计 > 4 MiB。
        let chunk_len = 1024 * 1024;
        let mut start = vec![0x7C, 0x85]; // S=1, E=0, orig_type=5
        start.resize(2 + chunk_len, 0x11);
        assert!(!dep.push_rtp_fields(1, 9000, false, &start).packet_loss);

        let mut mid = vec![0x7C, 0x05]; // S=0, E=0
        mid.resize(2 + chunk_len, 0x22);
        assert!(!dep.push_rtp_fields(2, 9000, false, &mid).packet_loss);
        assert!(!dep.push_rtp_fields(3, 9000, false, &mid).packet_loss);
        // 第 4 片时 reconstructed header(1B) + 4 MiB > MAX_SINGLE_NALU_BYTES (4 MiB)
        let overflow = dep.push_rtp_fields(4, 9000, false, &mid);
        assert!(overflow.packet_loss);
        assert!(dep.fu_buf.is_empty());
        assert!(!dep.in_fu);
        assert_eq!(dep.au_total_bytes, 0);

        let end = vec![0x7C, 0x45, 0x33]; // S=0, E=1
        let tail = dep.push_rtp_fields(5, 9000, true, &end);
        assert!(tail.packet_loss);
        assert!(tail.access_units.is_empty());

        // 单包超过 4 MiB 的 Single NALU 同样必须拒绝。
        let mut huge_single = vec![0x65];
        huge_single.resize(MAX_SINGLE_NALU_BYTES + 1, 0xEE);
        let single_out = dep.push_rtp_fields(6, 12_000, true, &huge_single);
        assert!(single_out.packet_loss);
        assert!(single_out.access_units.is_empty());
    }
}
