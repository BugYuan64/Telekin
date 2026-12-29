//! RTP 包序列号重排窗口（Reordering Jitter Buffer）。
//!
//! WebRTC 默认的 `NackGenerator` 会重传丢失的 RTP 包，但 `read_rtp()` 返回的流并不保证按序列号有序：
//! 若后续包先到就直接喂给 `H264RtpDepacketizer`，解包器会立刻判定丢包并毁掉当前 AU；等 NACK 重传包在
//! 几十毫秒后到达时，解包器又把它当作“严重滞后旧包”丢弃，导致重传完全失效、每次丢包都触发 PLI 风暴。
//!
//! 本模块在解包器前维护一个基于 32 位扩展序列号的乱序小窗口（默认 70ms）：
//! - 按扩展序列号排序缓存乱序到达的包，按序吐出连续区间；
//! - 遇到缺号时最多等待 `reorder_window`（覆盖一次 NACK 往返），等待期间不向下游误报丢包；
//! - 超时仍未等到缺号包才跳过空洞输出后续包，让解包器在真实丢包时准确感知序号断层并触发恢复；
//! - 超出窗口后才到达的迟到重传包直接丢弃（此时解码端已跳过该空洞，回填旧包反而会污染参考链）。

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use webrtc::rtp::packet::Packet as RtpPacket;

/// 默认 RTP 重排等待窗口（70ms，略大于典型 TURN RTT 60ms，覆盖一次 NACK 重传往返）。
pub const DEFAULT_REORDER_WINDOW: Duration = Duration::from_millis(70);

/// 重排缓冲最大驻留包数上限（防止对端异常突发或序号大幅跳跃撑爆内存）。
pub const MAX_REORDER_PACKETS: usize = 512;

/// 窗口统计快照。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReorderStats {
    /// 因窗口超时真正确认丢失而跳过的包数（供 PLI/遥测参考）。
    pub timed_out_missing: u64,
    /// 窗口内成功补齐的重传包数（NACK 生效指标）。
    pub recovered_by_reorder: u64,
    /// 因迟到超出窗口或重复而丢弃的包数。
    pub discarded_late_or_dup: u64,
}

/// 单次 push 或超时 tick 产生的按序包批次。
#[derive(Debug, Default)]
pub struct ReorderBatch {
    /// 按序列号严格递增（模 2^16）排列的 RTP 包。
    pub packets: Vec<RtpPacket>,
    /// 本批次因超时跳过空洞而新确认丢失的包数。
    pub timed_out_missing: u64,
}

#[derive(Debug)]
struct PendingPacket {
    arrived_at: Instant,
    packet: RtpPacket,
}

/// 基于 RTP 16 位序列号防回绕扩展的乱序重排窗口。
#[derive(Debug)]
pub struct RtpReorderBuffer {
    window: Duration,
    max_packets: usize,
    /// 下一个期望输出的扩展序列号；`None` 表示尚未收到任何包。
    next_expected: Option<u32>,
    /// 最近一个见过的较大扩展序列号，用于将 16 位序号映射到 32 位扩展域。
    highest_ext_seq: Option<u32>,
    buffer: BTreeMap<u32, PendingPacket>,
    stats: ReorderStats,
}

impl RtpReorderBuffer {
    /// 使用指定重排窗口与容量上限创建实例。
    pub fn new(window: Duration, max_packets: usize) -> Self {
        Self {
            window,
            max_packets: max_packets.max(16),
            next_expected: None,
            highest_ext_seq: None,
            buffer: BTreeMap::new(),
            stats: ReorderStats::default(),
        }
    }

    /// 返回当前累计统计。
    pub fn stats(&self) -> ReorderStats {
        self.stats
    }

    /// 当前缓存中等待排队的包数。
    pub fn buffered_len(&self) -> usize {
        self.buffer.len()
    }

    /// 重置缓冲与序号状态（ICE Restart / 新 SSRC 切换时调用）。
    pub fn reset(&mut self) {
        self.next_expected = None;
        self.highest_ext_seq = None;
        self.buffer.clear();
    }

    /// 将 16 位 RTP 序列号扩展为 32 位单调坐标（允许少量乱序与窗口内回绕）。
    fn extend_seq(&self, seq: u16) -> u32 {
        let Some(highest) = self.highest_ext_seq else {
            return u32::from(seq);
        };
        let base = highest & !0xFFFF;
        let candidate = base | u32::from(seq);
        // 选择距离 highest 最近的圈数分支，避免正负半圈边界抖动。
        let diff_forward = candidate.wrapping_sub(highest) as i32;
        if diff_forward > 0x4000 {
            candidate.wrapping_sub(0x10000)
        } else if diff_forward < -0x4000 {
            candidate.wrapping_add(0x10000)
        } else {
            candidate
        }
    }

