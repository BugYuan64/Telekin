//! Windows WASAPI Loopback 系统音频采集与 Opus 低延迟编码模块。
//!
//! 职责：
//! - 使用 Windows WASAPI Loopback 捕获默认播放设备的实时系统音频混合流；
//! - 将原始 PCM 经 FFmpeg `libopus` 编码为低延迟 48kHz 立体声 20ms Ogg/Opus 流；
//! - 从 Ogg 页拆出 20 毫秒 Opus 裸包，经 Tokio 有界通道交给 WebRTC 会话写入音轨。
//!
//! WASAPI 和 COM 调用集中在专用采集线程，音轨和运行期开关由会话层管理。

#[cfg(windows)]
use std::io::Read;
#[cfg(windows)]
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(windows)]
use std::sync::mpsc as std_mpsc;
use std::thread;
#[cfg(windows)]
use std::time::Duration;

use bytes::Bytes;
use tokio::sync::mpsc;
#[cfg(windows)]
use tracing::{debug, warn};

#[cfg(windows)]
const AUDIO_RETRY_DELAY: Duration = Duration::from_secs(2);

/// 持有系统音频采集线程及停止信号，析构时通知线程清理 FFmpeg 并等待线程退出。
pub struct SystemAudioPipeline {
    stop_flag: Arc<AtomicBool>,
    capture_thread: Option<thread::JoinHandle<()>>,
    #[cfg(windows)]
    stop_tx: std_mpsc::Sender<()>,
}

impl SystemAudioPipeline {
    /// 启动采集线程并返回管线句柄及接收 20 毫秒 Opus 裸包的通道。
    /// WASAPI 或 FFmpeg 失败时延迟关闭输出通道，限制会话层重启频率。
    pub fn start(ffmpeg_path: String) -> Result<(Self, mpsc::Receiver<Bytes>), String> {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel::<Bytes>(16);
        let thread_stop = Arc::clone(&stop_flag);

        #[cfg(windows)]
        let (stop_tx, stop_rx) = std_mpsc::channel();
        #[cfg(windows)]
        let capture_thread = thread::spawn(move || {
            if let Err(err) = win_audio::run_wasapi_loopback(&ffmpeg_path, &thread_stop, tx.clone())
                && !thread_stop.load(Ordering::Relaxed)
            {
                warn!(error = %err, "WASAPI 系统音频采集结束或不可用");
                // 保留输出发送端，等退避结束再让会话层收到 EOF。停止信号可提前唤醒等待。
                let _ = stop_rx.recv_timeout(AUDIO_RETRY_DELAY);
            }
            drop(tx);
        });

        #[cfg(not(windows))]
        let capture_thread = thread::spawn(move || {
            let _ = (ffmpeg_path, thread_stop, tx);
        });

        Ok((
            Self {
                stop_flag,
                capture_thread: Some(capture_thread),
                #[cfg(windows)]
                stop_tx,
            },
            rx,
        ))
    }
}

impl Drop for SystemAudioPipeline {
    /// 请求停止采集并等待线程退出。
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        #[cfg(windows)]
        let _ = self.stop_tx.send(());
        if let Some(handle) = self.capture_thread.take() {
            let _ = handle.join();
        }
    }
}

/// 纯 Rust Ogg 页切包器：从 Ogg/Opus 字节流提取去除 `OpusHead`/`OpusTags` 后的原始 Opus 音频帧。
#[derive(Default)]
pub struct OggOpusExtractor {
    buf: Vec<u8>,
    current_packet: Vec<u8>,
}

impl OggOpusExtractor {
    /// 接收任意边界的 Ogg 字节块，跨页累积数据，返回完整音频包并跳过 Opus 标识头和标签。
    pub fn push_bytes(&mut self, chunk: &[u8]) -> Vec<Bytes> {
        self.buf.extend_from_slice(chunk);
        let mut packets = Vec::new();

        loop {
            let Some(sync_pos) = self.buf.windows(4).position(|w| w == b"OggS") else {
                if self.buf.len() > 3 {
                    let keep = self.buf.len() - 3;
                    self.buf.drain(..keep);
                }
                break;
            };
            if sync_pos > 0 {
                self.buf.drain(..sync_pos);
            }
            if self.buf.len() < 27 {
                break;
            }
            let page_segments = self.buf[26] as usize;
            let header_len = 27 + page_segments;
            if self.buf.len() < header_len {
                break;
            }
            let lacing = &self.buf[27..header_len];
            let body_len: usize = lacing.iter().map(|&b| b as usize).sum();
            let total_page_len = header_len + body_len;
            if self.buf.len() < total_page_len {
                break;
            }

            let mut offset = header_len;
            for &seg_len_u8 in lacing {
                let seg_len = seg_len_u8 as usize;
                self.current_packet
                    .extend_from_slice(&self.buf[offset..(offset + seg_len)]);
                offset += seg_len;
                if seg_len < 255 {
                    let pkt = std::mem::take(&mut self.current_packet);
                    if !pkt.is_empty()
                        && !pkt.starts_with(b"OpusHead")
                        && !pkt.starts_with(b"OpusTags")
                    {
                        packets.push(Bytes::from(pkt));
                    }
                }
            }

            self.buf.drain(..total_page_len);
        }

        packets
    }
}

