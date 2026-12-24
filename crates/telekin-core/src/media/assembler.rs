//! 高精度视频裸流二进制分片重组器（Android 控制端高级媒体通道）。
//!
//! 职责：
//! - 复用 `telekin_protocol::decode_media_chunk` 解析 24 字节小端帧头；
//! - 维护有限在途帧槽位（`MAX_PENDING_FRAMES = 6`）、单帧分片上限（`MAX_CHUNKS_PER_FRAME = 2048`）、普通帧 150ms / 关键帧 2500ms 空闲超时与 16 MiB 总内存预算（含元数据固定开销）；
//! - 淘汰时优先驱逐最旧的非关键帧以保护关键帧完整重组；
//! - 支持乱序分片拼接、重复分片去重、帧头一致性校验与 uint32 帧号回绕安全比较。

use std::collections::HashMap;
use std::time::{Duration, Instant};

use telekin_protocol::{
    ChromaSubsampling, ColorDepth, MediaChunkHeader, decode_media_chunk,
};

use crate::types::VideoAccessUnit;

/// 同时允许缓冲的最大在途不完整帧数（与协议分片发送端约定对齐）。
pub const MAX_PENDING_FRAMES: usize = 6;

/// 单个不完整帧允许的最大分片数上限，避免超大 `chunk_count` 触发巨额哈希表预分配。
pub const MAX_CHUNKS_PER_FRAME: u16 = 2048;

/// 单个在途帧条目固定内存开销估算（字节）。
pub const FRAME_OVERHEAD_BYTES: usize = 128;

/// 单个在途分片条目固定内存开销估算（字节）。
pub const CHUNK_OVERHEAD_BYTES: usize = 64;

/// 单个不完整帧的空闲超时（150 毫秒，按最后一次分片进展刷新）。
pub const PENDING_FRAME_TIMEOUT: Duration = Duration::from_millis(150);

/// 关键帧分片多、弱网/慢启动耗时更长，使用独立空闲超时避免整帧被误删。
pub const PENDING_KEYFRAME_TIMEOUT: Duration = Duration::from_millis(2500);

/// 全部在途分片允许占用的总字节预算上限（16 MiB）。
pub const MAX_PENDING_MEDIA_BYTES: usize = 16 * 1024 * 1024;

/// 重组完成的二进制媒体帧（携带 `VideoAccessUnit` 与高精度色彩元数据）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssembledFrame {
    pub frame_id: u32,
    pub chroma: ChromaSubsampling,
    pub color_depth: ColorDepth,
    pub au: VideoAccessUnit,
}

struct PendingFrame {
    last_activity_at: Instant,
    header: MediaChunkHeader,
    chunks: HashMap<u16, Vec<u8>>,
    /// 计入 8 MiB 预算的总字节数（含 `FRAME_OVERHEAD_BYTES` 与各片 `CHUNK_OVERHEAD_BYTES`）。
    byte_length: usize,
    /// 已收到的实际负载字节长度（用于完整帧拼接容量预分配）。
    payload_bytes: usize,
}

fn headers_match(a: &MediaChunkHeader, b: &MediaChunkHeader) -> bool {
    a.chunk_count == b.chunk_count
        && a.timestamp_us == b.timestamp_us
        && a.codec == b.codec
        && a.keyframe == b.keyframe
        && a.chroma == b.chroma
        && a.color_depth == b.color_depth
        && a.width == b.width
        && a.height == b.height
}

/// 缓存有限数量在途分片帧并按序重组完整编码帧。
#[derive(Default)]
pub struct MediaFrameAssembler {
    pending_frames: HashMap<u32, PendingFrame>,
    total_pending_bytes: usize,
    latest_completed_frame_id: Option<u32>,
    dropped_frames: u64,
}

impl MediaFrameAssembler {
    /// 创建空的媒体分片重组器。
    pub fn new() -> Self {
        Self::default()
    }

    /// 推送来自 `media_raw` 或 `media_key` 通道的单个二进制分片包；仅在整帧凑齐时返回完整帧。
    pub fn push_chunk(&mut self, packet: &[u8]) -> Option<AssembledFrame> {
        self.push_chunk_at(packet, Instant::now())
    }

