//! 低延迟 FFmpeg 视频编码及 Annex-B / IVF 访问单元切分。
//!
//! 职责：
//! - 自动探测宿主机可用的硬件 H.264 编码器（AMF -> NVENC -> QSV -> MF -> libx264）；
//! - 维护零缓冲 FFmpeg 编码子进程（BGRA 或 GPU 预转换 NV12 原始帧输入，输出 H.264、HEVC 或 AV1）；
//! - 解析 Annex-B 起始码，缓存 SPS/PPS 参数集，在 IDR 关键帧前写入已有参数集，供接收端初始化解码。
//!
//! 通过 FFmpeg 子进程编码，经 Tokio 有界通道将完整访问单元交给 WebRTC 会话。
//! 采集节拍、RTP 发送及关键帧请求由会话层管理。

use std::io::{Read, Write};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::thread;
use std::time::{Duration, Instant};

use bytes::{Buf, BufMut, Bytes, BytesMut};
use telekin_protocol::{ChromaSubsampling, ColorDepth, QualityTier, VideoCodec};
use tokio::sync::mpsc;
use tracing::{debug, info, warn};

use crate::config::{EncoderPreference, new_hidden_command, resolve_ffmpeg_binary};
use crate::media_transport::HostCodecCapabilities;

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

/// FFmpeg `pipe:0` 原始视频输入像素格式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InputPixelFormat {
    #[default]
    Bgra,
    Nv12,
}

impl InputPixelFormat {
    /// 返回 FFmpeg `-pix_fmt` 对应的原始输入格式名称。
    pub fn ffmpeg_name(self) -> &'static str {
        match self {
            Self::Bgra => "bgra",
            Self::Nv12 => "nv12",
        }
    }

    /// 计算该输入格式下紧密排列单帧的字节长度，尺寸非法或溢出时返回 `None`。
    pub fn frame_byte_len(self, width: u32, height: u32) -> Option<usize> {
        match self {
            Self::Bgra => {
                if width == 0 || height == 0 {
                    return None;
                }
                (width as usize)
                    .checked_mul(height as usize)?
                    .checked_mul(4)
            }
            Self::Nv12 => crate::capture::nv12_len(width, height),
        }
    }
}

impl From<crate::capture::FramePixelFormat> for InputPixelFormat {
    fn from(format: crate::capture::FramePixelFormat) -> Self {
        match format {
            crate::capture::FramePixelFormat::Bgra => Self::Bgra,
            crate::capture::FramePixelFormat::Nv12 => Self::Nv12,
        }
    }
}

/// 根据源分辨率与 `max_width` 计算解码器友好的输出宽高（宽 16 对齐、高 8 对齐）。
///
/// 部分 Android 硬件解码器对 `MediaFormat` 尺寸执行对齐校验，非对齐尺寸（例如 Windows 150%
/// DPI 虚拟化后的 1706×1066）可能配置失败或输出黑屏；同时 1920×1080 / 1280×720 / 2560×1440
/// 等标准分辨率均为高 8 对齐（1080 不是 16 的倍数），因此宽按 16、高按 8 向下取整并保持最小 64。
pub fn compute_output_dimensions(src_w: u32, src_h: u32, max_width: u32) -> (u32, u32) {
    let sw = src_w.max(64);
    let sh = src_h.max(64);
    let (target_w, target_h) = if max_width > 0 && sw > max_width {
        let scaled_h = ((sh as u64 * max_width as u64) / sw as u64) as u32;
        (max_width, scaled_h.max(64))
    } else {
        (sw, sh)
    };
    let aligned_w = (target_w & !15).max(64);
    let aligned_h = (target_h & !7).max(64);
    (aligned_w, aligned_h)
}

/// 按偏好与禁用列表生成待探测的编码器候选列表。
fn encoder_probe_candidates(
    preference: EncoderPreference,
    disabled_encoders: &[ResolvedEncoder],
) -> Vec<ResolvedEncoder> {
    let base: &[ResolvedEncoder] = match preference {
        EncoderPreference::Auto => &[
            ResolvedEncoder::Amf,
            ResolvedEncoder::Nvenc,
            ResolvedEncoder::Qsv,
            ResolvedEncoder::Mf,
            ResolvedEncoder::X264,
        ],
        EncoderPreference::Amf => &[ResolvedEncoder::Amf, ResolvedEncoder::X264],
        EncoderPreference::Nvenc => &[ResolvedEncoder::Nvenc, ResolvedEncoder::X264],
        EncoderPreference::Qsv => &[ResolvedEncoder::Qsv, ResolvedEncoder::X264],
        EncoderPreference::Mf => &[ResolvedEncoder::Mf, ResolvedEncoder::X264],
        EncoderPreference::X264 => &[ResolvedEncoder::X264],
    };
    base.iter()
        .copied()
        .filter(|candidate| !disabled_encoders.contains(candidate))
        .collect()
}

/// 用短片实际探测 FFmpeg 编码能力。自动模式按硬件优先级尝试，指定硬件失败后回退 libx264。
/// 解析 FFmpeg 可执行路径后逐一探测，所有候选均无法编码时返回启动错误。
pub fn probe_encoder(
    ffmpeg_path: &str,
    preference: EncoderPreference,
) -> Result<ResolvedEncoder, String> {
    probe_encoder_excluding(ffmpeg_path, preference, &[])
}

/// 在排除指定编码器（例如 GPU 黑名单或运行期降级项）后探测可用的 FFmpeg H.264 编码器。
pub fn probe_encoder_excluding(
    ffmpeg_path: &str,
    preference: EncoderPreference,
    disabled_encoders: &[ResolvedEncoder],
) -> Result<ResolvedEncoder, String> {
    let ffmpeg_path = resolve_ffmpeg_binary(ffmpeg_path);
    let candidates = encoder_probe_candidates(preference, disabled_encoders);

    if !disabled_encoders.is_empty() {
        info!(
            disabled = ?disabled_encoders,
            "编码器探测将跳过已禁用候选"
        );
    }

    for candidate in candidates {
        if test_encoder_available(&ffmpeg_path, candidate) {
            info!(encoder = candidate.label(), "已选定 H.264 视频编码器");
            return Ok(candidate);
        }
        debug!(
            encoder = candidate.ffmpeg_name(),
            "编码器探测不可用，尝试下一个候选"
        );
    }

    Err(format!(
        "无法启动任何可用的 FFmpeg H.264 编码器，请确认 '{ffmpeg_path}' 已正确安装"
    ))
}

/// 尝试用候选编码器输出一段黑帧，探测进程启动失败或退出状态异常均视为不可用。
fn test_encoder_available(ffmpeg_path: &str, enc: ResolvedEncoder) -> bool {
    let mut cmd = new_hidden_command(ffmpeg_path);
    cmd.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "lavfi",
        "-i",
        "color=c=black:s=256x144:r=15:d=0.15",
    ]);
    cmd.args(h264_encoder_args(enc, 15, 800));
    let null_sink = if cfg!(windows) { "NUL" } else { "/dev/null" };
    cmd.args(["-f", "h264", null_sink])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    cmd.status().map(|s| s.success()).unwrap_or(false)
}

/// H.264 编码质量/速度档位（按画质档位分级，运行期掉帧时自动回退至 `Speed`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum EncoderQualityLevel {
    /// 速度优先（兼容旧客户端及流畅/高清档：`p1` / `ultrafast` / `veryfast` / `speed`）。
    #[default]
    Speed,
    /// 平衡清晰（超清 2K 档：`p2` / `superfast` / `faster` / `balanced` + Main Profile）。
    Balanced,
    /// 高清锐度（原画档：`p3` / `veryfast` / `medium` / `quality` + High Profile）。
    Quality,
}

/// 将协议 `QualityTier` 映射为编码器质量分级。
///
/// 远控交互场景所有档位默认统一使用 `Speed`：画质清晰度由原生分辨率和码率保障，
/// 避免 `Balanced`/`Quality` preset 在大屏分辨率（如 2560×1600）下吞吐不足反而压垮帧率。
pub const fn encoder_quality_level_for_tier(_tier: Option<QualityTier>) -> EncoderQualityLevel {
    EncoderQualityLevel::Speed
}

/// 为探测与实际编码设置相同的后端参数，根据帧率和码率配置 GOP 与低延迟选项（默认速度优先）。
fn h264_encoder_args(enc: ResolvedEncoder, fps: u32, bitrate_kbps: u32) -> Vec<String> {
    h264_encoder_args_for_quality(enc, fps, bitrate_kbps, EncoderQualityLevel::Speed)
}

