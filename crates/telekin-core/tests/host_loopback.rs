//! `telekin-core` 控制端与真实 `telekin-host` 被控端之间的端到端 WebRTC 本地回环集成测试。
//!
//! 验证项：
//! 1. Offerer (`ControllerPeer`) ↔ Answerer (`HostRtcSession`) 完成 SDP Offer/Answer 与双向 Trickle ICE 握手；
//! 2. 全部 5 条协议 DataChannel (`pointer` / `control` / `media_raw` / `media_key` / `file_transfer`) 全部打开；
//! 3. 被控端 `HostFeatureState`、周期 `HostTelemetry` 与 `PingControl`↔`PongControl` RTT 抵达 `CoreListener`；
//! 4. `MouseMove` / `MouseButton` / `KeyEvent` / `RequestKeyframe` 以及真实文件分片传输端到端闭环成功；
//! 5. 若宿主机 PATH 上存在 `ffmpeg`，进一步验证真实 H.264 RTP 流经 `H264RtpDepacketizer` 产出完整 `VideoConfig` (SPS/PPS) 与关键帧 `VideoAccessUnit`。

use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use telekin_core::{
    CONTROL_CHANNEL_LABEL, ControllerPeer, CoreListener, FILE_CHANNEL_LABEL, FileConflictPolicy,
    FileTransferSnapshot, FileTransferStatus, HostFeatureState, MEDIA_CHANNEL_LABEL,
    MEDIA_KEYFRAME_CHANNEL_LABEL, MonitorInfo, MouseButtonKind, POINTER_CHANNEL_LABEL,
    PeerInternalEvent, SessionStats, SignalingMessage, VideoAccessUnit, VideoCodec, VideoConfig,
};
use telekin_host::agent_hub::{AgentControlHub, BuiltinAgentEnvConfig};
use telekin_host::config::{EncoderPreference, HostConfig, resolve_ffmpeg_binary};
use telekin_host::desktop_controller::DesktopController;
use telekin_host::encoder::ResolvedEncoder;
use telekin_host::input::{
    InputBackend, InputEvent, VirtualDesktopBounds, map_normalized_to_virtual_desktop,
    map_web_code_to_win_key,
};
use telekin_host::rtc::HostRtcSession;
use tokio::sync::{Notify, mpsc};

struct RecordingInputBackend {
    bounds: VirtualDesktopBounds,
    events: Arc<Mutex<Vec<InputEvent>>>,
    notify: Arc<Notify>,
}

impl InputBackend for RecordingInputBackend {
    fn send(&mut self, event: InputEvent) -> u32 {
        let count = match &event {
            InputEvent::Unicode(_) => 2,
            InputEvent::TouchFrame(contacts) => contacts.len() as u32,
            _ => 1,
        };
        self.events.lock().unwrap().push(event);
        self.notify.notify_waiters();
        count
    }

    fn backend_name(&self) -> &'static str {
        "recording_test_backend"
    }

    fn virtual_desktop_bounds(&self) -> Option<VirtualDesktopBounds> {
        Some(self.bounds)
    }
}

async fn wait_for_host_inputs<F>(
    events: &Mutex<Vec<InputEvent>>,
    notify: &Notify,
    timeout: Duration,
    mut predicate: F,
) -> bool
where
    F: FnMut(&[InputEvent]) -> bool,
{
    let deadline = Instant::now() + timeout;
    loop {
        {
            let guard = events.lock().unwrap();
            if predicate(&guard) {
                return true;
            }
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return false;
        }
        let _ = tokio::time::timeout(
            remaining.min(Duration::from_millis(100)),
            notify.notified(),
        )
        .await;
    }
}

#[derive(Default)]
struct RecordedEvents {
    feature_states: Vec<HostFeatureState>,
    stats: Vec<SessionStats>,
    video_configs: Vec<VideoConfig>,
    video_aus: Vec<VideoAccessUnit>,
    file_transfers: Vec<FileTransferSnapshot>,
    errors: Vec<(String, String)>,
}

struct TestListener {
    events: Mutex<RecordedEvents>,
    notify: Notify,
}

impl TestListener {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            events: Mutex::new(RecordedEvents::default()),
            notify: Notify::new(),
        })
    }

    async fn wait_until<F>(&self, timeout: Duration, mut predicate: F) -> bool
    where
        F: FnMut(&RecordedEvents) -> bool,
    {
        let deadline = Instant::now() + timeout;
        loop {
            {
                let guard = self.events.lock().unwrap();
                if predicate(&guard) {
                    return true;
                }
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return false;
            }
            let _ = tokio::time::timeout(remaining.min(Duration::from_millis(200)), self.notify.notified()).await;
        }
    }
}