    /// 指定当前时刻推送分片（便于确定性测试超时淘汰行为）。
    pub fn push_chunk_at(&mut self, packet: &[u8], now: Instant) -> Option<AssembledFrame> {
        let expired: Vec<u32> = self
            .pending_frames
            .iter()
            .filter_map(|(&id, entry)| {
                let timeout = if entry.header.keyframe {
                    PENDING_KEYFRAME_TIMEOUT
                } else {
                    PENDING_FRAME_TIMEOUT
                };
                now.saturating_duration_since(entry.last_activity_at)
                    .gt(&timeout)
                    .then_some(id)
            })
            .collect();
        for id in expired {
            self.remove_pending_frame(id);
            self.dropped_frames = self.dropped_frames.saturating_add(1);
        }

        let (header, payload) = decode_media_chunk(packet)?;
        if header.chunk_count == 0 || header.chunk_count > MAX_CHUNKS_PER_FRAME {
            return None;
        }
        if self.is_stale(header.frame_id) {
            self.dropped_frames = self.dropped_frames.saturating_add(1);
            return None;
        }
        // 关键帧尚未重组完成时，后续 P 帧依赖链不完整，先丢弃并等待关键帧补齐。
        if !header.keyframe && self.has_older_pending_keyframe(header.frame_id) {
            self.dropped_frames = self.dropped_frames.saturating_add(1);
            return None;
        }
        if header.chunk_count == 1 {
            return Some(self.complete_frame(header, payload.to_vec()));
        }

        let chunk_budget_bytes = CHUNK_OVERHEAD_BYTES.saturating_add(payload.len());
        let new_frame_budget_bytes = FRAME_OVERHEAD_BYTES.saturating_add(chunk_budget_bytes);
        if new_frame_budget_bytes > MAX_PENDING_MEDIA_BYTES {
            return None;
        }

        if let Some(existing) = self.pending_frames.get(&header.frame_id)
            && (!headers_match(&existing.header, &header)
                || existing.chunks.contains_key(&header.chunk_index))
        {
            return None;
        }

        let required_delta = if self.pending_frames.contains_key(&header.frame_id) {
            chunk_budget_bytes
        } else {
            new_frame_budget_bytes
        };

        while self.total_pending_bytes.saturating_add(required_delta) > MAX_PENDING_MEDIA_BYTES {
            let Some(evicted) = self.evict_frame_with_keyframe_priority(Some(header.frame_id))
            else {
                break;
            };
            if evicted == header.frame_id {
                break;
            }
        }

        if !self.pending_frames.contains_key(&header.frame_id) {
            if self.pending_frames.len() >= MAX_PENDING_FRAMES {
                let evicted = self.evict_frame_with_keyframe_priority(None);
                // 若当前槽位满且全是关键帧而新来的是非关键帧，则丢弃新来的非关键帧以保护在途关键帧。
                if !header.keyframe
                    && evicted.is_none()
                    && self.pending_frames.len() >= MAX_PENDING_FRAMES
                {
                    return None;
                }
            }
            if self.pending_frames.len() >= MAX_PENDING_FRAMES {
                self.evict_oldest_any();
            }
            // 若在驱逐后新帧 + 首片总预算仍超上限，拒绝分配槽位以严守 8 MiB 上限。
            if self
                .total_pending_bytes
                .saturating_add(new_frame_budget_bytes)
                > MAX_PENDING_MEDIA_BYTES
            {
                return None;
            }
            self.pending_frames.insert(
                header.frame_id,
                PendingFrame {
                    last_activity_at: now,
                    header,
                    chunks: HashMap::with_capacity(usize::from(header.chunk_count)),
                    byte_length: FRAME_OVERHEAD_BYTES,
                    payload_bytes: 0,
                },
            );
            self.total_pending_bytes = self
                .total_pending_bytes
                .saturating_add(FRAME_OVERHEAD_BYTES);
        } else if self.total_pending_bytes.saturating_add(chunk_budget_bytes)
            > MAX_PENDING_MEDIA_BYTES
        {
            // 若单帧总预算在驱逐所有其他帧后仍超上限，放弃该帧以严守 8 MiB 上限。
            self.remove_pending_frame(header.frame_id);
            return None;
        }

        let pending = self.pending_frames.get_mut(&header.frame_id)?;
        pending.chunks.insert(header.chunk_index, payload.to_vec());
        pending.last_activity_at = now;
        pending.byte_length = pending.byte_length.saturating_add(chunk_budget_bytes);
        pending.payload_bytes = pending.payload_bytes.saturating_add(payload.len());
        self.total_pending_bytes = self
            .total_pending_bytes
            .saturating_add(chunk_budget_bytes);

        if pending.chunks.len() != usize::from(header.chunk_count) {
            return None;
        }

        let total_len = pending.payload_bytes;
        let mut data = Vec::with_capacity(total_len);
        for idx in 0..header.chunk_count {
            if let Some(part) = pending.chunks.get(&idx) {
                data.extend_from_slice(part);
            }
        }
        Some(self.complete_frame(header, data))
    }

