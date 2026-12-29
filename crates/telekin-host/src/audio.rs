//! Windows WASAPI Loopback 系统音频采集与 Opus 低延迟编码模块。
//!
//! 职责：
//! - 枚举 Windows 活动播放端点并识别常见虚拟声卡驱动（如 Telekin Virtual Audio、VB-Audio、VoiceMeeter 等）；
//! - 使用 Windows WASAPI Loopback 捕获指定或默认播放设备的实时系统音频混合流；
//! - 支持会话期物理扬声器静音守卫（仅在独立虚拟声卡回采时静音默认物理输出，断开时自动恢复）；
//! - 将原始 PCM 经 FFmpeg `libopus`（按策略叠加高通/降噪/限幅或夜间动态均衡滤镜）编码为低延迟 48kHz 立体声 20ms Ogg/Opus 流；
//! - 从 Ogg 页拆出 20 毫秒 Opus 裸包，经 Tokio 有界通道交给 WebRTC 会话写入音轨。
//!
//! WASAPI 和 COM 调用集中在专用采集线程，音轨和运行期开关由会话层管理。

#[cfg(windows)]
use std::io::Read;
#[cfg(windows)]
use std::process::{Child, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(windows)]
use std::sync::mpsc as std_mpsc;
use std::thread;
#[cfg(windows)]
use std::time::Duration;

use bytes::Bytes;
use telekin_protocol::{
    AudioDeviceInfo, AudioProcessingMode, MIC_UPLINK_BITS_PER_SAMPLE, MIC_UPLINK_CHANNELS,
    MIC_UPLINK_MAX_FRAME_BYTES, MIC_UPLINK_SAMPLE_RATE,
};
use tokio::sync::mpsc;
#[cfg(windows)]
use tracing::{debug, warn};

#[cfg(windows)]
const AUDIO_RETRY_DELAY: Duration = Duration::from_secs(2);

/// 常见 Windows 虚拟声卡名称关键字（按小写子串匹配）。
const VIRTUAL_AUDIO_KEYWORDS: &[&str] = &[
    "telekin virtual audio",
    "vb-audio",
    "cable input",
    "cable output",
    "voicemeeter",
    "steam streaming",
    "parsec virtual",
    "virtual audio",
    "nevaudio",
    "blackhole",
    "scream",
];

/// 系统音频采集与处理管线配置选项。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AudioPipelineOptions {
    /// 指定 WASAPI 播放设备 ID（`None` 或空串表示系统默认播放设备）。
    pub device_id: Option<String>,
    /// 音频处理与防回声策略。
    pub processing_mode: AudioProcessingMode,
    /// 是否在会话期间静音被控端本地物理扬声器（配合虚拟声卡最理想；断开时自动恢复原状态）。
    pub mute_host_output: bool,
}

/// 按名称大小写不敏感判断音频播放设备是否为常见虚拟声卡驱动。
pub fn is_virtual_audio_device_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    VIRTUAL_AUDIO_KEYWORDS
        .iter()
        .any(|keyword| lower.contains(keyword))
}

/// 判断是否应静音被控端默认物理扬声器。
///
/// 仅当请求静音、当前回采端点为虚拟声卡、默认播放端点存在且与当前回采端点不同时返回 `true`；
/// 若直接回采默认播放端点，静音该端点会导致 WASAPI Loopback 远端无声，因此必须返回 `false`。
pub fn should_mute_physical_endpoint(
    captured_id: &str,
    default_id: &str,
    captured_is_virtual: bool,
    mute_requested: bool,
) -> bool {
    mute_requested
        && captured_is_virtual
        && !default_id.is_empty()
        && !captured_id.eq_ignore_ascii_case(default_id)
}

/// 返回指定音频处理策略对应的 FFmpeg 音频滤镜参数（`RawStereo` 返回空列表以保持零开销直通）。
pub fn audio_filter_args(mode: AudioProcessingMode) -> Vec<String> {
    match mode {
        AudioProcessingMode::RawStereo => Vec::new(),
        AudioProcessingMode::VoiceAec => vec![
            "-af".to_string(),
            "highpass=f=85,lowpass=f=12000,afftdn=nf=-25,alimiter=limit=0.92".to_string(),
        ],
        AudioProcessingMode::NightNormalize => vec![
            "-af".to_string(),
            "acompressor=threshold=-20dB:ratio=4:attack=10:release=120,alimiter=limit=0.92"
                .to_string(),
        ],
    }
}

