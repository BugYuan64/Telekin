//! 端到端测试：Windows 被控端内核 ↔ 零持久化信令服务 ↔ Android 控制端内核。
//! 覆盖 HostHello → 二维码 → 扫码配对（签名验证）→ 挑战签名重连 → 会话建立。

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use telekin_core::{
    BoundHost, CoreListener, SessionState, StreamOptions, TelekinCoreClient, VideoAccessUnit,
    VideoConfig,
};
use telekin_host::capture::enumerate_monitors;
use telekin_host::config::{EncoderPreference, HostConfig};
use telekin_host::encoder::ResolvedEncoder;
use telekin_host::signaling::{
    HostAgentStatus, HostRunOptions, PairingDecision, run_host_agent,
};
use telekin_protocol::generate_ed25519_keypair;
use telekin_signaling::{SignalingState, build_router};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, watch};

struct RecordingListener {
    configs: AtomicUsize,
    access_units: AtomicUsize,
    keyframes: AtomicUsize,
    first_config_ms: AtomicU64,
    first_au_ms: AtomicU64,
    first_keyframe_ms: AtomicU64,
    started: Instant,
}

impl RecordingListener {
    fn new() -> Self {
        Self {
            configs: AtomicUsize::new(0),
            access_units: AtomicUsize::new(0),
            keyframes: AtomicUsize::new(0),
            first_config_ms: AtomicU64::new(0),
            first_au_ms: AtomicU64::new(0),
            first_keyframe_ms: AtomicU64::new(0),
            started: Instant::now(),
        }
    }

    fn mark_first(slot: &AtomicU64, started: Instant) {
        let elapsed = started.elapsed().as_millis() as u64;
        let _ = slot.compare_exchange(0, elapsed.max(1), Ordering::AcqRel, Ordering::Acquire);
    }
}

impl CoreListener for RecordingListener {
    fn on_session_state(
        &self,
        state: SessionState,
        host_id: Option<String>,
        reason: Option<String>,
    ) {
        println!("session state: {:?} host={:?} reason={:?}", state, host_id, reason);
    }

    fn on_video_config(&self, config: VideoConfig) {
        self.configs.fetch_add(1, Ordering::Relaxed);
        Self::mark_first(&self.first_config_ms, self.started);
        println!(
            "video config: codec={:?} {}x{} sps={} pps={}",
            config.codec,
            config.width,
            config.height,
            config.sps.len(),
            config.pps.len()
        );
    }

    fn on_video_au(&self, au: VideoAccessUnit) {
        self.access_units.fetch_add(1, Ordering::Relaxed);
        Self::mark_first(&self.first_au_ms, self.started);
        if au.keyframe {
            self.keyframes.fetch_add(1, Ordering::Relaxed);
            Self::mark_first(&self.first_keyframe_ms, self.started);
        }
    }

    fn on_error(&self, code: String, message: String) {
        println!("listener error: code={code} message={message}");
    }
}