impl CoreListener for TestListener {
    fn on_feature_state(&self, state: HostFeatureState) {
        self.events.lock().unwrap().feature_states.push(state);
        self.notify.notify_waiters();
    }

    fn on_stats(&self, stats: SessionStats) {
        self.events.lock().unwrap().stats.push(stats);
        self.notify.notify_waiters();
    }

    fn on_video_config(&self, config: VideoConfig) {
        self.events.lock().unwrap().video_configs.push(config);
        self.notify.notify_waiters();
    }

    fn on_video_au(&self, au: VideoAccessUnit) {
        let mut guard = self.events.lock().unwrap();
        if au.keyframe || guard.video_aus.len() < 32 {
            guard.video_aus.push(au);
        }
        self.notify.notify_waiters();
    }

    fn on_file_transfer(&self, transfer: FileTransferSnapshot) {
        self.events.lock().unwrap().file_transfers.push(transfer);
        self.notify.notify_waiters();
    }

    fn on_error(&self, code: String, message: String) {
        self.events.lock().unwrap().errors.push((code, message));
        self.notify.notify_waiters();
    }
}

fn ffmpeg_is_available(ffmpeg_bin: &str) -> bool {
    Command::new(ffmpeg_bin)
        .arg("-version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn controller_peer_loopback_with_real_telekin_host() {
    let ffmpeg_bin = resolve_ffmpeg_binary("ffmpeg");
    let has_ffmpeg = ffmpeg_is_available(&ffmpeg_bin);
    let allow_no_ffmpeg = std::env::var("TELEKIN_ALLOW_NO_FFMPEG").as_deref() == Ok("1");
    if !has_ffmpeg && !allow_no_ffmpeg {
        panic!(
            "ffmpeg is required for live H.264 RTP loopback verification (resolved '{ffmpeg_bin}'); \
             install ffmpeg or set TELEKIN_ALLOW_NO_FFMPEG=1 to explicitly skip live media verification"
        );
    }

    let temp_root = std::env::temp_dir().join(format!("telekin-loopback-{}", uuid::Uuid::new_v4()));
    let receive_dir = temp_root.join("recv");
    std::fs::create_dir_all(&receive_dir).expect("create receive dir");

    let monitor = MonitorInfo {
        index: 0,
        name: "Synthetic Loopback Monitor".to_string(),
        width: 640,
        height: 360,
        left: 0,
        top: 0,
        primary: true,
    };
    let monitors = vec![monitor.clone()];
    let desktop_bounds = VirtualDesktopBounds {
        left: 0,
        top: 0,
        width: 640,
        height: 360,
    };

    let host_config = HostConfig {
        fps: 20,
        bitrate_kbps: 1200,
        max_width: 640,
        monitor_index: 0,
        encoder: EncoderPreference::X264,
        audio_enabled: false,
        clipboard_enabled: false,
        disable_input: false,
        test_pattern: true,
        ffmpeg_path: ffmpeg_bin.clone(),
        disable_ipc: true,
        require_consent: false,
        file_receive_dir: Some(receive_dir.clone()),
        prefer_gpu_nv12: false,
        ..HostConfig::default()
    };

    let host_input_events = Arc::new(Mutex::new(Vec::<InputEvent>::new()));
    let host_input_notify = Arc::new(Notify::new());
    let recording_controller = DesktopController::with_input_backend(
        monitor.clone(),
        false,
        Box::new(RecordingInputBackend {
            bounds: desktop_bounds,
            events: Arc::clone(&host_input_events),
            notify: Arc::clone(&host_input_notify),
        }),
    );
    let agent_hub = AgentControlHub::from_controller(
        recording_controller,
        monitors.clone(),
        BuiltinAgentEnvConfig::default(),
    );
    let (host_sig_tx, mut host_sig_rx) = mpsc::channel::<SignalingMessage>(64);

    let host = Arc::new(
        HostRtcSession::start(
            "loopback-session-1".to_string(),
            "Telekin Core Test".to_string(),
            Vec::new(),
            host_config,
            monitors,
            ResolvedEncoder::X264,
            host_sig_tx,
            agent_hub,
        )
        .await
        .expect("start real HostRtcSession"),
    );

    let listener = TestListener::new();
    let (peer_ev_tx, mut peer_ev_rx) = mpsc::unbounded_channel::<PeerInternalEvent>();
    let controller = Arc::new(
        ControllerPeer::new(
            "loopback-session-1".to_string(),
            Vec::new(),
            Arc::clone(&listener) as Arc<dyn CoreListener>,
            peer_ev_tx,
        )
        .await
        .expect("create ControllerPeer"),
    );

    // 转发双方 Trickle ICE 候选。
    let host_for_ice = Arc::clone(&host);
    let ctrl_ice_pump = tokio::spawn(async move {
        while let Some(ev) = peer_ev_rx.recv().await {
            if let PeerInternalEvent::LocalIceCandidate {
                candidate,
                sdp_mid,
                sdp_mline_index,
                ..
            } = ev
            {
                let _ = host_for_ice
                    .add_ice_candidate(candidate, sdp_mid, sdp_mline_index)
                    .await;
            }
        }
    });

    let ctrl_for_ice = Arc::clone(&controller);
    let host_ice_pump = tokio::spawn(async move {
        while let Some(msg) = host_sig_rx.recv().await {
            if let SignalingMessage::RtcIceCandidate {
                candidate,
                sdp_mid,
                sdp_mline_index,
                ..
            } = msg
            {
                let _ = ctrl_for_ice
                    .add_remote_ice_candidate(candidate, sdp_mid, sdp_mline_index)
                    .await;
            }
        }
    });

    // SDP Offer -> Answer 握手。
    let offer_sdp = controller.create_offer().await.expect("create SDP offer");
    let answer_sdp = host.accept_offer(offer_sdp).await.expect("host accept offer");
    controller
        .apply_remote_answer(answer_sdp)
        .await
        .expect("controller apply answer");

    // 1. 等待全部 5 条 DataChannel 打开。
    let channels_deadline = Instant::now() + Duration::from_secs(12);
    loop {
        let all_open = [
            POINTER_CHANNEL_LABEL,
            CONTROL_CHANNEL_LABEL,
            MEDIA_CHANNEL_LABEL,
            MEDIA_KEYFRAME_CHANNEL_LABEL,
            FILE_CHANNEL_LABEL,
        ]
        .iter()
        .all(|label| controller.is_channel_open(label));
        if all_open {
            break;
        }
        assert!(
            Instant::now() < channels_deadline,
            "timed out waiting for all 5 DataChannels to open: pointer={} control={} media_raw={} media_key={} file_transfer={}",
            controller.is_channel_open(POINTER_CHANNEL_LABEL),
            controller.is_channel_open(CONTROL_CHANNEL_LABEL),
            controller.is_channel_open(MEDIA_CHANNEL_LABEL),
            controller.is_channel_open(MEDIA_KEYFRAME_CHANNEL_LABEL),
            controller.is_channel_open(FILE_CHANNEL_LABEL),
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    // 2. 验证 HostFeatureState 到达控制端。
    assert!(
        listener
            .wait_until(Duration::from_secs(8), |e| !e.feature_states.is_empty())
            .await,
        "expected HostFeatureState from telekin-host"
    );

    // 3. 发送键鼠输入控制指令并验证被控端真实执行到 InputBackend（无桌面副作用）。
    let expected_abs = map_normalized_to_virtual_desktop(0.25, 0.75, &monitor, desktop_bounds);
    controller
        .send_mouse_move(0.25, 0.75)
        .await
        .expect("send mouse move");
    assert!(
        wait_for_host_inputs(&host_input_events, &host_input_notify, Duration::from_secs(5), |ev| {
            ev.contains(&InputEvent::AbsoluteMove(expected_abs.0, expected_abs.1))
        })
        .await,
        "expected host InputBackend to receive AbsoluteMove{expected_abs:?}, got: {:?}",
        host_input_events.lock().unwrap()
    );

    controller
        .send_mouse_move_relative(5.0, -3.0)
        .await
        .expect("send mouse move relative");
    assert!(
        wait_for_host_inputs(&host_input_events, &host_input_notify, Duration::from_secs(5), |ev| {
            ev.contains(&InputEvent::RelativeMove(5, -3))
        })
        .await,
        "expected host InputBackend to receive RelativeMove(5, -3), got: {:?}",
        host_input_events.lock().unwrap()
    );

    controller
        .send_mouse_button(MouseButtonKind::Left, true, Some(0.25), Some(0.75))
        .await
        .expect("send mouse down");
    controller
        .send_mouse_button(MouseButtonKind::Left, false, Some(0.25), Some(0.75))
        .await
        .expect("send mouse up");
    controller
        .send_key_event("KeyA", true)
        .await
        .expect("send key down");
    controller
        .send_key_event("KeyA", false)
        .await
        .expect("send key up");
    let key_a = map_web_code_to_win_key("KeyA").expect("KeyA mapping");
    assert!(
        wait_for_host_inputs(&host_input_events, &host_input_notify, Duration::from_secs(5), |ev| {
            let down_btn = ev
                .iter()
                .position(|e| *e == InputEvent::MouseButton(MouseButtonKind::Left, true));
            let up_btn = ev
                .iter()
                .position(|e| *e == InputEvent::MouseButton(MouseButtonKind::Left, false));
            let down_key = ev.iter().position(|e| *e == InputEvent::Key(key_a, true));
            let up_key = ev.iter().position(|e| *e == InputEvent::Key(key_a, false));
            matches!(
                (down_btn, up_btn, down_key, up_key),
                (Some(db), Some(ub), Some(dk), Some(uk)) if db < ub && dk < uk
            )
        })
        .await,
        "expected host InputBackend to execute mouse button & KeyA down/up in order, got: {:?}",
        host_input_events.lock().unwrap()
    );

    controller
        .request_keyframe()
        .await
        .expect("request keyframe");

    // 4. 验证 PingControl <-> PongControl RTT 与 HostTelemetry 到达。
    assert!(
        listener
            .wait_until(Duration::from_secs(8), |e| {
                e.stats.iter().any(|s| s.rtt_ms.is_some())
            })
            .await,
        "expected PongControl RTT measurement in SessionStats"
    );

    // 5. 验证端到端文件分片传输（经 file_transfer DataChannel 落盘到 receive_dir）。
    let src_file = temp_root.join("loopback-payload.bin");
    let expected_bytes: Vec<u8> = (0..80_000usize).map(|i| ((i * 31) % 251) as u8).collect();
    std::fs::write(&src_file, &expected_bytes).expect("write temp source file");
    let transfer_id = controller
        .send_file(&src_file, FileConflictPolicy::Overwrite)
        .await
        .expect("start loopback file transfer");
    assert!(
        listener
            .wait_until(Duration::from_secs(10), |e| {
                e.file_transfers.iter().any(|ft| {
                    ft.transfer_id == transfer_id && ft.status == FileTransferStatus::Completed
                })
            })
            .await,
        "expected file transfer {transfer_id} to complete"
    );
    let saved_bytes =
        std::fs::read(receive_dir.join("loopback-payload.bin")).expect("read received file");
    assert_eq!(saved_bytes, expected_bytes);

    // 6. 若本机存在 ffmpeg，验证真实 H.264 RTP VideoConfig + IDR 关键帧 VideoAccessUnit 到达！
    if has_ffmpeg {
        let got_h264 = listener
            .wait_until(Duration::from_secs(15), |e| {
                !e.video_configs.is_empty()
                    && e.video_aus
                        .iter()
                        .any(|au| au.keyframe && au.codec == VideoCodec::H264)
            })
            .await;
        if !got_h264 {
            let guard = listener.events.lock().unwrap();
            eprintln!(
                "[host_loopback] DIAG: video_configs={}, video_aus={}, last_stats={:?}",
                guard.video_configs.len(),
                guard.video_aus.len(),
                guard.stats.last()
            );
        }
        assert!(
            got_h264,
            "ffmpeg is available at {ffmpeg_bin}, expected real H.264 VideoConfig and keyframe VideoAccessUnit from telekin-host"
        );
        let guard = listener.events.lock().unwrap();
        let cfg = &guard.video_configs[0];
        assert_eq!(cfg.codec, VideoCodec::H264);
        assert!(!cfg.sps.is_empty(), "SPS must be non-empty");
        assert!(!cfg.pps.is_empty(), "PPS must be non-empty");
        assert_eq!(cfg.width, 640);
        assert_eq!(cfg.height, 360);

        let key_au = guard
            .video_aus
            .first()
            .expect("first emitted AU must be present");
        assert!(
            key_au.keyframe,
            "first emitted VideoAccessUnit must be an IDR keyframe"
        );
        assert!(
            key_au.data.starts_with(&[0x00, 0x00, 0x00, 0x01]),
            "keyframe AU must start with Annex-B start code"
        );
        assert!(key_au.data.len() > cfg.sps.len() + cfg.pps.len());
        eprintln!(
            "[host_loopback] REAL H.264 RTP verified: {}x{}, SPS={}B, PPS={}B, keyframe AU={}B, total AUs={}",
            cfg.width,
            cfg.height,
            cfg.sps.len(),
            cfg.pps.len(),
            key_au.data.len(),
            guard.video_aus.len()
        );
    } else {
        eprintln!(
            "[host_loopback] TELEKIN_ALLOW_NO_FFMPEG=1 explicitly opted out of live H.264 RTP verification"
        );
    }

    // 7. 优雅关闭双方会话与后台转发任务。
    controller.close().await;
    host.close().await;
    ctrl_ice_pump.abort();
    host_ice_pump.abort();
    let recorded_errors = listener.events.lock().unwrap().errors.clone();
    assert!(
        recorded_errors.is_empty(),
        "expected zero CoreListener errors during loopback, got: {recorded_errors:?}"
    );
    let _ = std::fs::remove_dir_all(&temp_root);
}
