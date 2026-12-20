//! 端到端测试：Windows 被控端内核 ↔ 零持久化信令服务 ↔ Android 控制端内核。
//! 覆盖 HostHello → 二维码 → 扫码配对（签名验证）→ 挑战签名重连 → 会话建立。

use std::sync::Arc;
use std::time::Duration;

use telekin_core::{
    BoundHost, CoreListener, SessionState, StreamOptions, TelekinCoreClient,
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

struct RecordingListener;
impl CoreListener for RecordingListener {
    fn on_session_state(
        &self,
        state: SessionState,
        host_id: Option<String>,
        reason: Option<String>,
    ) {
        println!("session state: {:?} host={:?} reason={:?}", state, host_id, reason);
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

    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    let (ws_url, qr_rx, stop_host_tx) = rt.block_on(async {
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
            on_prompt: Some(Arc::new(|_prompt, reply| {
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
        (ws_url, qr_uri, shutdown_tx)
    });

    let listener = Arc::new(RecordingListener);
    let client = TelekinCoreClient::new(listener).expect("create core client");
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

    client.disconnect().expect("disconnect");
    let _ = stop_host_tx.send(true);
    std::thread::sleep(Duration::from_millis(200));
    client.shutdown();
    let _ = std::fs::remove_dir_all(&temp_dir);
}