#[test]
fn windows_host_android_core_qr_pair_and_connect_e2e() {
    let temp_dir = std::env::temp_dir().join(format!(
        "telekin-e2e-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&temp_dir);
    std::fs::create_dir_all(&temp_dir).expect("create temp state dir");
    // 测试独占进程环境，设置状态目录避免污染真实用户目录。
    unsafe {
        std::env::set_var("TELEKIN_STATE_DIR", &temp_dir);
    }

    let real_desktop = std::env::var("TELEKIN_E2E_REAL_DESKTOP").is_ok();
    let prompt_calls = Arc::new(AtomicUsize::new(0));
    let prompt_calls_host = Arc::clone(&prompt_calls);
    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    let (ws_url, qr_rx, stop_host_tx, mut status_rx) = rt.block_on(async {
        let state = SignalingState::new(Vec::new());
        let app = build_router(state);
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let ws_url = format!("ws://{}/ws", addr);

        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let (status_tx, mut status_rx) = mpsc::unbounded_channel::<HostAgentStatus>();
        let config = HostConfig {
            signaling_url: ws_url.clone(),
            display_name: "E2E Test PC".to_string(),
            fps: 30,
            bitrate_kbps: 4000,
            max_width: 1280,
            monitor_index: 0,
            encoder: EncoderPreference::X264,
            audio_enabled: false,
            clipboard_enabled: true,
            disable_input: false,
            test_pattern: true,
            ffmpeg_path: "ffmpeg".to_string(),
            prefer_gpu_nv12: false,
            pair_ttl_secs: 180,
            ..HostConfig::default()
        };
        let monitors = enumerate_monitors(true);
        let options = HostRunOptions {
            shutdown: shutdown_rx,
            commands: None,
            on_status: Arc::new(move |status| {
                let _ = status_tx.send(status);
            }),
            on_prompt: Some(Arc::new(move |_prompt, reply| {
                prompt_calls_host.fetch_add(1, Ordering::Relaxed);
                let _ = reply.send(PairingDecision::AlwaysTrust);
            })),
        };
        tokio::spawn(async move {
            run_host_agent(config, monitors, ResolvedEncoder::X264, options).await;
        });

        let qr_uri = loop {
            let status = tokio::time::timeout(Duration::from_secs(10), status_rx.recv())
                .await
                .expect("wait host status timeout")
                .expect("host status channel closed");
            match status {
                HostAgentStatus::Online { qr_uri, .. } => break qr_uri,
                HostAgentStatus::Error { message } => panic!("host error: {message}"),
                _ => {}
            }
        };
        (ws_url, qr_uri, shutdown_tx, status_rx)
    });

    let listener = Arc::new(RecordingListener::new());
    let client = Arc::new(TelekinCoreClient::new(Arc::clone(&listener) as Arc<dyn CoreListener>).expect("create core client"));
    client.configure(&ws_url).expect("configure");
    let (controller_public, controller_private) = generate_ed25519_keypair();
    client
        .set_identity(
            "android-e2e-01",
            "E2E Phone",
            controller_public,
            controller_private,
        )
        .expect("set identity");

    let pairing = client.pair_with_qr(&qr_rx).expect("pair_with_qr");
    assert_eq!(pairing.host_id, pairing.host_id);
    assert!(!pairing.host_public_key.is_empty());
    assert_eq!(pairing.host_name, "E2E Test PC");
    assert!(!pairing.host_public_key_fingerprint.is_empty());

    let binding = BoundHost {
        host_id: pairing.host_id.clone(),
        host_name: pairing.host_name.clone(),
        signaling_url: pairing.signaling_url.clone(),
        host_public_key: pairing.host_public_key.clone(),
    };
    client
        .connect_bound_host(binding, StreamOptions::default())
        .expect("connect_bound_host");

    // 等待 WebRTC ICE/DTLS 真正进入 Connected（仅 Negotiating 不算成功）。
    let final_state = rt.block_on(async {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        loop {
            let state = client.session_state();
            if matches!(state, SessionState::Connected | SessionState::Failed | SessionState::Closed)
                || tokio::time::Instant::now() >= deadline
            {
                break state;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    });
    assert_eq!(
        final_state,
        SessionState::Connected,
        "WebRTC 会话未建立: state={:?}",
        final_state
    );

    // 连接建立后应快速收到视频配置与首个可解码关键帧，避免控制端长期停留在加载态。
    rt.block_on(async {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while tokio::time::Instant::now() < deadline
            && listener.keyframes.load(Ordering::Relaxed) == 0
        {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    });
    assert!(
        listener.keyframes.load(Ordering::Relaxed) > 0,
        "连接后 10 秒内未收到视频关键帧: configs={} access_units={} first_config_ms={} first_au_ms={}",
        listener.configs.load(Ordering::Relaxed),
        listener.access_units.load(Ordering::Relaxed),
        listener.first_config_ms.load(Ordering::Relaxed),
        listener.first_au_ms.load(Ordering::Relaxed),
    );
    println!(
        "media first frame: configs={} access_units={} keyframes={} first_config_ms={} first_au_ms={} first_keyframe_ms={}",
        listener.configs.load(Ordering::Relaxed),
        listener.access_units.load(Ordering::Relaxed),
        listener.keyframes.load(Ordering::Relaxed),
        listener.first_config_ms.load(Ordering::Relaxed),
        listener.first_au_ms.load(Ordering::Relaxed),
        listener.first_keyframe_ms.load(Ordering::Relaxed),
    );

    // 已绑定设备再次扫码：主机直接复用现有信任关系、不重复弹窗，并通知界面“该设备已绑定”。
    let refreshed_qr = rt.block_on(async {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            while let Ok(update) = status_rx.try_recv() {
                if let HostAgentStatus::Online { qr_uri, .. } = update
                    && qr_uri != qr_rx
                {
                    return qr_uri;
                }
            }
            if tokio::time::Instant::now() >= deadline {
                return qr_rx.clone();
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    });
    assert_ne!(refreshed_qr, qr_rx, "配对后主机应刷新一次性二维码");
    let prompts_before = prompt_calls.load(Ordering::Relaxed);
    let second_pairing = client.pair_with_qr(&refreshed_qr).expect("second pair_with_qr");
    assert_eq!(second_pairing.host_id, pairing.host_id);
    assert_eq!(
        prompt_calls.load(Ordering::Relaxed),
        prompts_before,
        "已绑定设备重复扫码不应再次弹出配对确认"
    );
    let mut saw_already_bound = false;
    rt.block_on(async {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while tokio::time::Instant::now() < deadline {
            if let Ok(update) = status_rx.try_recv() {
                if matches!(update, HostAgentStatus::AlreadyBound { .. }) {
                    saw_already_bound = true;
                    break;
                }
            } else {
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        }
    });
    assert!(saw_already_bound, "主机应发出 AlreadyBound 状态以提示该设备已绑定");

    client.disconnect().expect("disconnect");
    let _ = stop_host_tx.send(true);
    std::thread::sleep(Duration::from_millis(200));
    client.shutdown();
    let _ = std::fs::remove_dir_all(&temp_dir);
}
