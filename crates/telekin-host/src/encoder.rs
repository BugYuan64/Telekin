//! 低延迟 H.264 视频编码管线与 Annex-B 访问单元切分模块。
//!
//! 职责：
//! - 自动探测宿主机可用的硬件 H.264 编码器（AMF -> NVENC -> QSV -> MF -> libx264）；
//! - 维护零缓冲 FFmpeg 编码子进程（BGRA 原始帧输入 -> Annex-B H.264 裸流输出）；
//! - 解析 Annex-B 起始码，缓存 SPS/PPS 参数集，在 IDR 关键帧前写入已有参数集，供接收端初始化解码。
//!
//! 通过 FFmpeg 子进程编码，经 Tokio 有界通道将完整访问单元交给 WebRTC 会话。
//! 采集节拍、RTP 发送及关键帧请求由会话层管理。

use std::io::{Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::thread;

use bytes::{BufMut, Bytes, BytesMut};
use tokio::sync::mpsc;
use tracing::{debug, info, warn};

use crate::config::{EncoderPreference, resolve_ffmpeg_binary};

/// 探测后确定的具体 FFmpeg H.264 编码器实现。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolvedEncoder {
    Amf,
    Nvenc,
    Qsv,
    Mf,
    X264,
}

impl ResolvedEncoder {
    /// 返回 FFmpeg `-c:v` 对应的编码器名称。
    pub fn ffmpeg_name(self) -> &'static str {
        match self {
            Self::Amf => "h264_amf",
            Self::Nvenc => "h264_nvenc",
            Self::Qsv => "h264_qsv",
            Self::Mf => "h264_mf",
            Self::X264 => "libx264",
        }
    }

    /// 返回面向控制端遥测的可读名称。
    pub fn label(self) -> &'static str {
        match self {
            Self::Amf => "AMD AMF (HW)",
            Self::Nvenc => "NVIDIA NVENC (HW)",
            Self::Qsv => "Intel QSV (HW)",
            Self::Mf => "MediaFoundation (HW)",
            Self::X264 => "libx264 (SW)",
        }
    }
}

/// 根据源分辨率与 `max_width` 计算合法的偶数输出宽高（H.264 NV12/YUV420p 要求宽高为偶数）。
pub fn compute_output_dimensions(src_w: u32, src_h: u32, max_width: u32) -> (u32, u32) {
    let sw = src_w.max(64);
    let sh = src_h.max(64);
    let (target_w, target_h) = if max_width > 0 && sw > max_width {
        let scaled_h = ((sh as u64 * max_width as u64) / sw as u64) as u32;
        (max_width, scaled_h.max(64))
    } else {
        (sw, sh)
    };
    let even_w = (target_w & !1).max(64);
    let even_h = (target_h & !1).max(64);
    (even_w, even_h)
}

/// 用短片实际探测 FFmpeg 编码能力。自动模式按硬件优先级尝试，指定硬件失败后回退 libx264。
/// 解析 FFmpeg 可执行路径后逐一探测，所有候选均无法编码时返回启动错误。
pub fn probe_encoder(
    ffmpeg_path: &str,
    preference: EncoderPreference,
) -> Result<ResolvedEncoder, String> {
    let ffmpeg_path = resolve_ffmpeg_binary(ffmpeg_path);
    let candidates: Vec<ResolvedEncoder> = match preference {
        EncoderPreference::Auto => vec![
            ResolvedEncoder::Amf,
            ResolvedEncoder::Nvenc,
            ResolvedEncoder::Qsv,
            ResolvedEncoder::Mf,
            ResolvedEncoder::X264,
        ],
        EncoderPreference::Amf => vec![ResolvedEncoder::Amf, ResolvedEncoder::X264],
        EncoderPreference::Nvenc => vec![ResolvedEncoder::Nvenc, ResolvedEncoder::X264],
        EncoderPreference::Qsv => vec![ResolvedEncoder::Qsv, ResolvedEncoder::X264],
        EncoderPreference::Mf => vec![ResolvedEncoder::Mf, ResolvedEncoder::X264],
        EncoderPreference::X264 => vec![ResolvedEncoder::X264],
    };

    for candidate in candidates {
        if test_encoder_available(&ffmpeg_path, candidate) {
            info!(encoder = candidate.label(), "已选定 H.264 视频编码器");
            return Ok(candidate);
        }
        debug!(encoder = candidate.ffmpeg_name(), "编码器探测不可用，尝试下一个候选");
    }

    Err(format!(
        "无法启动任何可用的 FFmpeg H.264 编码器，请确认 '{ffmpeg_path}' 已正确安装"
    ))
}