/// 枚举当前主机活动音频播放设备，按「默认设备优先、虚拟声卡其次、名称字母序」排序。
pub fn enumerate_audio_devices() -> Vec<AudioDeviceInfo> {
    #[cfg(windows)]
    {
        win_audio::enumerate_audio_devices()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

/// 将枚举到的音频设备按默认优先、虚拟声卡其次、名称字母序稳定排序。
#[cfg(any(windows, test))]
fn sort_audio_devices(devices: &mut [AudioDeviceInfo]) {
    devices.sort_by(|a, b| {
        b.is_default
            .cmp(&a.is_default)
            .then_with(|| b.is_virtual.cmp(&a.is_virtual))
            .then_with(|| {
                a.name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase())
            })
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.id.cmp(&b.id))
    });
}

/// 持有麦克风上行播放线程及停止信号，析构时停止线程并关闭 waveOut 输出。
pub struct MicUplinkPlayer {
    stop_flag: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

impl MicUplinkPlayer {
    /// 启动 16kHz 单声道 16-bit PCM 上行播放，返回播放器句柄与有界发送通道。
    pub fn start() -> Result<(Self, std::sync::mpsc::SyncSender<Vec<u8>>), String> {
        #[cfg(windows)]
        {
            win_audio::start_mic_uplink()
        }
        #[cfg(not(windows))]
        {
            Err("麦克风上行播放仅支持 Windows".to_string())
        }
    }
}

impl Drop for MicUplinkPlayer {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// 持有系统音频采集线程及停止信号，析构时通知线程清理 FFmpeg 并等待线程退出。
pub struct SystemAudioPipeline {
    stop_flag: Arc<AtomicBool>,
    capture_thread: Option<thread::JoinHandle<()>>,
    #[cfg(windows)]
    stop_tx: std_mpsc::Sender<()>,
}

impl SystemAudioPipeline {
    /// 启动默认采集配置线程并返回管线句柄及接收 20 毫秒 Opus 裸包的通道。
    /// WASAPI 或 FFmpeg 失败时延迟关闭输出通道，限制会话层重启频率。
    pub fn start(ffmpeg_path: String) -> Result<(Self, mpsc::Receiver<Bytes>), String> {
        Self::start_with_options(ffmpeg_path, AudioPipelineOptions::default())
    }

    /// 按指定的设备、音频滤镜和本地扬声器静音守卫选项启动系统音频采集管线。
    pub fn start_with_options(
        ffmpeg_path: String,
        options: AudioPipelineOptions,
    ) -> Result<(Self, mpsc::Receiver<Bytes>), String> {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel::<Bytes>(16);
        let thread_stop = Arc::clone(&stop_flag);

        #[cfg(windows)]
        let (stop_tx, stop_rx) = std_mpsc::channel();
        #[cfg(windows)]
        let capture_thread = thread::spawn(move || {
            if let Err(err) =
                win_audio::run_wasapi_loopback(&ffmpeg_path, &options, &thread_stop, tx.clone())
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
            let _ = (ffmpeg_path, options, thread_stop, tx);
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
    processing_mode: AudioProcessingMode,
    tx: mpsc::Sender<Bytes>,
) -> Result<(Child, std::process::ChildStdin, thread::JoinHandle<()>), String> {
    let resolved_ffmpeg = crate::config::resolve_ffmpeg_binary(ffmpeg_path);
    let mut cmd = crate::config::new_hidden_command(&resolved_ffmpeg);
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
    ]);
    let filter_args = audio_filter_args(processing_mode);
    if !filter_args.is_empty() {
        cmd.args(&filter_args);
    }
    cmd.args([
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
    use telekin_protocol::AudioDeviceInfo;
    use tokio::sync::mpsc;
    use tracing::{info, warn};
    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{
        AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK,
        DEVICE_STATE_ACTIVE, IAudioCaptureClient, IAudioClient, IMMDevice, IMMDeviceEnumerator,
        MMDeviceEnumerator, WAVE_FORMAT_PCM, WAVEFORMATEX, WAVEFORMATEXTENSIBLE, eConsole, eRender,
    };
    use windows::Win32::Media::KernelStreaming::{
        KSDATAFORMAT_SUBTYPE_PCM, WAVE_FORMAT_EXTENSIBLE,
    };
    use windows::Win32::Media::Multimedia::{
        KSDATAFORMAT_SUBTYPE_IEEE_FLOAT, WAVE_FORMAT_IEEE_FLOAT,
    };
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
        CoUninitialize, STGM_READ,
    };
    use windows::core::PCWSTR;

    use super::{
        AudioPipelineOptions, is_virtual_audio_device_name, should_mute_physical_endpoint,
        sort_audio_devices, spawn_opus_encoder,
    };

    /// RAII COM 初始化守卫：妥善处理 `RPC_E_CHANGED_MODE`，仅在本守卫完成初始化时调用 `CoUninitialize`。
    struct ComGuard {
        should_uninit: bool,
    }

    impl ComGuard {
        fn init_multithreaded() -> Result<Self, String> {
            let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            if hr.is_ok() {
                Ok(Self {
                    should_uninit: true,
                })
            } else if hr == RPC_E_CHANGED_MODE {
                Ok(Self {
                    should_uninit: false,
                })
            } else {
                Err(format!("音频线程 CoInitializeEx 失败: {hr:?}"))
            }
        }
    }

    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.should_uninit {
                unsafe {
                    CoUninitialize();
                }
            }
        }
    }

