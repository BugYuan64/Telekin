//! 媒体解包与重组子模块：RFC 6184 H.264 RTP 解包、二进制分片重组与 Opus RTP 提取。

pub mod assembler;
pub mod audio;
pub mod h264;
pub mod reorder;

pub use assembler::{
    AssembledFrame, MAX_PENDING_FRAMES, MAX_PENDING_MEDIA_BYTES, MediaFrameAssembler,
    PENDING_FRAME_TIMEOUT, PENDING_KEYFRAME_TIMEOUT,
};
pub use audio::{
    OPUS_CHANNELS, OPUS_SAMPLE_RATE, OpusRtpState, extract_opus_payload, extract_opus_rtp_packet,
};
pub use h264::{
    ANNEX_B_START_CODE, DepacketizeOutput, H264RtpDepacketizer, STALE_NON_KEYFRAME_THRESHOLD,
    parse_h264_sps_dimensions,
};
pub use reorder::{DEFAULT_REORDER_WINDOW, MAX_REORDER_PACKETS, RtpReorderBuffer};