/// 尝试用候选编码器输出一段黑帧，探测进程启动失败或退出状态异常均视为不可用。
fn test_encoder_available(ffmpeg_path: &str, enc: ResolvedEncoder) -> bool {
    let mut cmd = Command::new(ffmpeg_path);
    cmd.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "lavfi",
        "-i",
        "color=c=black:s=256x144:r=15:d=0.15",
    ]);
    append_encoder_args(&mut cmd, enc, 15, 800);
    let null_sink = if cfg!(windows) { "NUL" } else { "/dev/null" };
    cmd.args(["-f", "h264", null_sink])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    cmd.status().map(|s| s.success()).unwrap_or(false)
}

/// 为探测与实际编码设置相同的后端参数，根据帧率和码率配置 GOP 与低延迟选项。
fn append_encoder_args(cmd: &mut Command, enc: ResolvedEncoder, fps: u32, bitrate_kbps: u32) {
    let gop = (fps * 2).max(15).to_string();
    let bitrate = format!("{bitrate_kbps}k");
    let maxrate = format!("{}k", (bitrate_kbps as f32 * 1.25) as u32);
    let bufsize = format!("{}k", (bitrate_kbps / 2).max(300));

    match enc {
        ResolvedEncoder::Amf => {
            cmd.args([
                "-pix_fmt",
                "nv12",
                "-c:v",
                "h264_amf",
                "-usage",
                "ultralowlatency",
                "-profile:v",
                "constrained_baseline",
                "-rc",
                "cbr",
                "-b:v",
                &bitrate,
                "-maxrate",
                &maxrate,
                "-bufsize",
                &bufsize,
                "-g",
                &gop,
                "-bf",
                "0",
                "-header_insertion_mode",
                "idr",
            ]);
        }
        ResolvedEncoder::Nvenc => {
            cmd.args([
                "-pix_fmt",
                "nv12",
                "-c:v",
                "h264_nvenc",
                "-preset",
                "p1",
                "-tune",
                "ull",
                "-profile:v",
                "baseline",
                "-rc",
                "cbr",
                "-b:v",
                &bitrate,
                "-maxrate",
                &maxrate,
                "-bufsize",
                &bufsize,
                "-g",
                &gop,
                "-bf",
                "0",
                "-zerolatency",
                "1",
            ]);
        }
        ResolvedEncoder::Qsv => {
            cmd.args([
                "-pix_fmt",
                "nv12",
                "-c:v",
                "h264_qsv",
                "-preset",
                "veryfast",
                "-profile:v",
                "baseline",
                "-b:v",
                &bitrate,
                "-maxrate",
                &maxrate,
                "-bufsize",
                &bufsize,
                "-g",
                &gop,
                "-bf",
                "0",
            ]);
        }
        ResolvedEncoder::Mf => {
            cmd.args([
                "-pix_fmt",
                "nv12",
                "-c:v",
                "h264_mf",
                "-rate_control",
                "cbr",
                "-b:v",
                &bitrate,
                "-g",
                &gop,
                "-bf",
                "0",
            ]);
        }
        ResolvedEncoder::X264 => {
            cmd.args([
                "-pix_fmt",
                "yuv420p",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-tune",
                "zerolatency",
                "-profile:v",
                "baseline",
                "-b:v",
                &bitrate,
                "-maxrate",
                &maxrate,
                "-bufsize",
                &bufsize,
                "-g",
                &gop,
                "-keyint_min",
                &gop,
                "-sc_threshold",
                "0",
                "-bf",
                "0",
                "-x264-params",
                "repeat-headers=1",
            ]);
        }
    }
}