    /// 会话期间被控端物理扬声器静音守卫：在采集退出或析构时自动恢复原静音状态。
    struct HostAudioMuteGuard {
        volume: IAudioEndpointVolume,
        previous_mute: bool,
        changed: bool,
    }

    impl HostAudioMuteGuard {
        fn try_mute(device: &IMMDevice) -> Result<Self, String> {
            let volume: IAudioEndpointVolume = unsafe { device.Activate(CLSCTX_ALL, None) }
                .map_err(|e| format!("激活默认物理播放端点 IAudioEndpointVolume 失败: {e}"))?;
            let previous_mute = unsafe { volume.GetMute() }
                .map_err(|e| format!("读取默认物理播放端点静音状态失败: {e}"))?
                .as_bool();
            let changed = !previous_mute;
            if changed {
                unsafe { volume.SetMute(true, std::ptr::null()) }
                    .map_err(|e| format!("静音默认物理播放端点失败: {e}"))?;
            }
            Ok(Self {
                volume,
                previous_mute,
                changed,
            })
        }
    }

    impl Drop for HostAudioMuteGuard {
        fn drop(&mut self) {
            if self.changed
                && let Err(err) = unsafe { self.volume.SetMute(self.previous_mute, std::ptr::null()) }
            {
                warn!(error = %err, "恢复被控端物理扬声器静音状态失败");
            }
        }
    }

    /// 读取 `IMMDevice` 端点 ID 并安全释放 `CoTaskMem` 分配的宽字符串。
    fn read_device_id(device: &IMMDevice) -> Result<String, String> {
        let raw_id = unsafe { device.GetId() }.map_err(|e| format!("读取音频设备 ID 失败: {e}"))?;
        let result = if raw_id.is_null() {
            Err("音频设备 ID 为空指针".to_string())
        } else {
            unsafe { raw_id.to_string() }.map_err(|e| format!("解码音频设备 ID 失败: {e}"))
        };
        if !raw_id.is_null() {
            unsafe {
                CoTaskMemFree(Some(raw_id.as_ptr().cast()));
            }
        }
        result
    }

    /// 读取 `IMMDevice` 的 `PKEY_Device_FriendlyName` 属性（`windows_core::PROPVARIANT` 析构时自动调用 `PropVariantClear`）。
    fn read_device_friendly_name(device: &IMMDevice) -> Option<String> {
        let store = unsafe { device.OpenPropertyStore(STGM_READ) }.ok()?;
        let prop = unsafe { store.GetValue(&PKEY_Device_FriendlyName) }.ok()?;
        let name = prop.to_string();
        let trimmed = name.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    }