    /// 返回当前在途不完整帧数量。
    pub fn pending_frame_count(&self) -> usize {
        self.pending_frames.len()
    }

    /// 返回当前在途分片占用的总字节数。
    pub fn pending_bytes(&self) -> usize {
        self.total_pending_bytes
    }

    /// 返回累计丢弃/超时/失序帧数量，供上层触发关键帧请求。
    pub fn dropped_frames(&self) -> u64 {
        self.dropped_frames
    }

    /// 清空全部在途分片缓存与已完成帧游标。
    pub fn reset(&mut self) {
        self.pending_frames.clear();
        self.total_pending_bytes = 0;
        self.latest_completed_frame_id = None;
        self.dropped_frames = 0;
    }

    fn has_older_pending_keyframe(&self, frame_id: u32) -> bool {
        self.pending_frames.values().any(|entry| {
            entry.header.keyframe
                && (frame_id.wrapping_sub(entry.header.frame_id) as i32) > 0
        })
    }

    /// 关键帧优先淘汰策略：优先淘汰最早的非关键帧，仅在无非关键帧时才淘汰最早的关键帧。
    fn evict_frame_with_keyframe_priority(&mut self, protect_id: Option<u32>) -> Option<u32> {
        let oldest_non_keyframe = self.find_oldest_matching(|id, entry| {
            !entry.header.keyframe && Some(id) != protect_id
        });
        if let Some(id) = oldest_non_keyframe {
            self.remove_pending_frame(id);
            self.dropped_frames = self.dropped_frames.saturating_add(1);
            return Some(id);
        }
        let oldest_other = self.find_oldest_matching(|id, _| Some(id) != protect_id);
        if let Some(id) = oldest_other {
            self.remove_pending_frame(id);
            self.dropped_frames = self.dropped_frames.saturating_add(1);
            return Some(id);
        }
        self.evict_oldest_any()
    }

    fn evict_oldest_any(&mut self) -> Option<u32> {
        let oldest = self.find_oldest_matching(|_, _| true)?;
        self.remove_pending_frame(oldest);
        Some(oldest)
    }

    fn find_oldest_matching<F>(&self, predicate: F) -> Option<u32>
    where
        F: Fn(u32, &PendingFrame) -> bool,
    {
        let mut oldest: Option<u32> = None;
        for (&frame_id, entry) in &self.pending_frames {
            if !predicate(frame_id, entry) {
                continue;
            }
            if oldest.is_none_or(|cur| (frame_id.wrapping_sub(cur) as i32) < 0) {
                oldest = Some(frame_id);
            }
        }
        oldest
    }

    fn remove_pending_frame(&mut self, frame_id: u32) {
        if let Some(pending) = self.pending_frames.remove(&frame_id) {
            self.total_pending_bytes = self.total_pending_bytes.saturating_sub(pending.byte_length);
        }
    }

    fn is_stale(&self, frame_id: u32) -> bool {
        self.latest_completed_frame_id
            .is_some_and(|latest| (latest.wrapping_sub(frame_id) as i32) >= 0)
    }