/// 单个 FFmpeg 进程使用的尺寸、帧率和目标码率快照，修改参数时由会话层重建进程。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EncoderParams {
    pub src_width: u32,
    pub src_height: u32,
    pub out_width: u32,
    pub out_height: u32,
    pub fps: u32,
    pub bitrate_kbps: u32,
}

/// 持有 FFmpeg 子进程、BGRA 输入管道和 Annex-B 读取线程，析构时回收资源。
pub struct H264EncoderPipe {
    child: Child,
    stdin: Option<ChildStdin>,
    reader_handle: Option<thread::JoinHandle<()>>,
    params: EncoderParams,
    encoder: ResolvedEncoder,
}

impl H264EncoderPipe {
    /// 启动 FFmpeg，将 BGRA 帧按参数缩放并编码，返回进程句柄及接收完整 Annex-B 访问单元的有界通道。
    /// 与编码能力探测使用相同的路径解析规则，进程启动或管道获取失败时返回错误。
    pub fn spawn(
        ffmpeg_path: &str,
        encoder: ResolvedEncoder,
        params: EncoderParams,
    ) -> Result<(Self, mpsc::Receiver<Bytes>), String> {
        let mut cmd = Command::new(resolve_ffmpeg_binary(ffmpeg_path));
        let input_size = format!("{}x{}", params.src_width, params.src_height);
        let fps_str = params.fps.to_string();

        cmd.args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-fflags",
            "nobuffer",
            "-flags",
            "low_delay",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "bgra",
            "-s:v",
            &input_size,
            "-r",
            &fps_str,
            "-i",
            "pipe:0",
            "-an",
        ]);

        if params.out_width != params.src_width || params.out_height != params.src_height {
            cmd.args([
                "-vf",
                &format!("scale={}:{}", params.out_width, params.out_height),
            ]);
        }

        append_encoder_args(&mut cmd, encoder, params.fps, params.bitrate_kbps);
        cmd.args(["-flush_packets", "1", "-f", "h264", "pipe:1"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("启动 FFmpeg 编码进程失败 ({}): {e}", encoder.ffmpeg_name()))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "无法获取 FFmpeg stdin 管道".to_string())?;
        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(|| "无法获取 FFmpeg stdout 管道".to_string())?;

        // 有界通道保持低缓冲，避免慢消费端引入画面堆积延迟
        let (tx, rx) = mpsc::channel::<Bytes>(8);
        let reader_handle = thread::spawn(move || {
            let mut splitter = H264AccessUnitSplitter::default();
            let mut read_buf = [0u8; 64 * 1024];
            loop {
                match stdout.read(&mut read_buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        for au in splitter.push_bytes(&read_buf[..n]) {
                            if tx.blocking_send(au).is_err() {
                                return;
                            }
                        }
                    }
                    Err(err) => {
                        debug!(error = %err, "H.264 编码 stdout 读取结束");
                        break;
                    }
                }
            }
            for tail in splitter.flush() {
                let _ = tx.blocking_send(tail);
            }
        });

        Ok((
            Self {
                child,
                stdin: Some(stdin),
                reader_handle: Some(reader_handle),
                params,
                encoder,
            },
            rx,
        ))
    }

    /// 将一帧紧密排列的 BGRA 数据写入 FFmpeg。字节数不符、管道已关闭或写入失败时返回错误。
    pub fn write_frame(&mut self, bgra: &[u8]) -> Result<(), String> {
        let expected = (self.params.src_width * self.params.src_height * 4) as usize;
        if bgra.len() != expected {
            return Err(format!(
                "输入帧字节数不匹配: 期望 {}, 实际 {}",
                expected,
                bgra.len()
            ));
        }
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| "编码器输入管道已关闭".to_string())?;
        stdin
            .write_all(bgra)
            .map_err(|e| format!("写入编码器帧失败: {e}"))?;
        Ok(())
    }

    /// 返回当前进程的参数快照，采集管线用其中的输入尺寸校验帧。
    pub fn params(&self) -> EncoderParams {
        self.params
    }

    /// 返回当前编码器类型。
    pub fn encoder(&self) -> ResolvedEncoder {
        self.encoder
    }
}