    /// 启动麦克风上行 PCM 播放在独立线程内，使用 winmm waveOut 默认输出设备。
    pub fn start_mic_uplink(
    ) -> Result<(super::MicUplinkPlayer, std::sync::mpsc::SyncSender<Vec<u8>>), String> {
        use std::mem::size_of;
        use std::sync::Arc;
        use std::thread;
        use std::sync::atomic::Ordering;
        use std::sync::mpsc::{RecvTimeoutError, sync_channel};
        use std::time::Duration;
        use windows::Win32::Media::Audio::{
            CALLBACK_NULL, HWAVEOUT, WAVE_FORMAT_PCM, WAVE_MAPPER, WAVEHDR, WAVEFORMATEX,
            waveOutClose, waveOutOpen, waveOutPrepareHeader, waveOutReset, waveOutUnprepareHeader,
            waveOutWrite,
        };

        let (tx, rx) = sync_channel::<Vec<u8>>(8);
        let (ready_tx, ready_rx) = sync_channel::<Result<(), String>>(1);
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_thread = Arc::clone(&stop_flag);
        let thread = thread::Builder::new()
            .name("TelekinMicUplink".to_string())
            .spawn(move || {
                let format = WAVEFORMATEX {
                    wFormatTag: WAVE_FORMAT_PCM as u16,
                    nChannels: crate::audio::MIC_UPLINK_CHANNELS,
                    nSamplesPerSec: crate::audio::MIC_UPLINK_SAMPLE_RATE,
                    nAvgBytesPerSec: crate::audio::MIC_UPLINK_SAMPLE_RATE
                        * u32::from(crate::audio::MIC_UPLINK_CHANNELS)
                        * 2,
                    nBlockAlign: crate::audio::MIC_UPLINK_CHANNELS * 2,
                    wBitsPerSample: crate::audio::MIC_UPLINK_BITS_PER_SAMPLE,
                    cbSize: 0,
                };
                let mut handle = HWAVEOUT(std::ptr::null_mut());
                let open_result =
                    unsafe { waveOutOpen(Some(&mut handle), WAVE_MAPPER, &format, 0, 0, CALLBACK_NULL) };
                if open_result != 0 {
                    let _ = ready_tx.send(Err(format!(
                        "打开 Windows 默认音频输出设备失败（waveOutOpen={open_result}）"
                    )));
                    return;
                }
                let _ = ready_tx.send(Ok(()));

                struct Slot {
                    buffer: Vec<u8>,
                    header: WAVEHDR,
                    prepared: bool,
                }
                let mut slots: Vec<Slot> = (0..3)
                    .map(|_| Slot {
                        buffer: vec![0u8; crate::audio::MIC_UPLINK_MAX_FRAME_BYTES],
                        header: WAVEHDR::default(),
                        prepared: false,
                    })
                    .collect();
                let header_size = size_of::<WAVEHDR>() as u32;

                loop {
                    if stop_thread.load(Ordering::Acquire) {
                        break;
                    }
                    let frame = match rx.recv_timeout(Duration::from_millis(50)) {
                        Ok(frame) => frame,
                        Err(RecvTimeoutError::Timeout) => continue,
                        Err(RecvTimeoutError::Disconnected) => break,
                    };
                    let mut chosen = None;
                    for (index, slot) in slots.iter_mut().enumerate() {
                        if slot.prepared {
                            if slot.header.dwFlags & windows::Win32::Media::Audio::WHDR_DONE != 0 {
                                unsafe {
                                    let _ = waveOutUnprepareHeader(handle, &mut slot.header, header_size);
                                }
                                slot.prepared = false;
                                chosen = Some(index);
                                break;
                            }
                        } else {
                            chosen = Some(index);
                            break;
                        }
                    }
                    let Some(index) = chosen else {
                        // 三个 20ms 缓冲均在播：丢弃新帧，避免延迟累积。
                        continue;
                    };
                    let slot = &mut slots[index];
                    let len = frame.len().min(slot.buffer.len());
                    if len == 0 {
                        continue;
                    }
                    slot.buffer[..len].copy_from_slice(&frame[..len]);
                    slot.header = WAVEHDR {
                        lpData: windows::core::PSTR(slot.buffer.as_mut_ptr()),
                        dwBufferLength: len as u32,
                        ..WAVEHDR::default()
                    };
                    let prepared = unsafe { waveOutPrepareHeader(handle, &mut slot.header, header_size) };
                    if prepared == 0 {
                        slot.prepared = true;
                        let written = unsafe { waveOutWrite(handle, &mut slot.header, header_size) };
                        if written != 0 {
                            unsafe {
                                let _ = waveOutUnprepareHeader(handle, &mut slot.header, header_size);
                            }
                            slot.prepared = false;
                        }
                    }
                }
                unsafe {
                    let _ = waveOutReset(handle);
                    for slot in slots.iter_mut() {
                        if slot.prepared {
                            let _ = waveOutUnprepareHeader(handle, &mut slot.header, header_size);
                        }
                    }
                    let _ = waveOutClose(handle);
                }
            })
            .map_err(|error| format!("创建麦克风播放线程失败（{error}）"))?;

        match ready_rx.recv() {
            Ok(Ok(())) => Ok((
                super::MicUplinkPlayer {
                    stop_flag,
                    thread: Some(thread),
                },
                tx,
            )),
            Ok(Err(error)) => {
                let _ = thread.join();
                Err(error)
            }
            Err(_) => {
                let _ = thread.join();
                Err("麦克风播放线程初始化失败".to_string())
            }
        }
    }