    fn complete_frame(&mut self, header: MediaChunkHeader, data: Vec<u8>) -> AssembledFrame {
        self.remove_pending_frame(header.frame_id);
        if self
            .latest_completed_frame_id
            .is_none_or(|latest| (header.frame_id.wrapping_sub(latest) as i32) > 0)
        {
            self.latest_completed_frame_id = Some(header.frame_id);
            let stale_ids: Vec<u32> = self
                .pending_frames
                .keys()
                .copied()
                .filter(|&id| self.is_stale(id))
                .collect();
            for id in stale_ids {
                self.remove_pending_frame(id);
            }
        }

        AssembledFrame {
            frame_id: header.frame_id,
            chroma: header.chroma,
            color_depth: header.color_depth,
            au: VideoAccessUnit {
                data,
                pts_us: header.timestamp_us,
                keyframe: header.keyframe,
                codec: header.codec,
                width: u32::from(header.width),
                height: u32::from(header.height),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use telekin_protocol::{VideoCodec, encode_media_frame_chunks};

    use super::*;

    #[test]
    fn reassembles_out_of_order_chunks_and_deduplicates_duplicates() {
        let mut assembler = MediaFrameAssembler::new();
        let payload: Vec<u8> = (0..35_000usize).map(|i| (i % 251) as u8).collect();
        let chunks = encode_media_frame_chunks(
            VideoCodec::H265,
            true,
            ChromaSubsampling::Yuv444,
            ColorDepth::Bit10Hdr10,
            10,
            555_000,
            1920,
            1080,
            &payload,
            14_000,
        )
        .unwrap();
        assert_eq!(chunks.len(), 3);

        let t0 = Instant::now();
        assert!(assembler.push_chunk_at(&chunks[2], t0).is_none());
        // 重复分片必须忽略，不重复计入字节预算。
        let bytes_after_first = assembler.pending_bytes();
        assert!(assembler.push_chunk_at(&chunks[2], t0).is_none());
        assert_eq!(assembler.pending_bytes(), bytes_after_first);

        assert!(assembler.push_chunk_at(&chunks[0], t0).is_none());
        let frame = assembler
            .push_chunk_at(&chunks[1], t0)
            .expect("frame completes on final missing chunk");

        assert_eq!(frame.frame_id, 10);
        assert_eq!(frame.chroma, ChromaSubsampling::Yuv444);
        assert_eq!(frame.color_depth, ColorDepth::Bit10Hdr10);
        assert!(frame.au.keyframe);
        assert_eq!(frame.au.codec, VideoCodec::H265);
        assert_eq!(frame.au.width, 1920);
        assert_eq!(frame.au.height, 1080);
        assert_eq!(frame.au.pts_us, 555_000);
        assert_eq!(frame.au.data, payload);
        assert_eq!(assembler.pending_frame_count(), 0);
        assert_eq!(assembler.pending_bytes(), 0);
    }

    #[test]
    fn evicts_timed_out_pending_frames_after_150ms() {
        let mut assembler = MediaFrameAssembler::new();
        let chunks = encode_media_frame_chunks(
            VideoCodec::H264,
            false,
            ChromaSubsampling::Yuv420,
            ColorDepth::Bit8,
            1,
            1000,
            1280,
            720,
            &vec![0xAA; 20_000],
            10_000,
        )
        .unwrap();
        let t0 = Instant::now();
        assert!(assembler.push_chunk_at(&chunks[0], t0).is_none());
        assert_eq!(assembler.pending_frame_count(), 1);

        // 151ms 后收到第 2 片：原第 1 片已超时淘汰，不应拼出不完整帧。
        let t1 = t0 + Duration::from_millis(151);
        assert!(assembler.push_chunk_at(&chunks[1], t1).is_none());
        assert_eq!(assembler.pending_frame_count(), 1);
        assert_eq!(
            assembler.pending_bytes(),
            FRAME_OVERHEAD_BYTES + CHUNK_OVERHEAD_BYTES + 10_000
        );
    }

    #[test]
    fn protects_keyframe_when_evicting_for_max_pending_frames() {
        let mut assembler = MediaFrameAssembler::new();
        let t0 = Instant::now();

        // 关键帧 7（未收齐）+ 普通帧 1..=6（未收齐），超出 MAX_PENDING_FRAMES = 6 触发淘汰。
        // 普通帧 id 小于在途关键帧，不会触发关键帧屏障丢弃。
        let key_chunks = encode_media_frame_chunks(
            VideoCodec::H264,
            true,
            ChromaSubsampling::Yuv420,
            ColorDepth::Bit8,
            7,
            7000,
            1280,
            720,
            &vec![1u8; 20_000],
            10_000,
        )
        .unwrap();
        assert!(assembler.push_chunk_at(&key_chunks[0], t0).is_none());

        for fid in 1..=6 {
            let p_chunks = encode_media_frame_chunks(
                VideoCodec::H264,
                false,
                ChromaSubsampling::Yuv420,
                ColorDepth::Bit8,
                fid,
                u64::from(fid) * 1000,
                1280,
                720,
                &vec![fid as u8; 20_000],
                10_000,
            )
            .unwrap();
            assert!(assembler.push_chunk_at(&p_chunks[0], t0).is_none());
        }

        // 触发淘汰后，最早被淘汰的应是非关键帧 1，而关键帧 7 仍被保留且可成功凑齐。
        assert_eq!(assembler.pending_frame_count(), MAX_PENDING_FRAMES);
        let key_done = assembler
            .push_chunk_at(&key_chunks[1], t0)
            .expect("keyframe must survive non-keyframe eviction");
        assert!(key_done.au.keyframe);
        assert_eq!(key_done.au.data.len(), 20_000);
    }

    #[test]
    fn enforces_pending_byte_budget() {
        let mut assembler = MediaFrameAssembler::new();
        let t0 = Instant::now();
        // 每片 3 MiB，构造多帧 2 分片包测试总预算上限。
        let big = vec![0x55; 6 * 1024 * 1024];
        for fid in 1..=4 {
            let chunks = encode_media_frame_chunks(
                VideoCodec::H264,
                false,
                ChromaSubsampling::Yuv420,
                ColorDepth::Bit8,
                fid,
                u64::from(fid) * 1000,
                1920,
                1080,
                &big,
                3 * 1024 * 1024,
            )
            .unwrap();
            let _ = assembler.push_chunk_at(&chunks[0], t0);
            assert!(assembler.pending_bytes() <= MAX_PENDING_MEDIA_BYTES);
        }
    }

    #[test]
    fn rejects_frames_exceeding_max_chunks_per_frame() {
        let mut assembler = MediaFrameAssembler::new();
        let t0 = Instant::now();
        let mut chunks = encode_media_frame_chunks(
            VideoCodec::H265,
            true,
            ChromaSubsampling::Yuv420,
            ColorDepth::Bit8,
            42,
            1000,
            1920,
            1080,
            &[0xAA; 16],
            8,
        )
        .unwrap();
        // 将 header 中 chunk_count 字段改写为 MAX_CHUNKS_PER_FRAME + 1 (1025)。
        let too_many = (MAX_CHUNKS_PER_FRAME + 1).to_le_bytes();
        chunks[0][10] = too_many[0];
        chunks[0][11] = too_many[1];

        assert!(assembler.push_chunk_at(&chunks[0], t0).is_none());
        assert_eq!(assembler.pending_frame_count(), 0);
        assert_eq!(assembler.pending_bytes(), 0);
    }

    #[test]
    fn accounts_for_frame_and_chunk_overhead_in_budget() {
        let mut assembler = MediaFrameAssembler::new();
        let t0 = Instant::now();
        let tiny_chunks = encode_media_frame_chunks(
            VideoCodec::H264,
            false,
            ChromaSubsampling::Yuv420,
            ColorDepth::Bit8,
            1,
            1000,
            1280,
            720,
            &[1, 2, 3, 4],
            1,
        )
        .unwrap();
        assert_eq!(tiny_chunks.len(), 4);
        assert!(assembler.push_chunk_at(&tiny_chunks[0], t0).is_none());
        assert_eq!(
            assembler.pending_bytes(),
            FRAME_OVERHEAD_BYTES + CHUNK_OVERHEAD_BYTES + 1
        );
        assert!(assembler.push_chunk_at(&tiny_chunks[1], t0).is_none());
        assert_eq!(
            assembler.pending_bytes(),
            FRAME_OVERHEAD_BYTES + 2 * (CHUNK_OVERHEAD_BYTES + 1)
        );

        // 两帧各自的首片 9 MiB，计入元数据后超过 16 MiB 总预算并触发淘汰。
        assembler.reset();
        let half_budget_frame = vec![0x77; 18 * 1024 * 1024];
        let f1 = encode_media_frame_chunks(
            VideoCodec::H265,
            false,
            ChromaSubsampling::Yuv420,
            ColorDepth::Bit8,
            10,
            10_000,
            1920,
            1080,
            &half_budget_frame,
            9 * 1024 * 1024,
        )
        .unwrap();
        let f2 = encode_media_frame_chunks(
            VideoCodec::H265,
            false,
            ChromaSubsampling::Yuv420,
            ColorDepth::Bit8,
            11,
            11_000,
            1920,
            1080,
            &half_budget_frame,
            9 * 1024 * 1024,
        )
        .unwrap();
        assert!(assembler.push_chunk_at(&f1[0], t0).is_none());
        assert!(assembler.push_chunk_at(&f2[0], t0).is_none());
        assert!(assembler.pending_bytes() <= MAX_PENDING_MEDIA_BYTES);
        assert_eq!(assembler.pending_frame_count(), 1);
    }

    #[test]
    fn keyframe_survives_slow_chunk_progress_beyond_delta_timeout() {
        let mut assembler = MediaFrameAssembler::new();
        let chunks = encode_media_frame_chunks(
            VideoCodec::H264,
            true,
            ChromaSubsampling::Yuv420,
            ColorDepth::Bit8,
            20,
            20_000,
            1920,
            1080,
            &vec![0x5A; 40_000],
            20_000,
        )
        .unwrap();
        assert_eq!(chunks.len(), 2);
        let t0 = Instant::now();
        assert!(assembler.push_chunk_at(&chunks[0], t0).is_none());
        // 超过普通帧 150ms 超时但仍在关键帧空闲超时内，且下一片刷新进展。
        let t1 = t0 + Duration::from_millis(600);
        let frame = assembler
            .push_chunk_at(&chunks[1], t1)
            .expect("keyframe must complete after slow chunk progress");
        assert!(frame.au.keyframe);
        assert_eq!(frame.au.data.len(), 40_000);
    }

    #[test]
    fn drops_delta_while_newer_keyframe_still_pending() {
        let mut assembler = MediaFrameAssembler::new();
        let t0 = Instant::now();
        let key_chunks = encode_media_frame_chunks(
            VideoCodec::H264,
            true,
            ChromaSubsampling::Yuv420,
            ColorDepth::Bit8,
            1,
            1000,
            1280,
            720,
            &vec![1u8; 20_000],
            10_000,
        )
        .unwrap();
        assert!(assembler.push_chunk_at(&key_chunks[0], t0).is_none());
        let p_chunks = encode_media_frame_chunks(
            VideoCodec::H264,
            false,
            ChromaSubsampling::Yuv420,
            ColorDepth::Bit8,
            2,
            2000,
            1280,
            720,
            &vec![2u8; 100],
            10_000,
        )
        .unwrap();
        assert!(assembler.push_chunk_at(&p_chunks[0], t0).is_none());
        assert!(assembler.dropped_frames() >= 1);
        let key = assembler
            .push_chunk_at(&key_chunks[1], t0)
            .expect("keyframe completes");
        assert!(key.au.keyframe);
    }

    #[test]
    fn rejects_frame_older_than_already_completed_frame() {
        let mut assembler = MediaFrameAssembler::new();
        let t0 = Instant::now();
        let newer = encode_media_frame_chunks(
            VideoCodec::H264,
            false,
            ChromaSubsampling::Yuv420,
            ColorDepth::Bit8,
            11,
            11_000,
            1280,
            720,
            &[3u8; 32],
            1024,
        )
        .unwrap();
        let older = encode_media_frame_chunks(
            VideoCodec::H264,
            false,
            ChromaSubsampling::Yuv420,
            ColorDepth::Bit8,
            10,
            10_000,
            1280,
            720,
            &[4u8; 32],
            1024,
        )
        .unwrap();
        assert!(assembler.push_chunk_at(&newer[0], t0).is_some());
        assert!(assembler.push_chunk_at(&older[0], t0).is_none());
        assert!(assembler.dropped_frames() >= 1);
    }
}