    /// 推入一个到达的 RTP 包，返回当前即可按序交付的包（遇到空洞且未超时则暂存）。
    pub fn push(&mut self, packet: RtpPacket, now: Instant) -> ReorderBatch {
        let seq16 = packet.header.sequence_number;
        let ext_seq = self.extend_seq(seq16);
        match self.highest_ext_seq {
            None => self.highest_ext_seq = Some(ext_seq),
            Some(highest) if (ext_seq as i64 - highest as i64) > 0 => {
                self.highest_ext_seq = Some(ext_seq);
            }
            _ => {}
        }

        if let Some(next) = self.next_expected
            && (ext_seq as i64 - next as i64) < 0
        {
            // 早于 next_expected 的包：若仍在最近窗口中（可能刚被超时跳过但重传晚到几毫秒）直接丢弃，
            // 绝不插回已交付序列中，保护解包器连续性。
            self.stats.discarded_late_or_dup += 1;
            return ReorderBatch::default();
        }

        let had_hole_at_head = self.next_expected.is_some_and(|next| {
            !self.buffer.contains_key(&next) && self.buffer.keys().next().is_some_and(|&k| k > next)
        });
        self.buffer.entry(ext_seq).or_insert(PendingPacket {
            arrived_at: now,
            packet,
        });
        if had_hole_at_head
            && let Some(next) = self.next_expected
            && ext_seq == next
        {
            self.stats.recovered_by_reorder += 1;
        }

        let mut batch = self.drain_contiguous();
        self.enforce_capacity(now, &mut batch);
        batch
    }

    /// 定时推进：当最早的未填补空洞超过 `reorder_window` 时，跳过缺号并吐出后续按序包。
    pub fn poll_expired(&mut self, now: Instant) -> ReorderBatch {
        let mut batch = self.drain_contiguous();
        if batch.packets.is_empty()
            && let Some(&first_buffered_ext) = self.buffer.keys().next()
            && let Some(next) = self.next_expected
            && first_buffered_ext > next
        {
            let oldest_arrival = self
                .buffer
                .values()
                .map(|p| p.arrived_at)
                .min()
                .unwrap_or(now);
            if now.saturating_duration_since(oldest_arrival) >= self.window {
                self.skip_holes_to(first_buffered_ext, &mut batch);
                let next_batch = self.drain_contiguous();
                batch.packets.extend(next_batch.packets);
                batch.timed_out_missing += next_batch.timed_out_missing;
            }
        }
        self.enforce_capacity(now, &mut batch);
        batch
    }

    fn skip_holes_to(&mut self, target_ext: u32, batch: &mut ReorderBatch) {
        if let Some(next) = self.next_expected
            && target_ext > next
        {
            let missing = (target_ext - next) as u64;
            self.stats.timed_out_missing += missing;
            batch.timed_out_missing += missing;
        }
        self.next_expected = Some(target_ext);
    }

    fn drain_contiguous(&mut self) -> ReorderBatch {
        let mut batch = ReorderBatch::default();
        loop {
            let key = match self.next_expected {
                None => {
                    let Some((&first, _)) = self.buffer.iter().next() else {
                        break;
                    };
                    first
                }
                Some(next) => {
                    if self.buffer.contains_key(&next) {
                        next
                    } else {
                        break;
                    }
                }
            };
            if let Some(entry) = self.buffer.remove(&key) {
                self.next_expected = Some(key.wrapping_add(1));
                batch.packets.push(entry.packet);
            } else {
                break;
            }
        }
        batch
    }