/// 按 WASAPI 的 PCM 格式启动 FFmpeg，返回子进程、PCM 输入管道和 Ogg 输出读取线程。
/// 裸包通过 `tx` 送出，接收端关闭时结束读取。进程或管道建立失败时返回错误。
#[cfg(windows)]
fn spawn_opus_encoder(
    ffmpeg_path: &str,
    sample_format: &str,
    sample_rate: u32,
    channels: u16,
    tx: mpsc::Sender<Bytes>,
) -> Result<(Child, std::process::ChildStdin, thread::JoinHandle<()>), String> {
    let mut cmd = Command::new(ffmpeg_path);
    cmd.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-fflags",
        "nobuffer",
        "-f",
        sample_format,
        "-ar",
        &sample_rate.to_string(),
        "-ac",
        &channels.to_string(),
        "-i",
        "pipe:0",
        "-vn",
        "-ac",
        "2",
        "-ar",
        "48000",
        "-c:a",
        "libopus",
        "-b:a",
        "96k",
        "-application",
        "lowdelay",
        "-frame_duration",
        "20",
        "-page_duration",
        "20000",
        "-flush_packets",
        "1",
        "-f",
        "ogg",
        "pipe:1",
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("启动 FFmpeg Opus 编码子进程失败: {e}"))?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| "无法获取 Opus 编码 stdin".to_string())?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| "无法获取 Opus 编码 stdout".to_string())?;

    let reader = thread::spawn(move || {
        let mut extractor = OggOpusExtractor::default();
        let mut buf = [0u8; 16 * 1024];
        loop {
            match stdout.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    for pkt in extractor.push_bytes(&buf[..n]) {
                        match tx.try_send(pkt) {
                            Ok(()) => {}
                            // 持续排空编码管道，避免音轨积压时阻塞进程清理。
                            Err(mpsc::error::TrySendError::Full(_)) => {}
                            Err(mpsc::error::TrySendError::Closed(_)) => return,
                        }
                    }
                }
                Err(err) => {
                    debug!(error = %err, "Opus stdout 读取结束");
                    break;
                }
            }
        }
    });

    Ok((child, stdin, reader))
}