impl Drop for H264EncoderPipe {
    /// 关闭输入、终止并回收 FFmpeg，然后等待输出线程退出。
    fn drop(&mut self) {
        // 先关闭 stdin，再强制终止并回收子进程，杜绝残留僵尸 ffmpeg 进程
        self.stdin.take();
        if let Err(err) = self.child.kill() {
            debug!(error = %err, "终止 FFmpeg 编码子进程（可能已退出）");
        }
        if let Err(err) = self.child.wait() {
            warn!(error = %err, "回收 FFmpeg 编码子进程状态失败");
        }
        if let Some(handle) = self.reader_handle.take() {
            let _ = handle.join();
        }
    }
}

/// 流式 H.264 Annex-B 解析器：切分 NALU 并组装为可送入 `webrtc-rs` 的完整访问单元。
#[derive(Default)]
pub struct H264AccessUnitSplitter {
    buf: Vec<u8>,
    cached_sps: Option<Vec<u8>>,
    cached_pps: Option<Vec<u8>>,
    pending_au: BytesMut,
    pending_has_vcl: bool,
}

impl H264AccessUnitSplitter {
    /// 接收任意边界的 Annex-B 字节块，返回已完成的访问单元并保留未收完的 NALU。
    pub fn push_bytes(&mut self, chunk: &[u8]) -> Vec<Bytes> {
        self.buf.extend_from_slice(chunk);
        let mut ready = Vec::new();

        let Some(first_start) = find_start_code(&self.buf, 0) else {
            // 尚未出现起始码，仅保留最后 3 字节用于跨块匹配
            if self.buf.len() > 3 {
                let keep_from = self.buf.len() - 3;
                self.buf.drain(..keep_from);
            }
            return ready;
        };

        let mut cursor = first_start;
        while let Some(next_start) = find_start_code(&self.buf, cursor.offset + cursor.len) {
            let nalu_body = self.buf[(cursor.offset + cursor.len)..next_start.offset].to_vec();
            if !nalu_body.is_empty()
                && let Some(au) = self.consume_nalu(&nalu_body)
            {
                ready.push(au);
            }
            cursor = next_start;
        }

        if cursor.offset > 0 {
            self.buf.drain(..cursor.offset);
        }
        ready
    }

    /// 刷出流结束时残留的全部访问单元（包括先前挂起帧与尾部最后一帧）。
    pub fn flush(&mut self) -> Vec<Bytes> {
        let mut ready = Vec::new();
        if let Some(start) = find_start_code(&self.buf, 0) {
            let body = self.buf[(start.offset + start.len)..].to_vec();
            self.buf.clear();
            if !body.is_empty()
                && let Some(au) = self.consume_nalu(&body)
            {
                ready.push(au);
            }
        }
        if let Some(tail) = self.take_pending_au() {
            ready.push(tail);
        }
        ready
    }

    /// 消费一个非空 NALU，必要时返回上一访问单元，并把缓存的 SPS/PPS 写在新 IDR 之前。
    fn consume_nalu(&mut self, nalu: &[u8]) -> Option<Bytes> {
        let nalu_type = nalu[0] & 0x1F;
        match nalu_type {
            // SPS / PPS：刷新参数集缓存；若已有未输出的 VCL 帧，先结束上一帧
            7 => {
                let finished = self.take_pending_au();
                self.cached_sps = Some(nalu.to_vec());
                finished
            }
            8 => {
                let finished = self.take_pending_au();
                self.cached_pps = Some(nalu.to_vec());
                finished
            }
            // AUD (Access Unit Delimiter)：标志着新访问单元开始
            9 => self.take_pending_au(),
            // IDR 关键帧 (type 5) 或普通帧片 (type 1)
            5 | 1 => {
                let finished = self.take_pending_au();
                if nalu_type == 5 {
                    if let Some(sps) = &self.cached_sps {
                        push_annexb_nalu(&mut self.pending_au, sps);
                    }
                    if let Some(pps) = &self.cached_pps {
                        push_annexb_nalu(&mut self.pending_au, pps);
                    }
                }
                push_annexb_nalu(&mut self.pending_au, nalu);
                self.pending_has_vcl = true;
                finished
            }
            // SEI 等补充增强信息：随下一 VCL 帧携带
            6 => {
                let finished = self.take_pending_au();
                push_annexb_nalu(&mut self.pending_au, nalu);
                finished
            }
            _ => None,
        }
    }