    fn enforce_capacity(&mut self, now: Instant, batch: &mut ReorderBatch) {
        // 若驻留包数超过上限且队首前方存在空洞，立即跳过最早空洞推进，避免无限积压。
        while self.buffer.len() > self.max_packets {
            let Some(&min_key) = self.buffer.keys().next() else {
                break;
            };
            if let Some(next) = self.next_expected {
                if next == min_key {
                    // 连续部分刚才没被吐出只可能是循环未推进；尝试再 drain 一次。
                    let extra = self.drain_contiguous();
                    if extra.packets.is_empty() {
                        break;
                    }
                    batch.packets.extend(extra.packets);
                    continue;
                } else {
                    self.skip_holes_to(min_key, batch);
                    let extra = self.drain_contiguous();
                    batch.packets.extend(extra.packets);
                    continue;
                }
            } else {
                self.skip_holes_to(min_key, batch);
            }
        }
        let _ = now;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use webrtc::rtp::header::Header;

    fn pkt(seq: u16) -> RtpPacket {
        RtpPacket {
            header: Header {
                sequence_number: seq,
                timestamp: u32::from(seq) * 3000,
                marker: true,
                ..Default::default()
            },
            payload: vec![0x65, seq as u8].into(),
        }
    }

    #[test]
    fn in_order_packets_pass_immediately_without_latency() {
        let mut rb = RtpReorderBuffer::new(Duration::from_millis(70), 512);
        let t0 = Instant::now();
        for seq in 10u16..20u16 {
            let out = rb.push(pkt(seq), t0);
            assert_eq!(out.packets.len(), 1);
            assert_eq!(out.packets[0].header.sequence_number, seq);
            assert_eq!(out.timed_out_missing, 0);
        }
        assert_eq!(rb.stats().timed_out_missing, 0);
    }

    #[test]
    fn out_of_order_packet_is_held_until_gap_filled_by_retransmission() {
        let mut rb = RtpReorderBuffer::new(Duration::from_millis(70), 512);
        let t0 = Instant::now();
        assert_eq!(rb.push(pkt(100), t0).packets.len(), 1);

        // seq 101 丢失，102 先到：102 必须暂存在重排窗内，不立即下发。
        let held = rb.push(pkt(102), t0 + Duration::from_millis(5));
        assert!(held.packets.is_empty());
        // 窗口尚未超时时 tick 也不应吐出 102。
        let early_tick = rb.poll_expired(t0 + Duration::from_millis(50));
        assert!(early_tick.packets.is_empty());
        assert_eq!(early_tick.timed_out_missing, 0);

        // NACK 重传 seq 101 在 40ms 后到达：应按 101 -> 102 顺序吐出，且 missing=0。
        let recovered = rb.push(pkt(101), t0 + Duration::from_millis(45));
        assert_eq!(
            recovered.packets.iter().map(|p| p.header.sequence_number).collect::<Vec<_>>(),
            vec![101, 102]
        );
        assert_eq!(recovered.timed_out_missing, 0);
        assert_eq!(rb.stats().recovered_by_reorder, 1);
    }

    #[test]
    fn unrecovered_gap_times_out_then_late_retransmission_is_discarded() {
        let mut rb = RtpReorderBuffer::new(Duration::from_millis(70), 512);
        let t0 = Instant::now();
        rb.push(pkt(200), t0);
        let held = rb.push(pkt(202), t0 + Duration::from_millis(5));
        assert!(held.packets.is_empty());

        // 超窗后：跳过 201 并交付 202，同时报告 missing=1。
        let expired = rb.poll_expired(t0 + Duration::from_millis(75));
        assert_eq!(expired.packets.len(), 1);
        assert_eq!(expired.packets[0].header.sequence_number, 202);
        assert_eq!(expired.timed_out_missing, 1);

        // 迟到过久的重传 201 到来：直接丢弃，不污染后续序列。
        let late = rb.push(pkt(201), t0 + Duration::from_millis(90));
        assert!(late.packets.is_empty());
        assert_eq!(rb.stats().discarded_late_or_dup, 1);

        // 后续 203 正常交付。
        let next = rb.push(pkt(203), t0 + Duration::from_millis(100));
        assert_eq!(next.packets.len(), 1);
        assert_eq!(next.packets[0].header.sequence_number, 203);
    }

    #[test]
    fn sequence_wraparound_is_handled() {
        let mut rb = RtpReorderBuffer::new(Duration::from_millis(70), 512);
        let t0 = Instant::now();
        rb.push(pkt(65534), t0);
        rb.push(pkt(65535), t0);
        // 乱序先到 1（跨回绕），再补齐 0。
        let held = rb.push(pkt(1), t0 + Duration::from_millis(5));
        assert!(held.packets.is_empty());
        let out = rb.push(pkt(0), t0 + Duration::from_millis(15));
        assert_eq!(
            out.packets.iter().map(|p| p.header.sequence_number).collect::<Vec<_>>(),
            vec![0, 1]
        );
        let after = rb.push(pkt(2), t0 + Duration::from_millis(20));
        assert_eq!(after.packets[0].header.sequence_number, 2);
    }

    #[test]
    fn capacity_overflow_skips_earliest_gap() {
        let mut rb = RtpReorderBuffer::new(Duration::from_secs(5), 16);
        let t0 = Instant::now();
        rb.push(pkt(1), t0);
        // 从 3 起灌入 20 个包（缺 2），超过 max_packets 时必须跳过 2 吐出积压包。
        let mut last_out = Vec::new();
        for seq in 3u16..23u16 {
            let b = rb.push(pkt(seq), t0);
            last_out.extend(b.packets.into_iter().map(|p| p.header.sequence_number));
        }
        assert!(rb.buffered_len() <= 16);
        assert_eq!(last_out[0], 3);
        assert_eq!(last_out.last().copied(), Some(22));
    }
}