    /// 枚举当前 Windows 活动音频播放设备并标记默认设备与虚拟声卡。
    pub fn enumerate_audio_devices() -> Vec<AudioDeviceInfo> {
        let _com = match ComGuard::init_multithreaded() {
            Ok(guard) => guard,
            Err(err) => {
                warn!(error = %err, "枚举音频设备时初始化 COM 失败");
                return Vec::new();
            }
        };

        let enumerator: IMMDeviceEnumerator =
            match unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) } {
                Ok(enumerator) => enumerator,
                Err(err) => {
                    warn!(error = %err, "创建 IMMDeviceEnumerator 失败");
                    return Vec::new();
                }
            };

        let default_id = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }
            .ok()
            .and_then(|dev| read_device_id(&dev).ok());

        let collection = match unsafe { enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) }
        {
            Ok(collection) => collection,
            Err(err) => {
                warn!(error = %err, "枚举活动音频播放端点失败");
                return Vec::new();
            }
        };

        let count = match unsafe { collection.GetCount() } {
            Ok(count) => count,
            Err(err) => {
                warn!(error = %err, "读取活动音频播放端点数量失败");
                return Vec::new();
            }
        };

        let mut devices = Vec::with_capacity(count as usize);
        for index in 0..count {
            let Ok(device) = (unsafe { collection.Item(index) }) else {
                continue;
            };
            let Ok(id) = read_device_id(&device) else {
                continue;
            };
            let name = read_device_friendly_name(&device).unwrap_or_else(|| id.clone());
            let is_default = default_id
                .as_deref()
                .is_some_and(|def| def.eq_ignore_ascii_case(&id));
            let is_virtual = is_virtual_audio_device_name(&name);
            devices.push(AudioDeviceInfo {
                id,
                name,
                is_default,
                is_virtual,
            });
        }

        sort_audio_devices(&mut devices);
        devices
    }

    /// 在采集线程初始化 COM，执行 WASAPI 回采并返回管线结果。COM 初始化成功后在同线程反初始化。
    pub fn run_wasapi_loopback(
        ffmpeg_path: &str,
        options: &AudioPipelineOptions,
        stop: &AtomicBool,
        tx: mpsc::Sender<Bytes>,
    ) -> Result<(), String> {
        let _com = ComGuard::init_multithreaded()?;
        run_wasapi_inner(ffmpeg_path, options, stop, tx)
    }

    /// 从指定或默认播放设备回采混音 PCM，按块对齐写入 FFmpeg，无声时补齐静音以维持采样节拍。
    /// 初始化失败时返回错误，正常退出或 PCM 写入中断时停止音频客户端、恢复本地静音状态并回收子进程。
    fn run_wasapi_inner(
        ffmpeg_path: &str,
        options: &AudioPipelineOptions,
        stop: &AtomicBool,
        tx: mpsc::Sender<Bytes>,
    ) -> Result<(), String> {
        unsafe {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                    .map_err(|e| format!("创建 IMMDeviceEnumerator 失败: {e}"))?;

            let default_device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole).ok();
            let default_id = default_device
                .as_ref()
                .and_then(|dev| read_device_id(dev).ok());

            let requested_id = options
                .device_id
                .as_deref()
                .map(str::trim)
                .filter(|id| !id.is_empty());

            let device = if let Some(target_id) = requested_id {
                let wide: Vec<u16> = target_id.encode_utf16().chain(std::iter::once(0)).collect();
                match enumerator.GetDevice(PCWSTR::from_raw(wide.as_ptr())) {
                    Ok(dev) => dev,
                    Err(err) => {
                        warn!(
                            device_id = target_id,
                            error = %err,
                            "指定 WASAPI 播放设备不可用（可能已拔出），回退到系统默认播放设备"
                        );
                        match default_device.clone() {
                            Some(fallback) => fallback,
                            None => enumerator
                                .GetDefaultAudioEndpoint(eRender, eConsole)
                                .map_err(|e| format!("未找到默认系统播放设备: {e}"))?,
                        }
                    }
                }
            } else {
                match default_device.clone() {
                    Some(dev) => dev,
                    None => enumerator
                        .GetDefaultAudioEndpoint(eRender, eConsole)
                        .map_err(|e| format!("未找到默认系统播放设备: {e}"))?,
                }
            };

            let captured_id = read_device_id(&device).unwrap_or_default();
            let captured_name =
                read_device_friendly_name(&device).unwrap_or_else(|| captured_id.clone());
            let captured_is_virtual = is_virtual_audio_device_name(&captured_name);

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

            let (mut child, mut stdin, reader) = spawn_opus_encoder(
                ffmpeg_path,
                sample_fmt,
                sample_rate,
                channels,
                options.processing_mode,
                tx,
            )
            .inspect_err(|_| {
                let _ = audio_client.Stop();
            })?;

            let mute_guard = if options.mute_host_output {
                let default_id_str = default_id.as_deref().unwrap_or("");
                if should_mute_physical_endpoint(
                    &captured_id,
                    default_id_str,
                    captured_is_virtual,
                    options.mute_host_output,
                ) {
                    match default_device.as_ref() {
                        Some(phys_dev) => match HostAudioMuteGuard::try_mute(phys_dev) {
                            Ok(guard) => Some(guard),
                            Err(err) => {
                                warn!(error = %err, "静音被控端物理扬声器失败，继续保持原音量推流");
                                None
                            }
                        },
                        None => None,
                    }
                } else {
                    warn!(
                        captured_device = %captured_name,
                        captured_is_virtual,
                        "已请求静音被控端本地扬声器，但当前回采设备与默认播放端点一致或非虚拟声卡（静音当前端点会导致 WASAPI Loopback 远端无声），已保持端点开启"
                    );
                    None
                }
            } else {
                None
            };

            info!(
                device = %captured_name,
                is_virtual = captured_is_virtual,
                processing_mode = ?options.processing_mode,
                host_muted = mute_guard.is_some(),
                sample_rate = sample_rate,
                channels = channels,
                format = sample_fmt,
                "WASAPI Loopback 系统音频推流已启动"
            );

            let silence_20ms = vec![0u8; ((sample_rate as usize / 50).max(1)) * block_align];
            let mut idle_ticks = 0u32;

            // 采集或编码出错时跳出循环，统一释放音频客户端、静音守卫和子进程。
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
            drop(mute_guard);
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

    #[test]
    fn detects_virtual_audio_device_names_case_insensitively() {
        for virtual_name in [
            "Telekin Virtual Audio",
            "扬声器 (VB-Audio Virtual Cable)",
            "CABLE Input (VB-Audio)",
            "CABLE Output (VB-Audio)",
            "VoiceMeeter Input (VB-Audio VoiceMeeter VAIO)",
            "Steam Streaming Speakers",
            "Parsec Virtual Audio Adapter",
            "Headset (Virtual Audio Driver)",
            "NEVAUDIO Virtual Speaker",
            "BlackHole 2ch",
            "Scream (WDM)",
        ] {
            assert!(
                is_virtual_audio_device_name(virtual_name),
                "expected virtual audio device: {virtual_name}"
            );
        }

        for physical_name in [
            "",
            "Speakers (Realtek(R) Audio)",
            "Headphones (Sony WH-1000XM5)",
            "LG ULTRAWIDE (NVIDIA High Definition Audio)",
            "USB Audio Device",
        ] {
            assert!(
                !is_virtual_audio_device_name(physical_name),
                "expected physical audio device: {physical_name}"
            );
        }
    }

    #[test]
    fn builds_audio_filter_args_per_processing_mode() {
        assert!(audio_filter_args(AudioProcessingMode::RawStereo).is_empty());
        assert_eq!(
            audio_filter_args(AudioProcessingMode::VoiceAec),
            vec![
                "-af".to_string(),
                "highpass=f=85,lowpass=f=12000,afftdn=nf=-25,alimiter=limit=0.92".to_string(),
            ]
        );
        assert_eq!(
            audio_filter_args(AudioProcessingMode::NightNormalize),
            vec![
                "-af".to_string(),
                "acompressor=threshold=-20dB:ratio=4:attack=10:release=120,alimiter=limit=0.92"
                    .to_string(),
            ]
        );
    }

    #[test]
    fn decides_host_physical_mute_guard_safely() {
        // 独立虚拟声卡回采 + 请求静音 + 存在不同的默认物理输出 -> 允许静音默认物理输出。
        assert!(should_mute_physical_endpoint("dev-virtual", "dev-speaker", true, true));
        // 未请求静音 -> 不静音。
        assert!(!should_mute_physical_endpoint("dev-virtual", "dev-speaker", true, false));
        // 回采设备就是默认输出（无论大小写）-> 禁止静音，否则 Loopback 无声。
        assert!(!should_mute_physical_endpoint("dev-virtual", "DEV-VIRTUAL", true, true));
        assert!(!should_mute_physical_endpoint("dev-speaker", "dev-speaker", false, true));
        // 回采非虚拟声卡 -> 不静音默认输出。
        assert!(!should_mute_physical_endpoint("dev-headphones", "dev-speaker", false, true));
        // 默认设备 ID 缺失 -> 不静音。
        assert!(!should_mute_physical_endpoint("dev-virtual", "", true, true));
    }

    #[test]
    fn sorts_audio_devices_default_then_virtual_then_alphabetical() {
        let mut devices = vec![
            AudioDeviceInfo {
                id: "4".into(),
                name: "USB Speakers".into(),
                is_default: false,
                is_virtual: false,
            },
            AudioDeviceInfo {
                id: "3".into(),
                name: "VoiceMeeter Input".into(),
                is_default: false,
                is_virtual: true,
            },
            AudioDeviceInfo {
                id: "2".into(),
                name: "cable input".into(),
                is_default: false,
                is_virtual: true,
            },
            AudioDeviceInfo {
                id: "1".into(),
                name: "Realtek Speakers".into(),
                is_default: true,
                is_virtual: false,
            },
            AudioDeviceInfo {
                id: "5".into(),
                name: "HDMI Monitor".into(),
                is_default: false,
                is_virtual: false,
            },
        ];

        sort_audio_devices(&mut devices);
        let ids: Vec<&str> = devices.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(ids, vec!["1", "2", "3", "5", "4"]);
    }

    #[cfg(windows)]
    #[test]
    fn windows_wasapi_audio_device_enumeration_returns_well_formed_list() {
        let devices = enumerate_audio_devices();
        println!("WASAPI render devices ({}): {:?}", devices.len(), devices);
        let mut seen = std::collections::HashSet::new();
        let mut default_count = 0usize;
        for dev in &devices {
            assert!(!dev.id.is_empty());
            assert!(!dev.name.is_empty());
            assert!(seen.insert(dev.id.clone()), "duplicate audio device id");
            if dev.is_default {
                default_count += 1;
            }
        }
        assert!(default_count <= 1);
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires a Windows audio output endpoint"]
    fn mic_uplink_player_opens_default_output() {
        let (player, sender) = MicUplinkPlayer::start().expect("waveOut default output should open");
        let _ = sender.try_send(vec![0u8; 640]);
        std::thread::sleep(std::time::Duration::from_millis(80));
        drop(player);
    }
}