#[cfg(windows)]
mod win_audio {
    use std::io::Write;
    use std::slice;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use bytes::Bytes;
    use tokio::sync::mpsc;
    use tracing::info;
    use windows::Win32::Media::Audio::{
        AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK,
        IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator,
        WAVE_FORMAT_PCM, WAVEFORMATEX, WAVEFORMATEXTENSIBLE, eConsole, eRender,
    };
    use windows::Win32::Media::KernelStreaming::{
        KSDATAFORMAT_SUBTYPE_PCM, WAVE_FORMAT_EXTENSIBLE,
    };
    use windows::Win32::Media::Multimedia::{
        KSDATAFORMAT_SUBTYPE_IEEE_FLOAT, WAVE_FORMAT_IEEE_FLOAT,
    };
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
        CoUninitialize,
    };

    use super::spawn_opus_encoder;

    /// 在采集线程初始化 COM，执行 WASAPI 回采并返回管线结果。COM 初始化成功后在同线程反初始化。
    pub fn run_wasapi_loopback(
        ffmpeg_path: &str,
        stop: &AtomicBool,
        tx: mpsc::Sender<Bytes>,
    ) -> Result<(), String> {
        unsafe {
            let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
            if hr.is_err() {
                return Err(format!("音频线程 CoInitializeEx 失败: {hr:?}"));
            }
        }

        let run_result = run_wasapi_inner(ffmpeg_path, stop, tx);

        unsafe {
            CoUninitialize();
        }
        run_result
    }

    /// 从默认播放设备回采混音 PCM，按块对齐写入 FFmpeg，无声时补齐静音以维持采样节拍。
    /// 初始化失败时返回错误，正常退出或 PCM 写入中断时停止音频客户端并回收子进程。
    fn run_wasapi_inner(
        ffmpeg_path: &str,
        stop: &AtomicBool,
        tx: mpsc::Sender<Bytes>,
    ) -> Result<(), String> {
        unsafe {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                    .map_err(|e| format!("创建 IMMDeviceEnumerator 失败: {e}"))?;
            let device = enumerator
                .GetDefaultAudioEndpoint(eRender, eConsole)
                .map_err(|e| format!("未找到默认系统播放设备: {e}"))?;
            let audio_client: IAudioClient = device
                .Activate(CLSCTX_ALL, None)
                .map_err(|e| format!("激活 IAudioClient 失败: {e}"))?;

            let mix_ptr = audio_client
                .GetMixFormat()
                .map_err(|e| format!("读取混音格式 GetMixFormat 失败: {e}"))?;
            if mix_ptr.is_null() {
                return Err("WASAPI GetMixFormat 返回空指针".to_string());
            }

            let wf = *mix_ptr;
            let sample_rate = wf.nSamplesPerSec;
            let channels = wf.nChannels;
            let block_align = wf.nBlockAlign as usize;
            let init_result = detect_ffmpeg_pcm_format(mix_ptr).and_then(|sample_fmt| {
                // 100ms 共享模式环回缓冲（单位 100ns）
                audio_client
                    .Initialize(
                        AUDCLNT_SHAREMODE_SHARED,
                        AUDCLNT_STREAMFLAGS_LOOPBACK,
                        1_000_000,
                        0,
                        mix_ptr,
                        None,
                    )
                    .map_err(|e| format!("WASAPI Loopback Initialize 失败: {e}"))?;
                Ok(sample_fmt)
            });
            CoTaskMemFree(Some(mix_ptr.cast()));
            let sample_fmt = init_result?;

            let capture_client: IAudioCaptureClient = audio_client
                .GetService()
                .map_err(|e| format!("获取 IAudioCaptureClient 失败: {e}"))?;
            audio_client
                .Start()
                .map_err(|e| format!("启动 WASAPI 捕获失败: {e}"))?;

            let (mut child, mut stdin, reader) =
                spawn_opus_encoder(ffmpeg_path, sample_fmt, sample_rate, channels, tx)
                    .inspect_err(|_| {
                        let _ = audio_client.Stop();
                    })?;

            info!(
                sample_rate = sample_rate,
                channels = channels,
                format = sample_fmt,
                "WASAPI Loopback 系统音频推流已启动"
            );

            let silence_20ms = vec![0u8; ((sample_rate as usize / 50).max(1)) * block_align];
            let mut idle_ticks = 0u32;

            // 采集或编码出错时跳出循环，统一释放音频客户端和子进程。
            let capture_result = (|| {
                while !stop.load(Ordering::Relaxed) {
                    if let Some(status) = child
                        .try_wait()
                        .map_err(|e| format!("查询 Opus 编码器状态失败: {e}"))?
                    {
                        return Err(format!("Opus 编码器提前退出: {status}"));
                    }
                    if reader.is_finished() {
                        return Err("Opus 编码器输出已结束".to_string());
                    }
                    let packet_len = capture_client
                        .GetNextPacketSize()
                        .map_err(|e| format!("查询 WASAPI 音频包失败: {e}"))?;
                    if packet_len == 0 {
                        std::thread::sleep(Duration::from_millis(5));
                        idle_ticks += 1;
                        // 系统完全无声时定期补静音帧，保证 WebRTC 音轨时钟连续。
                        if idle_ticks >= 4 {
                            idle_ticks = 0;
                            stdin
                                .write_all(&silence_20ms)
                                .map_err(|e| format!("写入 Opus 编码器静音帧失败: {e}"))?;
                        }
                        continue;
                    }
                    idle_ticks = 0;

                    let mut data_ptr = std::ptr::null_mut();
                    let mut frames_available = 0u32;
                    let mut flags = 0u32;
                    capture_client
                        .GetBuffer(&mut data_ptr, &mut frames_available, &mut flags, None, None)
                        .map_err(|e| format!("读取 WASAPI 音频包失败: {e}"))?;

                    let byte_count = (frames_available as usize) * block_align;
                    let write_result = if byte_count == 0 {
                        Ok(())
                    } else if flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0
                        || data_ptr.is_null()
                    {
                        stdin.write_all(&vec![0u8; byte_count])
                    } else {
                        stdin.write_all(slice::from_raw_parts(data_ptr, byte_count))
                    };
                    let release_result = capture_client.ReleaseBuffer(frames_available);
                    write_result.map_err(|e| format!("写入 Opus 编码器失败: {e}"))?;
                    release_result.map_err(|e| format!("释放 WASAPI 音频包失败: {e}"))?;
                }
                Ok(())
            })();

            let _ = audio_client.Stop();
            drop(stdin);
            let _ = child.kill();
            let _ = child.wait();
            let _ = reader.join();
            capture_result
        }
    }

    /// 将 WASAPI 混音格式转换为 FFmpeg 的 PCM 格式名，未知格式返回错误。
    ///
    /// # 安全约定
    ///
    /// `mix_ptr` 必须指向仍有效的 `WAVEFORMATEX`，扩展格式还须包含完整的 `WAVEFORMATEXTENSIBLE`。
    unsafe fn detect_ffmpeg_pcm_format(mix_ptr: *const WAVEFORMATEX) -> Result<&'static str, String> {
        let wf = unsafe { *mix_ptr };
        let tag = wf.wFormatTag as u32;
        if tag == WAVE_FORMAT_IEEE_FLOAT && wf.wBitsPerSample == 32 {
            return Ok("f32le");
        }
        if tag == WAVE_FORMAT_PCM && wf.wBitsPerSample == 16 {
            return Ok("s16le");
        }
        if tag == WAVE_FORMAT_EXTENSIBLE {
            let ext = unsafe { *(mix_ptr as *const WAVEFORMATEXTENSIBLE) };
            let sub = { ext.SubFormat };
            if sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT && wf.wBitsPerSample == 32 {
                return Ok("f32le");
            }
            if sub == KSDATAFORMAT_SUBTYPE_PCM && wf.wBitsPerSample == 16 {
                return Ok("s16le");
            }
            if sub == KSDATAFORMAT_SUBTYPE_PCM && wf.wBitsPerSample == 32 {
                return Ok("s32le");
            }
        }
        let fmt_tag = wf.wFormatTag;
        let bits_per_sample = wf.wBitsPerSample;
        Err(format!(
            "不支持的 WASAPI 混音格式: tag={}, bits={}",
            fmt_tag, bits_per_sample
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_ogg_page(segments: &[&[u8]]) -> Vec<u8> {
        let mut page = Vec::new();
        page.extend_from_slice(b"OggS");
        page.extend_from_slice(&[0u8; 22]); // version..page_checksum placeholder
        page.push(segments.len() as u8);
        for seg in segments {
            page.push(seg.len() as u8);
        }
        for seg in segments {
            page.extend_from_slice(seg);
        }
        page
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn audio_start_failure_delays_eof() {
        let (_pipeline, mut packets) = SystemAudioPipeline::start(
            "\0".to_string(), // 含 NUL 的路径无法启动进程，也无需安装 FFmpeg。
        )
        .expect("start capture thread");
        assert!(
            tokio::time::timeout(Duration::from_millis(100), packets.recv())
                .await
                .is_err()
        );
        assert!(
            tokio::time::timeout(Duration::from_secs(10), packets.recv())
                .await
                .expect("pipeline terminates after backoff")
                .is_none()
        );
    }

    #[test]
    fn extracts_opus_audio_packets_and_skips_headers() {
        let mut stream = Vec::new();
        stream.extend_from_slice(&build_ogg_page(&[b"OpusHead\x01\x02"]));
        stream.extend_from_slice(&build_ogg_page(&[b"OpusTags\x00\x00"]));
        stream.extend_from_slice(&build_ogg_page(&[&[0xFC, 0x11, 0x22], &[0xFC, 0x33, 0x44]]));

        let mut extractor = OggOpusExtractor::default();
        let packets = extractor.push_bytes(&stream);
        assert_eq!(packets.len(), 2);
        assert_eq!(packets[0].as_ref(), &[0xFC, 0x11, 0x22]);
        assert_eq!(packets[1].as_ref(), &[0xFC, 0x33, 0x44]);
    }
}