    /// 取出含图像片的挂起访问单元，保留等待下一帧的补充信息。
    fn take_pending_au(&mut self) -> Option<Bytes> {
        if !self.pending_has_vcl || self.pending_au.is_empty() {
            return None;
        }
        self.pending_has_vcl = false;
        Some(self.pending_au.split().freeze())
    }
}

/// 为 NALU 加上四字节 Annex-B 起始码并追加到当前访问单元。
fn push_annexb_nalu(dst: &mut BytesMut, nalu: &[u8]) {
    dst.put_slice(&[0x00, 0x00, 0x00, 0x01]);
    dst.put_slice(nalu);
}

#[derive(Debug, Clone, Copy)]
struct StartCode {
    offset: usize,
    len: usize,
}

/// 从给定偏移查找三字节或四字节起始码，返回起始位置和长度。
fn find_start_code(data: &[u8], from: usize) -> Option<StartCode> {
    if data.len() < from + 3 {
        return None;
    }
    let mut i = from;
    while i + 2 < data.len() {
        if data[i] == 0x00 && data[i + 1] == 0x00 {
            if data[i + 2] == 0x01 {
                return Some(StartCode { offset: i, len: 3 });
            }
            if i + 3 < data.len() && data[i + 2] == 0x00 && data[i + 3] == 0x01 {
                return Some(StartCode { offset: i, len: 4 });
            }
        }
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_even_scaled_dimensions() {
        assert_eq!(compute_output_dimensions(2560, 1440, 1920), (1920, 1080));
        assert_eq!(compute_output_dimensions(1921, 1081, 0), (1920, 1080));
        assert_eq!(compute_output_dimensions(1366, 768, 1920), (1366, 768));
    }

    #[test]
    fn splitter_prepends_sps_and_pps_before_idr() {
        let mut stream = Vec::new();
        // SPS (type 7)
        stream.extend_from_slice(&[0, 0, 0, 1, 0x67, 0x42, 0xE0, 0x1F]);
        // PPS (type 8)
        stream.extend_from_slice(&[0, 0, 0, 1, 0x68, 0xCE, 0x3C, 0x80]);
        // IDR (type 5)
        stream.extend_from_slice(&[0, 0, 0, 1, 0x65, 0x88, 0x84, 0x01]);
        // P-frame (type 1)
        stream.extend_from_slice(&[0, 0, 1, 0x41, 0x9A, 0x02]);
        // Second IDR without repeated SPS/PPS
        stream.extend_from_slice(&[0, 0, 0, 1, 0x65, 0x88, 0x99]);

        let mut splitter = H264AccessUnitSplitter::default();
        let mut units = splitter.push_bytes(&stream);
        units.extend(splitter.flush());

        assert_eq!(units.len(), 3);
        // 首个 IDR 与第二个 IDR 均包含 SPS(0x67) 与 PPS(0x68)
        assert!(units[0].windows(4).any(|w| w == [0, 0, 0, 1]));
        assert!(units[0].contains(&0x67));
        assert!(units[0].contains(&0x68));
        assert!(units[0].contains(&0x65));

        assert!(!units[1].contains(&0x67));
        assert!(units[1].contains(&0x41));

        assert!(units[2].contains(&0x67));
        assert!(units[2].contains(&0x68));
        assert!(units[2].contains(&0x65));
    }
}