/// 按编码质量分级构造 H.264 FFmpeg 编码参数；始终保持 `-bf 0` 与零缓冲低延迟配置。
pub fn h264_encoder_args_for_quality(
    enc: ResolvedEncoder,
    fps: u32,
    bitrate_kbps: u32,
    quality: EncoderQualityLevel,
) -> Vec<String> {
    // GOP 上限设为半秒目标帧数（15–30 帧）：既保证静态低帧率补帧（5–10fps）下也能在 1–3s 内自然出 IDR，
    // 又配合 200ms 快速重建兜底，避免 60 帧 GOP 在慢速喂帧下拖到 6 秒才来一个关键帧。
    let gop = (fps.clamp(15, 60) / 2).max(15).to_string();
    let bitrate = format!("{bitrate_kbps}k");
    let maxrate = format!("{}k", (bitrate_kbps as f32 * 1.2) as u32);
    let bufsize = format!("{}k", (bitrate_kbps / 4).max(300));

    match enc {
        ResolvedEncoder::Amf => {
            let (amf_quality, profile) = match quality {
                EncoderQualityLevel::Speed => ("speed", "constrained_baseline"),
                EncoderQualityLevel::Balanced => ("balanced", "main"),
                EncoderQualityLevel::Quality => ("quality", "high"),
            };
            Vec::from([
                "-pix_fmt",
                "nv12",
                "-c:v",
                "h264_amf",
                "-usage",
                "ultralowlatency",
                "-quality",
                amf_quality,
                "-profile:v",
                profile,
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
            ])
        }
        ResolvedEncoder::Nvenc => {
            let (preset, profile) = match quality {
                EncoderQualityLevel::Speed => ("p1", "baseline"),
                EncoderQualityLevel::Balanced => ("p2", "main"),
                EncoderQualityLevel::Quality => ("p3", "high"),
            };
            Vec::from([
                "-pix_fmt",
                "nv12",
                "-c:v",
                "h264_nvenc",
                "-preset",
                preset,
                "-tune",
                "ull",
                "-profile:v",
                profile,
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
            ])
        }
        ResolvedEncoder::Qsv => {
            let (preset, profile) = match quality {
                EncoderQualityLevel::Speed => ("veryfast", "baseline"),
                EncoderQualityLevel::Balanced => ("faster", "main"),
                EncoderQualityLevel::Quality => ("medium", "high"),
            };
            Vec::from([
                "-pix_fmt",
                "nv12",
                "-c:v",
                "h264_qsv",
                "-preset",
                preset,
                "-profile:v",
                profile,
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
            ])
        }
        ResolvedEncoder::Mf => Vec::from([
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
        ]),
        ResolvedEncoder::X264 => {
            let (preset, profile) = match quality {
                EncoderQualityLevel::Speed => ("ultrafast", "baseline"),
                EncoderQualityLevel::Balanced => ("superfast", "main"),
                EncoderQualityLevel::Quality => ("veryfast", "high"),
            };
            Vec::from([
                "-pix_fmt",
                "yuv420p",
                "-c:v",
                "libx264",
                "-preset",
                preset,
                "-tune",
                "zerolatency",
                "-profile:v",
                profile,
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
                "repeat-headers=1:colorprim=bt709:transfer=bt709:colormatrix=bt709",
            ])
        }
    }
    .into_iter()
    .map(str::to_owned)
    .collect()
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

/// 构造 FFmpeg `pipe:0` 原始视频输入与可选缩放参数。
///
/// 当 `input_format == InputPixelFormat::Nv12` 时显式声明 `-color_range tv -colorspace bt709`，
/// 避免 FFmpeg 误判色彩范围；当源尺寸已等于输出尺寸（如已完成 GPU 缩放）时不附加 `-vf scale`。
pub fn build_input_ffmpeg_args(
    params: EncoderParams,
    input_format: InputPixelFormat,
) -> Vec<String> {
    let input_size = format!("{}x{}", params.src_width, params.src_height);
    let fps_str = params.fps.to_string();

    let mut args: Vec<String> = [
        "-hide_banner",
        "-loglevel",
        "error",
        "-flags",
        "low_delay",
        // 原始输入格式已知，跳过流探测，避免 nobuffer 丢弃首帧。
        "-nofind_stream_info",
        "-fflags",
        "nobuffer",
        "-probesize",
        "32",
        "-analyzeduration",
        "0",
        "-f",
        "rawvideo",
        "-pix_fmt",
        input_format.ffmpeg_name(),
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();

    if input_format == InputPixelFormat::Nv12 {
        args.extend(["-color_range", "tv", "-colorspace", "bt709"].map(str::to_owned));
    }

    args.extend(
        [
            "-s:v",
            input_size.as_str(),
            "-r",
            fps_str.as_str(),
            "-i",
            "pipe:0",
            "-an",
        ]
        .map(str::to_owned),
    );

    // 输出侧显式声明 SDR BT.709 有限范围，确保编码器写入完整 VUI 色彩描述。
    // HDR10 编码分支会在其后追加 BT.2020/PQ 参数覆盖 primaries/transfer/matrix。
    args.extend(
        [
            "-color_range",
            "tv",
            "-colorspace",
            "bt709",
            "-color_primaries",
            "bt709",
            "-color_trc",
            "bt709",
        ]
        .map(str::to_owned),
    );

    if params.out_width != params.src_width || params.out_height != params.src_height {
        args.extend([
            "-vf".to_owned(),
            format!("scale={}:{}", params.out_width, params.out_height),
        ]);
    }

    args
}

/// 持有 FFmpeg 子进程、原始视频输入管道（BGRA 或 NV12）和 Annex-B 读取线程，析构时回收资源。
pub struct H264EncoderPipe {
    child: Child,
    stdin: Option<ChildStdin>,
    reader_handle: Option<thread::JoinHandle<()>>,
    reader_stop: Arc<AtomicBool>,
    dropped_frame: Arc<AtomicBool>,
    params: EncoderParams,
    encoder: ResolvedEncoder,
    input_format: InputPixelFormat,
}

/// 编码输出队列满时允许的最大重试次数（每次 sleep 1ms）：关键帧 50ms，非关键帧 15ms。
fn output_queue_retry_budget(is_keyframe: bool) -> u32 {
    if is_keyframe { 50 } else { 15 }
}

impl H264EncoderPipe {
    /// 启动 FFmpeg，将 BGRA 帧按参数缩放并编码，返回进程句柄及接收完整 Annex-B 访问单元的有界通道。
    /// 与编码能力探测使用相同的路径解析规则，进程启动或管道获取失败时返回错误。
    pub fn spawn(
        ffmpeg_path: &str,
        encoder: ResolvedEncoder,
        params: EncoderParams,
    ) -> Result<(Self, mpsc::Receiver<Bytes>), String> {
        Self::spawn_with_input_format(ffmpeg_path, encoder, params, InputPixelFormat::Bgra)
    }

    /// 以指定原始像素格式（BGRA 或 NV12）启动 H.264 FFmpeg 编码子进程。
    pub fn spawn_with_input_format(
        ffmpeg_path: &str,
        encoder: ResolvedEncoder,
        params: EncoderParams,
        input_format: InputPixelFormat,
    ) -> Result<(Self, mpsc::Receiver<Bytes>), String> {
        let args = h264_encoder_args(encoder, params.fps, params.bitrate_kbps);
        Self::spawn_pipe(
            ffmpeg_path,
            encoder,
            params,
            input_format,
            (encoder.label().into(), args, "avi"),
            avi_h264_splitter(),
            |data| h264_is_keyframe(data),
        )
    }

    /// 共用输入、缩放与子进程生命周期，由调用者选择输出切分方式。
    fn spawn_pipe<T: Send + 'static>(
        ffmpeg_path: &str,
        encoder: ResolvedEncoder,
        params: EncoderParams,
        input_format: InputPixelFormat,
        (label, args, muxer): (String, Vec<String>, &'static str),
        mut split: impl FnMut(&[u8]) -> Vec<T> + Send + 'static,
        is_keyframe: impl Fn(&T) -> bool + Send + 'static,
    ) -> Result<(Self, mpsc::Receiver<T>), String> {
        if input_format
            .frame_byte_len(params.src_width, params.src_height)
            .is_none()
        {
            return Err(format!(
                "无效的编码器输入尺寸或像素格式: {}x{} ({:?})",
                params.src_width, params.src_height, input_format
            ));
        }

        let mut cmd = new_hidden_command(resolve_ffmpeg_binary(ffmpeg_path));
        cmd.args(build_input_ffmpeg_args(params, input_format));

        cmd.args(args)
            .args([
                "-max_interleave_delta",
                "0",
                "-flush_packets",
                "1",
                "-f",
                muxer,
                "pipe:1",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("启动 FFmpeg 编码进程失败 ({label}): {e}"))?;
        let (Some(stdin), Some(mut stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err("无法获取 FFmpeg 输入或输出管道".into());
        };
        let reader_stop = Arc::new(AtomicBool::new(false));
        let stop = Arc::clone(&reader_stop);
        let dropped_frame = Arc::new(AtomicBool::new(false));
        let reader_dropped = Arc::clone(&dropped_frame);
        // 输出缓冲从 2 扩大到 8，吸收编码微突发抖动，减少非关键帧队列满丢弃；
        // 原始帧采集侧已由容量 1 最新帧槽做背压丢帧（不会破坏参考链）。
        let (tx, rx) = mpsc::channel(8);
        let reader_handle = thread::spawn(move || {
            let mut read_buf = vec![0u8; 256 * 1024];
            while !stop.load(Ordering::Relaxed) {
                let chunk = match stdout.read(&mut read_buf) {
                    Ok(0) => break,
                    Ok(n) => &read_buf[..n],
                    Err(err) => {
                        debug!(error = %err, "FFmpeg 输出管道读取结束");
                        break;
                    }
                };
                for mut unit in split(chunk) {
                    // 输出队列满时短暂重试（P 帧 15ms、关键帧 50ms）吸收微抖动；重试预算耗尽仍满
                    // 才丢弃并置 `dropped_frame`，由会话层触发 IDR 并在其发出前抑制后续 P 帧。
                    let retry_budget = output_queue_retry_budget(is_keyframe(&unit));
                    let mut retries = 0;
                    loop {
                        match tx.try_send(unit) {
                            Ok(()) => break,
                            Err(mpsc::error::TrySendError::Closed(_)) => return,
                            Err(mpsc::error::TrySendError::Full(pending)) => {
                                if stop.load(Ordering::Relaxed) {
                                    return;
                                }
                                if retries >= retry_budget {
                                    reader_dropped.store(true, Ordering::Relaxed);
                                    break;
                                }
                                retries += 1;
                                unit = pending;
                                thread::sleep(Duration::from_millis(1));
                            }
                        }
                    }
                }
            }
        });

        Ok((
            Self {
                child,
                stdin: Some(stdin),
                reader_handle: Some(reader_handle),
                reader_stop,
                dropped_frame,
                params,
                encoder,
                input_format,
            },
            rx,
        ))
    }

    /// 将一帧与当前 `input_format()` 匹配的紧密排列像素数据写入 FFmpeg。字节数不符、管道已关闭或写入失败时返回错误。
    pub fn write_frame(&mut self, frame_bytes: &[u8]) -> Result<(), String> {
        let expected = self
            .input_format
            .frame_byte_len(self.params.src_width, self.params.src_height)
            .ok_or_else(|| {
                format!(
                    "无效的输入帧尺寸或像素格式: {}x{} ({:?})",
                    self.params.src_width, self.params.src_height, self.input_format
                )
            })?;
        if frame_bytes.len() != expected {
            return Err(format!(
                "输入帧字节数不匹配 ({:?}): 期望 {}, 实际 {}",
                self.input_format,
                expected,
                frame_bytes.len()
            ));
        }
        let stdin = self
            .stdin
            .as_mut()
            .ok_or_else(|| "编码器输入管道已关闭".to_string())?;
        stdin
            .write_all(frame_bytes)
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

    /// 返回当前编码管道期望的原始输入像素格式。
    pub fn input_format(&self) -> InputPixelFormat {
        self.input_format
    }

    /// 返回「编码输出队列曾丢弃访问单元」共享标志；置位意味着后续 P 帧参考链已不可信，需刷新 IDR。
    pub fn dropped_frame_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.dropped_frame)
    }
}

impl Drop for H264EncoderPipe {
    /// 关闭输入、终止并回收 FFmpeg，然后等待输出线程退出。
    fn drop(&mut self) {
        // 先关闭 stdin，再强制终止并回收子进程，杜绝残留僵尸 ffmpeg 进程
        self.reader_stop.store(true, Ordering::Relaxed);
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

    /// 将一个完整帧的 Annex-B 载荷（可能包含 SPS/PPS、多个 slice NALU，如 x264 sliced-threads）
    /// 组装为单个访问单元；AVI 封装中每个 `00dc` 块天然对应一帧，不能按 VCL NALU 拆成多个 AU。
    pub fn pack_frame(&mut self, payload: &[u8]) -> Option<Bytes> {
        let mut nalus: Vec<&[u8]> = Vec::new();
        let mut cursor = find_start_code(payload, 0)?;
        loop {
            let body_start = cursor.offset + cursor.len;
            if let Some(next) = find_start_code(payload, body_start) {
                if next.offset > body_start {
                    nalus.push(&payload[body_start..next.offset]);
                }
                cursor = next;
            } else {
                if body_start < payload.len() {
                    nalus.push(&payload[body_start..]);
                }
                break;
            }
        }
        if nalus.is_empty() {
            return None;
        }
        let mut has_vcl = false;
        let mut is_keyframe = false;
        let mut has_sps = false;
        let mut has_pps = false;
        for nalu in &nalus {
            match nalu[0] & 0x1F {
                7 => {
                    self.cached_sps = Some(nalu.to_vec());
                    has_sps = true;
                }
                8 => {
                    self.cached_pps = Some(nalu.to_vec());
                    has_pps = true;
                }
                5 => {
                    is_keyframe = true;
                    has_vcl = true;
                }
                1..=4 => has_vcl = true,
                _ => {}
            }
        }
        if !has_vcl {
            return None;
        }
        let mut out = BytesMut::new();
        if is_keyframe {
            if !has_sps && let Some(sps) = &self.cached_sps {
                push_annexb_nalu(&mut out, sps);
            }
            if !has_pps && let Some(pps) = &self.cached_pps {
                push_annexb_nalu(&mut out, pps);
            }
        }
        for nalu in nalus {
            push_annexb_nalu(&mut out, nalu);
        }
        Some(out.freeze())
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

/// 单条视频流的编码格式，默认匹配现有的 H.264 RTP 视频轨。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoEncodeProfile {
    pub codec: VideoCodec,
    pub chroma: ChromaSubsampling,
    pub color_depth: ColorDepth,
}

impl Default for VideoEncodeProfile {
    fn default() -> Self {
        Self {
            codec: VideoCodec::H264,
            chroma: ChromaSubsampling::Yuv420,
            color_depth: ColorDepth::Bit8,
        }
    }
}

/// 判断编码配置是否可直接接受 8-bit 4:2:0 NV12 输入。
///
/// YUV444 或 10-bit HDR10 需要完整色度/高色深源，必须使用 BGRA 输入。
pub fn profile_supports_nv12_input(profile: VideoEncodeProfile) -> bool {
    profile.chroma == ChromaSubsampling::Yuv420 && profile.color_depth == ColorDepth::Bit8
}

/// 选择编码器、像素格式和输出封装（默认速度优先 preset）。
#[cfg(test)]
pub(crate) fn build_profile_ffmpeg_args(
    profile: VideoEncodeProfile,
    fallback_h264: ResolvedEncoder,
    caps: &HostCodecCapabilities,
    fps: u32,
    bitrate_kbps: u32,
) -> (String, Vec<String>, &'static str) {
    build_profile_ffmpeg_args_with_quality(
        profile,
        fallback_h264,
        caps,
        fps,
        bitrate_kbps,
        EncoderQualityLevel::Speed,
    )
}

/// 选择编码器、像素格式和输出封装，并按 `quality` 分级选择 H.264 4:2:0 编码 preset 与 Profile。
pub fn build_profile_ffmpeg_args_with_quality(
    profile: VideoEncodeProfile,
    fallback_h264: ResolvedEncoder,
    caps: &HostCodecCapabilities,
    fps: u32,
    bitrate_kbps: u32,
    quality: EncoderQualityLevel,
) -> (String, Vec<String>, &'static str) {
    use ResolvedEncoder::Nvenc;
    let yuv444 = profile.chroma == ChromaSubsampling::Yuv444;
    let hdr10 = profile.color_depth == ColorDepth::Bit10Hdr10;
    if profile == VideoEncodeProfile::default() {
        return (
            fallback_h264.label().into(),
            h264_encoder_args_for_quality(fallback_h264, fps, bitrate_kbps, quality),
            "avi",
        );
    }
    let hardware = caps.supported_codecs.contains(&profile.codec)
        && (!yuv444 || caps.supports_yuv444)
        && (!hdr10 || caps.supports_hdr10);
    let (name, muxer, pixel_format, tuning): (_, _, _, &[&str]) = match profile.codec {
        VideoCodec::H264 if yuv444 && !hdr10 && fallback_h264 == Nvenc => (
            "h264_nvenc",
            "avi",
            "yuv444p",
            &[
                "-profile:v",
                "high444p",
                "-preset",
                "p1",
                "-tune",
                "ull",
                "-zerolatency",
                "1",
            ],
        ),
        VideoCodec::H264 => (
            "libx264",
            "avi",
            match (yuv444, hdr10) {
                (true, true) => "yuv444p10le",
                (true, false) => "yuv444p",
                (false, true) => "yuv420p10le",
                (false, false) => "yuv420p",
            },
            &[
                "-profile:v",
                if yuv444 { "high444" } else { "high10" },
                "-preset",
                "ultrafast",
                "-tune",
                "zerolatency",
                "-x264-params",
                "repeat-headers=1",
            ],
        ),
        VideoCodec::H265 => {
            let preferred = caps.hevc_encoder.as_deref().unwrap_or("libx265");
            let name = match preferred {
                "hevc_nvenc" if hardware => "hevc_nvenc",
                "hevc_amf" if hardware && !yuv444 => "hevc_amf",
                "hevc_qsv" if hardware && !yuv444 => "hevc_qsv",
                "hevc_mf" if hardware && !yuv444 && !hdr10 => "hevc_mf",
                _ => "libx265",
            };
            match name {
                "libx265" => (
                    name,
                    "avi",
                    match (yuv444, hdr10) {
                        (true, true) => "yuv444p10le",
                        (true, false) => "yuv444p",
                        (false, true) => "yuv420p10le",
                        (false, false) => "yuv420p",
                    },
                    &[
                        "-preset",
                        "ultrafast",
                        "-tune",
                        "zerolatency",
                        "-x265-params",
                        "repeat-headers=1",
                    ],
                ),
                "hevc_nvenc" => (
                    name,
                    "avi",
                    match (yuv444, hdr10) {
                        (true, true) => "yuv444p16le",
                        (true, false) => "yuv444p",
                        (false, true) => "p010le",
                        (false, false) => "nv12",
                    },
                    &[
                        "-profile:v",
                        if yuv444 {
                            "rext"
                        } else if hdr10 {
                            "main10"
                        } else {
                            "main"
                        },
                        "-preset",
                        "p1",
                        "-tune",
                        "ull",
                        "-zerolatency",
                        "1",
                    ],
                ),
                "hevc_amf" => (
                    name,
                    "avi",
                    if hdr10 { "p010le" } else { "nv12" },
                    &[
                        "-usage",
                        "ultralowlatency",
                        "-profile:v",
                        if hdr10 { "main10" } else { "main" },
                    ],
                ),
                "hevc_qsv" => (
                    name,
                    "avi",
                    if hdr10 { "p010le" } else { "nv12" },
                    &[
                        "-async_depth",
                        "1",
                        "-profile:v",
                        if hdr10 { "main10" } else { "main" },
                    ],
                ),
                _ => (name, "avi", "nv12", &[]),
            }
        }
        VideoCodec::Av1 => {
            let software = if hdr10 { "yuv420p10le" } else { "yuv420p" };
            let hardware_format = if hdr10 { "p010le" } else { "nv12" };
            match (hardware, yuv444, caps.av1_encoder.as_deref()) {
                (_, true, _) | (_, false, Some("libaom-av1")) => (
                    "libaom-av1",
                    "ivf",
                    if hdr10 { "yuv444p10le" } else { "yuv444p" },
                    &[
                        "-usage",
                        "realtime",
                        "-cpu-used",
                        "8",
                        "-lag-in-frames",
                        "0",
                    ],
                ),
                (true, false, Some("av1_amf")) => (
                    "av1_amf",
                    "ivf",
                    hardware_format,
                    &["-usage", "ultralowlatency"],
                ),
                (true, false, Some("av1_nvenc")) => (
                    "av1_nvenc",
                    "ivf",
                    hardware_format,
                    &["-preset", "p1", "-tune", "ull", "-zerolatency", "1"],
                ),
                (true, false, Some("av1_qsv")) => {
                    ("av1_qsv", "ivf", hardware_format, &["-async_depth", "1"])
                }
                _ => (
                    "libsvtav1",
                    "ivf",
                    software,
                    &[
                        "-preset",
                        "11",
                        // SVT-AV1 3.x 仅在显式 rc=2 时启用低延迟 CBR；不要同时传 -maxrate，
                        // 否则 FFmpeg 会把 max_bit_rate 传给 SVT-AV1 并因非 CRF 模式被拒绝。
                        "-svtav1-params",
                        "pred-struct=1:lookahead=0:rc=2",
                    ],
                ),
            }
        }
    };
    let bitrate = format!("{bitrate_kbps}k");
    let gop = (fps.clamp(15, 60) / 2).max(15).to_string();
    let mut args = [
        "-c:v",
        name,
        "-pix_fmt",
        pixel_format,
        "-b:v",
        &bitrate,
        "-g",
        &gop,
    ]
    .into_iter()
    .chain(tuning.iter().copied())
    .map(str::to_owned)
    .collect::<Vec<_>>();
    if profile.codec != VideoCodec::Av1 {
        args.extend(["-bf", "0"].map(str::to_owned));
    }
    if hdr10 {
        args.extend(
            [
                "-color_primaries",
                "bt2020",
                "-color_trc",
                "smpte2084",
                "-colorspace",
                "bt2020nc",
            ]
            .map(str::to_owned),
        );
    }
    (name.into(), args, muxer)
}

/// 切分器输出的编码帧及其随机访问标记。
#[derive(Debug, Clone)]
pub struct EncodedAccessUnit {
    pub data: Bytes,
    pub is_keyframe: bool,
    pub produced_at: Instant,
}

/// 流式解析 FFmpeg 的 AVI 输出，按块长度交付帧，无需等待下一帧的起始码。
#[derive(Default)]
pub struct AviFrameSplitter {
    buf: BytesMut,
    skip_remaining: usize,
    invalid: bool,
}

impl AviFrameSplitter {
    pub fn push_bytes(&mut self, chunk: &[u8]) -> Vec<Bytes> {
        let mut frames = Vec::new();
        if self.invalid {
            return frames;
        }
        self.buf.extend_from_slice(chunk);
        loop {
            let skip = self.skip_remaining.min(self.buf.len());
            self.buf.advance(skip);
            self.skip_remaining -= skip;
            if self.buf.len() < 8 {
                break;
            }
            let id = &self.buf[..4];
            let size = u32::from_le_bytes(self.buf[4..8].try_into().unwrap()) as usize;
            if matches!(id, b"LIST" | b"RIFF") {
                if self.buf.len() < 12 {
                    break;
                }
                // 非可寻址管道的外层长度通常为 0xffffffff，直接解析子块。
                if matches!(&self.buf[8..12], b"AVI " | b"AVIX" | b"movi") {
                    self.buf.advance(12);
                    continue;
                }
            }
            if matches!(id, b"00dc" | b"00db") {
                if size > 64 * 1024 * 1024 {
                    self.invalid = true;
                    self.buf.clear();
                    break;
                }
                if self.buf.len() < 8 + size {
                    break;
                }
                self.buf.advance(8);
                if size != 0 {
                    frames.push(self.buf.split_to(size).freeze());
                }
                self.skip_remaining = size & 1;
            } else {
                self.buf.advance(8);
                self.skip_remaining = size.saturating_add(size & 1);
            }
        }
        frames
    }
}

fn h264_is_keyframe(data: &[u8]) -> bool {
    data.windows(5)
        .any(|nal| nal[..4] == [0, 0, 0, 1] && nal[4] & 0x1f == 5)
}

fn avi_h264_splitter() -> impl FnMut(&[u8]) -> Vec<Bytes> {
    let mut avi = AviFrameSplitter::default();
    let mut assembler = H264AccessUnitSplitter::default();
    move |chunk| {
        avi.push_bytes(chunk)
            .into_iter()
            .filter_map(|payload| assembler.pack_frame(&payload))
            .collect()
    }
}

/// 基础 H.264 Annex-B 切分器的简称。
pub type AnnexBSplitter = H264AccessUnitSplitter;

/// 统一的多编码格式管线，现有 H.264 接口仍可直接使用。
pub struct VideoEncoder(H264EncoderPipe);

impl VideoEncoder {
    /// 使用基础 H.264 配置启动编码。
    pub fn spawn(
        ffmpeg_path: &str,
        encoder: ResolvedEncoder,
        params: EncoderParams,
    ) -> Result<(Self, mpsc::Receiver<EncodedAccessUnit>), String> {
        Self::spawn_with_profile(
            ffmpeg_path,
            encoder,
            params,
            VideoEncodeProfile::default(),
            &HostCodecCapabilities::default(),
        )
    }

    /// 启动指定格式的 FFmpeg 管线（默认 BGRA 输入）。子进程开始处理首帧后发生的错误通过管道关闭通知调用者。
    pub fn spawn_with_profile(
        ffmpeg_path: &str,
        encoder: ResolvedEncoder,
        params: EncoderParams,
        profile: VideoEncodeProfile,
        caps: &HostCodecCapabilities,
    ) -> Result<(Self, mpsc::Receiver<EncodedAccessUnit>), String> {
        Self::spawn_with_profile_and_input(
            ffmpeg_path,
            encoder,
            params,
            profile,
            caps,
            InputPixelFormat::Bgra,
        )
    }

    /// 启动指定格式与原始输入像素格式（BGRA 或 NV12）的 FFmpeg 管线。
    pub fn spawn_with_profile_and_input(
        ffmpeg_path: &str,
        encoder: ResolvedEncoder,
        params: EncoderParams,
        profile: VideoEncodeProfile,
        caps: &HostCodecCapabilities,
        input_format: InputPixelFormat,
    ) -> Result<(Self, mpsc::Receiver<EncodedAccessUnit>), String> {
        Self::spawn_with_profile_input_and_quality(
            ffmpeg_path,
            encoder,
            params,
            profile,
            caps,
            input_format,
            EncoderQualityLevel::Speed,
        )
    }

    pub fn spawn_with_profile_input_and_quality(
        ffmpeg_path: &str,
        encoder: ResolvedEncoder,
        params: EncoderParams,
        profile: VideoEncodeProfile,
        caps: &HostCodecCapabilities,
        input_format: InputPixelFormat,
        quality: EncoderQualityLevel,
    ) -> Result<(Self, mpsc::Receiver<EncodedAccessUnit>), String> {
        if input_format == InputPixelFormat::Nv12 && !profile_supports_nv12_input(profile) {
            return Err(format!(
                "编码配置 {profile:?} 不支持 NV12 输入，需要 BGRA 原始帧"
            ));
        }
        if profile != VideoEncodeProfile::default()
            && (!caps.supported_codecs.contains(&profile.codec)
                || (profile.chroma == ChromaSubsampling::Yuv444 && !caps.supports_yuv444)
                || (profile.color_depth == ColorDepth::Bit10Hdr10 && !caps.supports_hdr10))
        {
            return Err(format!("FFmpeg 未报告所需的编码能力：{profile:?}"));
        }
        let args = build_profile_ffmpeg_args_with_quality(
            profile,
            encoder,
            caps,
            params.fps,
            params.bitrate_kbps,
            quality,
        );
        let keyframe = |unit: &EncodedAccessUnit| unit.is_keyframe;
        let (pipe, units) = match profile.codec {
            VideoCodec::H264 => {
                let mut split = avi_h264_splitter();
                H264EncoderPipe::spawn_pipe(
                    ffmpeg_path,
                    encoder,
                    params,
                    input_format,
                    args,
                    move |chunk| {
                        split(chunk)
                            .into_iter()
                            .map(|data| EncodedAccessUnit {
                                is_keyframe: h264_is_keyframe(&data),
                                data,
                                produced_at: Instant::now(),
                            })
                            .collect()
                    },
                    keyframe,
                )?
            }
            VideoCodec::H265 => {
                let mut avi = AviFrameSplitter::default();
                let mut splitter = HevcAnnexBSplitter::default();
                H264EncoderPipe::spawn_pipe(
                    ffmpeg_path,
                    encoder,
                    params,
                    input_format,
                    args,
                    move |chunk| {
                        avi.push_bytes(chunk)
                            .into_iter()
                            .flat_map(|payload| {
                                let mut units = splitter.push_bytes(&payload);
                                units.extend(splitter.flush());
                                units
                            })
                            .collect()
                    },
                    keyframe,
                )?
            }
            VideoCodec::Av1 => {
                let mut splitter = IvfFrameSplitter::default();
                H264EncoderPipe::spawn_pipe(
                    ffmpeg_path,
                    encoder,
                    params,
                    input_format,
                    args,
                    move |chunk| splitter.push_bytes(chunk),
                    keyframe,
                )?
            }
        };
        Ok((Self(pipe), units))
    }

    /// 写入一帧与当前 `input_format()` 匹配的紧密排列像素数据（BGRA 或 NV12）。
    pub fn write_frame(&mut self, frame_bytes: &[u8]) -> Result<(), String> {
        self.0.write_frame(frame_bytes)
    }

    /// 返回当前编码管道期望的原始输入像素格式。
    pub fn input_format(&self) -> InputPixelFormat {
        self.0.input_format()
    }

    /// 返回「编码输出队列曾丢弃访问单元」共享标志（供上层触发关键帧恢复并门控 P 帧）。
    pub fn dropped_frame_flag(&self) -> Arc<AtomicBool> {
        self.0.dropped_frame_flag()
    }
}

/// 缓存 HEVC 参数集，将多切片图像合并为一个 Annex-B 访问单元。
#[derive(Default)]
pub struct HevcAnnexBSplitter {
    buf: Vec<u8>,
    parameter_sets: [Vec<u8>; 3],
    pending: BytesMut,
    keyframe: Option<bool>,
}

impl HevcAnnexBSplitter {
    /// 接收任意边界的字节块，保留最后一个未收完的 NAL。
    pub fn push_bytes(&mut self, chunk: &[u8]) -> Vec<EncodedAccessUnit> {
        self.buf.extend_from_slice(chunk);
        let mut units = Vec::new();
        let Some(mut start) = find_start_code(&self.buf, 0) else {
            self.buf.drain(..self.buf.len().saturating_sub(3));
            return units;
        };
        while let Some(next) = find_start_code(&self.buf, start.offset + start.len) {
            let nal = self.buf[start.offset + start.len..next.offset].to_vec();
            units.extend(self.consume(&nal));
            start = next;
        }
        self.buf.drain(..start.offset);
        units
    }

    /// 流结束时处理最后一个 NAL 并输出末帧。
    pub fn flush(&mut self) -> Vec<EncodedAccessUnit> {
        let tail = std::mem::take(&mut self.buf);
        let mut units = Vec::new();
        if let Some(start) = find_start_code(&tail, 0) {
            units.extend(self.consume(&tail[start.offset + start.len..]));
        }
        units.extend(self.take_unit());
        units
    }

    /// 通过 AUD、前缀 NAL 或首切片标志辨认访问单元边界。
    fn consume(&mut self, nal: &[u8]) -> Option<EncodedAccessUnit> {
        if nal.len() < 3 {
            return None;
        }
        let kind = (nal[0] >> 1) & 0x3f;
        match kind {
            32..=34 => {
                let finished = self.take_unit();
                self.parameter_sets[(kind - 32) as usize] = nal.to_vec();
                finished
            }
            35 => self.take_unit(),
            0..=31 => {
                if nal[2] & 0x80 == 0 {
                    if self.keyframe.is_some() {
                        push_annexb_nalu(&mut self.pending, nal);
                    }
                    return None;
                }
                let finished = self.take_unit();
                self.keyframe = Some((16..=21).contains(&kind));
                push_annexb_nalu(&mut self.pending, nal);
                finished
            }
            39 | 40 => {
                let finished = if kind == 39 { self.take_unit() } else { None };
                push_annexb_nalu(&mut self.pending, nal);
                finished
            }
            _ => None,
        }
    }

    /// 在关键帧的前缀 SEI 和图像切片之前写入缓存的 VPS、SPS、PPS。
    fn take_unit(&mut self) -> Option<EncodedAccessUnit> {
        let is_keyframe = self.keyframe.take()?;
        let data = if is_keyframe {
            let mut data = BytesMut::new();
            for parameter_set in self.parameter_sets.iter().filter(|set| !set.is_empty()) {
                push_annexb_nalu(&mut data, parameter_set);
            }
            data.extend_from_slice(&self.pending.split());
            data.freeze()
        } else {
            self.pending.split().freeze()
        };
        Some(EncodedAccessUnit {
            data,
            is_keyframe,
            produced_at: Instant::now(),
        })
    }
}

/// 去掉 IVF 容器头与逐帧头，输出原始 AV1 OBU 时序单元。
#[derive(Default)]
pub struct IvfFrameSplitter {
    buf: BytesMut,
    header_read: bool,
    invalid: bool,
    reduced_header: bool,
}

impl IvfFrameSplitter {
    /// 跨块解析 IVF。无效头或不合理的帧长度会终止切分。
    pub fn push_bytes(&mut self, chunk: &[u8]) -> Vec<EncodedAccessUnit> {
        const MAX_FRAME_SIZE: usize = 64 * 1024 * 1024;
        let mut units = Vec::new();
        if self.invalid {
            return units;
        }
        self.buf.extend_from_slice(chunk);
        if !self.header_read {
            if self.buf.len() < 32 {
                return units;
            }
            if &self.buf[..8] != b"DKIF\0\0\x20\0" || &self.buf[8..12] != b"AV01" {
                self.invalid = true;
                self.buf.clear();
                return units;
            }
            self.buf.advance(32);
            self.header_read = true;
        }
        while self.buf.len() >= 12 {
            let size = u32::from_le_bytes(self.buf[..4].try_into().unwrap()) as usize;
            if size == 0 || size > MAX_FRAME_SIZE {
                self.invalid = true;
                self.buf.clear();
                break;
            }
            if self.buf.len() < 12 + size {
                break;
            }
            self.buf.advance(12);
            let data = self.buf.split_to(size).freeze();
            let is_keyframe = self.is_keyframe(&data);
            units.push(EncodedAccessUnit {
                data,
                is_keyframe,
                produced_at: Instant::now(),
            });
        }
        units
    }

    /// 从带长度字段的 OBU 识别带解码配置且可独立显示的 AV1 关键帧。
    fn is_keyframe(&mut self, mut data: &[u8]) -> bool {
        let mut has_sequence_header = false;
        while let Some((&header, rest)) = data.split_first() {
            if header & 0x82 != 0x02 {
                return false;
            }
            let Some(rest) = rest.get(usize::from(header & 4 != 0)..) else {
                return false;
            };
            let Some((size, rest)) = read_obu_size(rest) else {
                return false;
            };
            let Some((body, next)) = rest.split_at_checked(size) else {
                return false;
            };
            if let Some(&first) = body.first() {
                match (header >> 3) & 0x0f {
                    1 => {
                        self.reduced_header = first & 0x08 != 0;
                        has_sequence_header = true;
                    }
                    3 | 6 => {
                        return has_sequence_header
                            && (self.reduced_header || first & 0xf0 == 0x10);
                    }
                    _ => {}
                }
            }
            data = next;
        }
        false
    }
}

/// 读取 AV1 OBU 的 LEB128 长度字段。
fn read_obu_size(data: &[u8]) -> Option<(usize, &[u8])> {
    let mut size = 0u64;
    for (index, &byte) in data.iter().take(8).enumerate() {
        size |= u64::from(byte & 0x7f) << (index * 7);
        if byte & 0x80 == 0 {
            return Some((usize::try_from(size).ok()?, &data[index + 1..]));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_queue_retry_budget_gives_deltas_a_grace_window() {
        // P 帧从「0 重试立即丢弃」改为 15ms 宽限，吸收微突发；关键帧仍保留更长 50ms 预算。
        assert_eq!(output_queue_retry_budget(false), 15);
        assert_eq!(output_queue_retry_budget(true), 50);
    }

    fn avi_chunk(id: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut chunk = id.to_vec();
        chunk.extend((data.len() as u32).to_le_bytes());
        chunk.extend(data);
        if data.len() % 2 == 1 {
            chunk.push(0);
        }
        chunk
    }

    #[test]
    fn avi_emits_before_pad_or_next_header() {
        let mut avi = AviFrameSplitter::default();
        let frame = avi_chunk(b"00dc", b"abc");
        assert!(avi.push_bytes(&frame[..10]).is_empty());
        assert_eq!(avi.push_bytes(&frame[10..11]), [Bytes::from_static(b"abc")]);
        assert!(avi.push_bytes(&frame[11..]).is_empty());
    }

    #[test]
    fn avi_skips_metadata_padding_and_empty_frames_across_reads() {
        let mut stream = b"RIFF\xff\xff\xff\xffAVI ".to_vec();
        stream.extend(avi_chunk(b"LIST", b"hdrl00dc\x01\0\0\0x"));
        stream.extend(avi_chunk(b"JUNK", b"12345"));
        stream.extend(avi_chunk(b"LIST", b"INFOfoo"));
        stream.extend(b"LIST\xff\xff\xff\xffmovi");
        stream.extend(avi_chunk(b"00dc", b""));
        stream.extend(avi_chunk(b"00dc", b"abc"));
        stream.extend(avi_chunk(b"idx1", b"index"));
        stream.extend(b"RIFF\xff\xff\xff\xffAVIXLIST\xff\xff\xff\xffmovi");
        stream.extend(avi_chunk(b"00db", b"abcd"));
        for n in [1, 3, stream.len()] {
            let mut avi = AviFrameSplitter::default();
            let frames: Vec<_> = stream
                .chunks(n)
                .flat_map(|chunk| avi.push_bytes(chunk))
                .collect();
            assert_eq!(
                frames,
                [Bytes::from_static(b"abc"), Bytes::from_static(b"abcd")]
            );
        }
    }

    #[test]
    fn avi_rejects_oversized_frames() {
        let mut avi = AviFrameSplitter::default();
        assert!(avi.push_bytes(b"00dc\x01\0\0\x04").is_empty());
        assert!(avi.invalid && avi.buf.is_empty());
        assert!(avi.push_bytes(&avi_chunk(b"00dc", b"data")).is_empty());
    }

    #[test]
    fn avi_flush_preserves_parameter_sets_for_next_idr() {
        let mut split = avi_h264_splitter();
        let headers = b"\0\0\0\x01\x67\x42\0\0\0\x01\x68\xce";
        for tail in [1, 2] {
            let mut expected = headers.to_vec();
            expected.extend([0, 0, 0, 1, 0x65, 0x88, tail]);
            let payload = if tail == 1 {
                &expected[..]
            } else {
                &expected[headers.len()..]
            };
            assert_eq!(split(&avi_chunk(b"00dc", payload)), [Bytes::from(expected)]);
        }
    }

    #[test]
    fn avi_h264_groups_all_slices_of_one_frame_into_single_au() {
        let mut split = avi_h264_splitter();
        let mut idr = Vec::new();
        idr.extend_from_slice(&[0, 0, 0, 1, 0x67, 0x42, 0xE0, 0x1F]);
        idr.extend_from_slice(&[0, 0, 0, 1, 0x68, 0xCE, 0x3C, 0x80]);
        for slice in 0u8..3 {
            idr.extend_from_slice(&[0, 0, 0, 1, 0x65, 0x88, slice, 0xAA]);
        }
        let frames = split(&avi_chunk(b"00dc", &idr));
        assert_eq!(frames.len(), 1, "multi-slice IDR frame must stay one access unit");
        assert_eq!(frames[0].windows(4).filter(|w| **w == [0, 0, 0, 1]).count(), 5);
        assert_eq!(frames[0].windows(2).filter(|w| **w == [0x65, 0x88]).count(), 3);

        let mut p = Vec::new();
        for slice in 0u8..3 {
            p.extend_from_slice(&[0, 0, 0, 1, 0x41, 0x9A, slice, 0xBB]);
        }
        let frames = split(&avi_chunk(b"00dc", &p));
        assert_eq!(frames.len(), 1, "multi-slice P frame must stay one access unit");
        assert!(!h264_is_keyframe(&frames[0]));
        assert_eq!(frames[0].windows(2).filter(|w| **w == [0x41, 0x9A]).count(), 3);
    }

    #[test]
    fn computes_macroblock_aligned_scaled_dimensions() {
        assert_eq!(compute_output_dimensions(2560, 1440, 1920), (1920, 1080));
        assert_eq!(compute_output_dimensions(1921, 1081, 0), (1920, 1080));
        assert_eq!(compute_output_dimensions(1366, 768, 1920), (1360, 768));
        // Windows 150% DPI 虚拟化下的 2560x1600 -> 1706x1066 必须对齐（宽 16、高 8）
        assert_eq!(compute_output_dimensions(1706, 1066, 1920), (1696, 1064));
        for (w, h) in [(1706, 1066), (1366, 768), (1921, 1081), (2559, 1599)] {
            let (ow, oh) = compute_output_dimensions(w, h, 1920);
            assert_eq!(ow % 16, 0, "width {ow} not 16-aligned for {w}x{h}");
            assert_eq!(oh % 8, 0, "height {oh} not 8-aligned for {w}x{h}");
        }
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

    fn full_caps() -> HostCodecCapabilities {
        HostCodecCapabilities {
            supported_codecs: vec![VideoCodec::H264, VideoCodec::H265, VideoCodec::Av1],
            supports_yuv444: true,
            supports_hdr10: true,
            hevc_encoder: Some("hevc_nvenc".into()),
            av1_encoder: Some("av1_nvenc".into()),
        }
    }

    fn option<'a>(args: &'a [String], name: &str) -> &'a str {
        args.windows(2).find(|pair| pair[0] == name).unwrap()[1].as_str()
    }

    #[test]
    fn profile_reuses_standard_h264_encoder_args() {
        let (label, args, muxer) = build_profile_ffmpeg_args(
            VideoEncodeProfile::default(),
            ResolvedEncoder::Qsv,
            &full_caps(),
            30,
            4000,
        );
        assert_eq!(label, ResolvedEncoder::Qsv.label());
        assert_eq!(muxer, "avi");
        assert_eq!(args, h264_encoder_args(ResolvedEncoder::Qsv, 30, 4000));
    }

    #[test]
    fn profile_selects_h264_444_hardware_and_software() {
        let profile = VideoEncodeProfile {
            chroma: ChromaSubsampling::Yuv444,
            ..Default::default()
        };
        for (fallback, name, h264_profile) in [
            (ResolvedEncoder::Nvenc, "h264_nvenc", "high444p"),
            (ResolvedEncoder::Amf, "libx264", "high444"),
        ] {
            let (_, args, muxer) =
                build_profile_ffmpeg_args(profile, fallback, &full_caps(), 30, 4000);
            assert_eq!(muxer, "avi");
            assert_eq!(option(&args, "-c:v"), name);
            assert_eq!(option(&args, "-pix_fmt"), "yuv444p");
            assert_eq!(option(&args, "-profile:v"), h264_profile);
        }
    }

    #[test]
    fn profile_configures_hevc_hdr10_pixel_format_and_color_tags() {
        let profile = VideoEncodeProfile {
            codec: VideoCodec::H265,
            color_depth: ColorDepth::Bit10Hdr10,
            ..Default::default()
        };
        for (fallback, name, pix_fmt) in [
            (ResolvedEncoder::Nvenc, "hevc_nvenc", "p010le"),
            (ResolvedEncoder::X264, "libx265", "yuv420p10le"),
        ] {
            let mut caps = full_caps();
            caps.hevc_encoder = Some(name.to_string());
            let (_, args, muxer) =
                build_profile_ffmpeg_args(profile, fallback, &caps, 30, 4000);
            assert_eq!(muxer, "avi");
            assert_eq!(option(&args, "-c:v"), name);
            assert_eq!(option(&args, "-pix_fmt"), pix_fmt);
            assert_eq!(option(&args, "-color_primaries"), "bt2020");
            assert_eq!(option(&args, "-color_trc"), "smpte2084");
            assert_eq!(option(&args, "-colorspace"), "bt2020nc");
        }
    }

    #[test]
    fn profile_configures_av1_ivf_with_hdr10() {
        let profile = VideoEncodeProfile {
            codec: VideoCodec::Av1,
            color_depth: ColorDepth::Bit10Hdr10,
            ..Default::default()
        };
        for (fallback, name, pix_fmt) in [
            (ResolvedEncoder::Qsv, "av1_qsv", "p010le"),
            (ResolvedEncoder::X264, "libsvtav1", "yuv420p10le"),
        ] {
            let mut caps = full_caps();
            caps.av1_encoder = Some(name.to_string());
            let (_, args, muxer) =
                build_profile_ffmpeg_args(profile, fallback, &caps, 30, 4000);
            assert_eq!(muxer, "ivf");
            assert_eq!(option(&args, "-c:v"), name);
            assert_eq!(option(&args, "-pix_fmt"), pix_fmt);
            assert_eq!(option(&args, "-color_trc"), "smpte2084");
        }
    }

    #[test]
    fn libsvtav1_uses_explicit_cbr_mode_without_maxrate_conflict() {
        let profile = VideoEncodeProfile {
            codec: VideoCodec::Av1,
            ..Default::default()
        };
        let mut caps = full_caps();
        caps.av1_encoder = Some("libsvtav1".to_string());
        let (name, args, muxer) =
            build_profile_ffmpeg_args(profile, ResolvedEncoder::X264, &caps, 30, 4000);
        assert_eq!(name, "libsvtav1");
        assert_eq!(muxer, "ivf");
        assert_eq!(option(&args, "-b:v"), "4000k");
        let params = option(&args, "-svtav1-params");
        assert!(params.contains("rc=2"), "params={params}");
        assert!(params.contains("pred-struct=1"));
        assert!(params.contains("lookahead=0"));
        assert!(!args.iter().any(|arg| arg == "-maxrate"));
    }

    #[test]
    fn hevc_groups_slices_and_prepends_parameter_sets_to_each_irap() {
        let nals = [
            (32, 0x80),
            (33, 0x80),
            (34, 0x80),
            (39, 0x80),
            (16, 0x80),
            (16, 0x40),
            (40, 0x80),
            (1, 0x80),
            (35, 0x80),
            (21, 0x80),
        ];
        let mut stream = Vec::new();
        for (i, (kind, first_slice)) in nals.into_iter().enumerate() {
            stream.extend_from_slice(if i.is_multiple_of(2) {
                &[0, 0, 1][..]
            } else {
                &[0, 0, 0, 1][..]
            });
            stream.extend_from_slice(&[kind << 1, 1, first_slice]);
        }
        let mut splitter = HevcAnnexBSplitter::default();
        let mut frames: Vec<_> = stream
            .chunks(2)
            .flat_map(|chunk| splitter.push_bytes(chunk))
            .collect();
        frames.extend(splitter.flush());
        assert_eq!(
            frames
                .iter()
                .map(|frame| frame.is_keyframe)
                .collect::<Vec<_>>(),
            [true, false, true]
        );
        let kinds = |frame: &EncodedAccessUnit| {
            frame
                .data
                .as_chunks::<7>()
                .0
                .iter()
                .map(|nalu| nalu[4] >> 1)
                .collect::<Vec<_>>()
        };
        assert_eq!(kinds(&frames[0]), [32, 33, 34, 39, 16, 16, 40]);
        assert_eq!(kinds(&frames[1]), [1]);
        assert_eq!(kinds(&frames[2]), [32, 33, 34, 21]);
        assert!(splitter.flush().is_empty());
    }

    #[test]
    fn ivf_strips_headers_at_arbitrary_boundaries_and_marks_av1_keyframes() {
        let key = [0x12, 0, 0x0a, 1, 0, 0x32, 1, 0x10];
        let delta = [0x32, 1, 0x30];
        let mut stream = b"DKIF\0\0\x20\0AV01".to_vec();
        stream.resize(32, 0);
        for payload in [&key[..], &delta, &key] {
            stream.extend_from_slice(&(payload.len() as u32).to_le_bytes());
            stream.extend_from_slice(&123u64.to_le_bytes());
            stream.extend_from_slice(payload);
        }
        let mut splitter = IvfFrameSplitter::default();
        let frames: Vec<_> = stream
            .chunks(3)
            .flat_map(|chunk| splitter.push_bytes(chunk))
            .collect();
        assert_eq!(frames.len(), 3);
        for (frame, (payload, is_keyframe)) in
            frames
                .iter()
                .zip([(&key[..], true), (&delta[..], false), (&key[..], true)])
        {
            assert_eq!(frame.data.as_ref(), payload);
            assert_eq!(frame.is_keyframe, is_keyframe);
        }
        let mut splitter = IvfFrameSplitter::default();
        assert!(splitter.push_bytes(&[0; 32]).is_empty());
        assert!(splitter.push_bytes(&stream).is_empty());
    }

    #[test]
    fn input_pixel_format_names_sizes_and_capture_conversion() {
        use crate::capture::FramePixelFormat;

        assert_eq!(InputPixelFormat::default(), InputPixelFormat::Bgra);
        assert_eq!(InputPixelFormat::Bgra.ffmpeg_name(), "bgra");
        assert_eq!(InputPixelFormat::Nv12.ffmpeg_name(), "nv12");
        assert_eq!(
            InputPixelFormat::from(FramePixelFormat::Bgra),
            InputPixelFormat::Bgra
        );
        assert_eq!(
            InputPixelFormat::from(FramePixelFormat::Nv12),
            InputPixelFormat::Nv12
        );

        assert_eq!(
            InputPixelFormat::Bgra.frame_byte_len(1920, 1080),
            Some(1920 * 1080 * 4)
        );
        assert_eq!(
            InputPixelFormat::Nv12.frame_byte_len(1920, 1080),
            Some(1920 * 1080 * 3 / 2)
        );
        assert_eq!(InputPixelFormat::Bgra.frame_byte_len(0, 1080), None);
        assert_eq!(InputPixelFormat::Nv12.frame_byte_len(1921, 1080), None);
        assert_eq!(InputPixelFormat::Nv12.frame_byte_len(1920, 1081), None);
    }

    #[test]
    fn profile_supports_nv12_input_only_for_8bit_yuv420() {
        for codec in [VideoCodec::H264, VideoCodec::H265, VideoCodec::Av1] {
            assert!(profile_supports_nv12_input(VideoEncodeProfile {
                codec,
                chroma: ChromaSubsampling::Yuv420,
                color_depth: ColorDepth::Bit8,
            }));
            assert!(!profile_supports_nv12_input(VideoEncodeProfile {
                codec,
                chroma: ChromaSubsampling::Yuv444,
                color_depth: ColorDepth::Bit8,
            }));
            assert!(!profile_supports_nv12_input(VideoEncodeProfile {
                codec,
                chroma: ChromaSubsampling::Yuv420,
                color_depth: ColorDepth::Bit10Hdr10,
            }));
            assert!(!profile_supports_nv12_input(VideoEncodeProfile {
                codec,
                chroma: ChromaSubsampling::Yuv444,
                color_depth: ColorDepth::Bit10Hdr10,
            }));
        }
    }

    #[test]
    fn build_input_ffmpeg_args_handles_bgra_nv12_and_gpu_prescaled_bypass() {
        let gpu_scaled_nv12 = EncoderParams {
            src_width: 1920,
            src_height: 1080,
            out_width: 1920,
            out_height: 1080,
            fps: 60,
            bitrate_kbps: 6000,
        };
        let nv12_args = build_input_ffmpeg_args(gpu_scaled_nv12, InputPixelFormat::Nv12);
        assert_eq!(option(&nv12_args, "-pix_fmt"), "nv12");
        assert_eq!(option(&nv12_args, "-color_range"), "tv");
        assert_eq!(option(&nv12_args, "-colorspace"), "bt709");
        assert_eq!(option(&nv12_args, "-s:v"), "1920x1080");
        assert_eq!(option(&nv12_args, "-r"), "60");
        assert_eq!(option(&nv12_args, "-i"), "pipe:0");
        // 输入侧颜色标记必须位于 `-i pipe:0` 之前；输出侧（编码器）颜色标记位于其后。
        let input_pos = nv12_args.iter().position(|a| a == "-i").unwrap();
        let first_color_range_pos = nv12_args.iter().position(|a| a == "-color_range").unwrap();
        let last_color_range_pos = nv12_args.iter().rposition(|a| a == "-color_range").unwrap();
        assert!(first_color_range_pos < input_pos);
        assert!(last_color_range_pos > input_pos);
        assert_eq!(option(&nv12_args, "-color_primaries"), "bt709");
        assert_eq!(option(&nv12_args, "-color_trc"), "bt709");
        // GPU 已缩放到目标尺寸时不得注入 `-vf scale`
        assert!(!nv12_args.iter().any(|a| a == "-vf"));

        // FFmpeg 负责缩放的 BGRA 输入（输入侧不声明，输出侧显式声明 BT.709 有限范围）
        let ffmpeg_scaled_bgra = EncoderParams {
            src_width: 2560,
            src_height: 1440,
            out_width: 1920,
            out_height: 1080,
            fps: 30,
            bitrate_kbps: 4000,
        };
        let bgra_args = build_input_ffmpeg_args(ffmpeg_scaled_bgra, InputPixelFormat::Bgra);
        assert_eq!(option(&bgra_args, "-pix_fmt"), "bgra");
        let bgra_input_pos = bgra_args.iter().position(|a| a == "-i").unwrap();
        let bgra_color_range_pos = bgra_args.iter().position(|a| a == "-color_range").unwrap();
        assert!(bgra_color_range_pos > bgra_input_pos);
        assert_eq!(option(&bgra_args, "-colorspace"), "bt709");
        assert_eq!(option(&bgra_args, "-color_primaries"), "bt709");
        assert_eq!(option(&bgra_args, "-color_trc"), "bt709");
        assert_eq!(option(&bgra_args, "-s:v"), "2560x1440");
        assert_eq!(option(&bgra_args, "-vf"), "scale=1920:1080");

        // FFmpeg 仍支持对未预缩放的 NV12 执行缩放
        let nv12_scaled_args = build_input_ffmpeg_args(ffmpeg_scaled_bgra, InputPixelFormat::Nv12);
        assert_eq!(option(&nv12_scaled_args, "-pix_fmt"), "nv12");
        assert_eq!(option(&nv12_scaled_args, "-vf"), "scale=1920:1080");
    }

    #[test]
    fn encoder_probe_candidates_respects_disabled_blacklist() {
        assert_eq!(
            encoder_probe_candidates(EncoderPreference::Auto, &[]),
            vec![
                ResolvedEncoder::Amf,
                ResolvedEncoder::Nvenc,
                ResolvedEncoder::Qsv,
                ResolvedEncoder::Mf,
                ResolvedEncoder::X264,
            ]
        );
        assert_eq!(
            encoder_probe_candidates(
                EncoderPreference::Auto,
                &[ResolvedEncoder::Amf, ResolvedEncoder::Mf]
            ),
            vec![
                ResolvedEncoder::Nvenc,
                ResolvedEncoder::Qsv,
                ResolvedEncoder::X264,
            ]
        );
        assert_eq!(
            encoder_probe_candidates(EncoderPreference::Amf, &[ResolvedEncoder::Amf]),
            vec![ResolvedEncoder::X264]
        );
        assert!(
            encoder_probe_candidates(EncoderPreference::X264, &[ResolvedEncoder::X264]).is_empty()
        );
        assert!(
            probe_encoder_excluding(
                "nonexistent-ffmpeg-binary",
                EncoderPreference::X264,
                &[ResolvedEncoder::X264],
            )
            .is_err()
        );
    }

    #[test]
    fn spawn_with_profile_and_input_rejects_nv12_for_yuv444_and_hdr10() {
        let params = EncoderParams {
            src_width: 1280,
            src_height: 720,
            out_width: 1280,
            out_height: 720,
            fps: 30,
            bitrate_kbps: 4000,
        };
        let caps = full_caps();
        for profile in [
            VideoEncodeProfile {
                codec: VideoCodec::H264,
                chroma: ChromaSubsampling::Yuv444,
                color_depth: ColorDepth::Bit8,
            },
            VideoEncodeProfile {
                codec: VideoCodec::H265,
                chroma: ChromaSubsampling::Yuv420,
                color_depth: ColorDepth::Bit10Hdr10,
            },
        ] {
            let err = VideoEncoder::spawn_with_profile_and_input(
                "nonexistent-ffmpeg-binary",
                ResolvedEncoder::Nvenc,
                params,
                profile,
                &caps,
                InputPixelFormat::Nv12,
            )
            .err()
            .expect("NV12 must be rejected for YUV444/HDR10 profiles");
            assert!(err.contains("NV12"));
        }
    }

    #[test]
    fn h264_and_profile_gop_clamped_to_half_second_15_to_30_frames() {
        for (fps, expected_gop) in [(120, "30"), (60, "30"), (30, "15"), (20, "15"), (10, "15")] {
            for enc in [
                ResolvedEncoder::Amf,
                ResolvedEncoder::Nvenc,
                ResolvedEncoder::Qsv,
                ResolvedEncoder::Mf,
                ResolvedEncoder::X264,
            ] {
                let args = h264_encoder_args(enc, fps, 4000);
                assert_eq!(option(&args, "-g"), expected_gop);
                if enc == ResolvedEncoder::X264 {
                    assert_eq!(option(&args, "-keyint_min"), expected_gop);
                }
            }
            let (_, hevc_args, _) = build_profile_ffmpeg_args(
                VideoEncodeProfile {
                    codec: VideoCodec::H265,
                    ..Default::default()
                },
                ResolvedEncoder::Nvenc,
                &full_caps(),
                fps,
                4000,
            );
            assert_eq!(option(&hevc_args, "-g"), expected_gop);
        }
    }

    #[test]
    fn quality_tier_maps_to_graded_presets_profiles_and_preserves_low_latency_flags() {
        assert_eq!(encoder_quality_level_for_tier(None), EncoderQualityLevel::Speed);
        assert_eq!(
            encoder_quality_level_for_tier(Some(QualityTier::Smooth)),
            EncoderQualityLevel::Speed
        );
        assert_eq!(
            encoder_quality_level_for_tier(Some(QualityTier::Hd)),
            EncoderQualityLevel::Speed
        );
        assert_eq!(
            encoder_quality_level_for_tier(Some(QualityTier::Qhd)),
            EncoderQualityLevel::Speed
        );
        assert_eq!(
            encoder_quality_level_for_tier(Some(QualityTier::Native)),
            EncoderQualityLevel::Speed
        );

        // NVENC: p1/baseline -> p2/main -> p3/high, always -tune ull -zerolatency 1 -bf 0
        for (level, preset, profile) in [
            (EncoderQualityLevel::Speed, "p1", "baseline"),
            (EncoderQualityLevel::Balanced, "p2", "main"),
            (EncoderQualityLevel::Quality, "p3", "high"),
        ] {
            let args = h264_encoder_args_for_quality(ResolvedEncoder::Nvenc, 60, 14600, level);
            assert_eq!(option(&args, "-preset"), preset);
            assert_eq!(option(&args, "-profile:v"), profile);
            assert_eq!(option(&args, "-tune"), "ull");
            assert_eq!(option(&args, "-zerolatency"), "1");
            assert_eq!(option(&args, "-bf"), "0");
        }

        // libx264: ultrafast/baseline -> superfast/main -> veryfast/high, always zerolatency & repeat-headers
        for (level, preset, profile) in [
            (EncoderQualityLevel::Speed, "ultrafast", "baseline"),
            (EncoderQualityLevel::Balanced, "superfast", "main"),
            (EncoderQualityLevel::Quality, "veryfast", "high"),
        ] {
            let args = h264_encoder_args_for_quality(ResolvedEncoder::X264, 60, 14600, level);
            assert_eq!(option(&args, "-preset"), preset);
            assert_eq!(option(&args, "-profile:v"), profile);
            assert_eq!(option(&args, "-tune"), "zerolatency");
            assert_eq!(option(&args, "-bf"), "0");
            assert_eq!(
                option(&args, "-x264-params"),
                "repeat-headers=1:colorprim=bt709:transfer=bt709:colormatrix=bt709"
            );
        }

        // QSV: veryfast/baseline -> faster/main -> medium/high
        for (level, preset, profile) in [
            (EncoderQualityLevel::Speed, "veryfast", "baseline"),
            (EncoderQualityLevel::Balanced, "faster", "main"),
            (EncoderQualityLevel::Quality, "medium", "high"),
        ] {
            let args = h264_encoder_args_for_quality(ResolvedEncoder::Qsv, 60, 14600, level);
            assert_eq!(option(&args, "-preset"), preset);
            assert_eq!(option(&args, "-profile:v"), profile);
            assert_eq!(option(&args, "-bf"), "0");
        }

        // AMF: speed/constrained_baseline -> balanced/main -> quality/high, always ultralowlatency
        for (level, quality_flag, profile) in [
            (EncoderQualityLevel::Speed, "speed", "constrained_baseline"),
            (EncoderQualityLevel::Balanced, "balanced", "main"),
            (EncoderQualityLevel::Quality, "quality", "high"),
        ] {
            let args = h264_encoder_args_for_quality(ResolvedEncoder::Amf, 60, 14600, level);
            assert_eq!(option(&args, "-quality"), quality_flag);
            assert_eq!(option(&args, "-profile:v"), profile);
            assert_eq!(option(&args, "-usage"), "ultralowlatency");
            assert_eq!(option(&args, "-bf"), "0");
            assert_eq!(option(&args, "-header_insertion_mode"), "idr");
        }
    }

    #[test]
    fn native_max_width_zero_preserves_unscaled_source_dimensions() {
        assert_eq!(compute_output_dimensions(3840, 2160, 0), (3840, 2160));
        assert_eq!(compute_output_dimensions(2560, 1440, 0), (2560, 1440));
        assert_eq!(compute_output_dimensions(1920, 1080, 0), (1920, 1080));
    }
}
