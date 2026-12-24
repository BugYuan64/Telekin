//! 零持久化信令服务 v3 端到端流程测试：
//! 主机上线签名 → 扫码配对 → 挑战签名重连 → 会话建立 → 单主机互斥。

use futures_util::{SinkExt, StreamExt};
use telekin_protocol::{
    ErrorCode, HostCapabilities, HostSummary, IceServerConfig, MonitorInfo, SignalingMessage,
    auth_proof_sig_message, ed25519_sign, generate_ed25519_keypair, host_authorized_sig_message,
    host_hello_sig_message, now_unix_ms, pair_accepted_sig_message, random_token_b64,
};
use telekin_signaling::{SignalingState, build_router};
use tokio::net::TcpListener;
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;

type Ws = tokio_tungstenite::WebSocketStream<
    tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
>;

async fn spawn_server() -> String {
    let state = SignalingState::new(vec![IceServerConfig {
        urls: vec!["stun:stun.example.com:3478".into()],
        username: None,
        credential: None,
    }]);
    let app = build_router(state);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("ws://{addr}/ws")
}

async fn send(ws: &mut Ws, msg: &SignalingMessage) {
    ws.send(Message::Text(serde_json::to_string(msg).unwrap().into()))
        .await
        .unwrap();
}

async fn recv(ws: &mut Ws) -> SignalingMessage {
    loop {
        let frame = tokio::time::timeout(std::time::Duration::from_secs(5), ws.next())
            .await
            .expect("recv timeout")
            .expect("socket closed")
            .expect("ws error");
        if let Message::Text(text) = frame {
            return serde_json::from_str(&text).expect("parse signaling message");
        }
    }
}

async fn connect(url: &str) -> Ws {
    let (ws, _) = connect_async(url).await.expect("connect ws");
    ws
}

#[tokio::test]
async fn zero_persistence_pair_auth_session_and_busy_flow() {
    let url = spawn_server().await;
    let (host_public, host_private) = generate_ed25519_keypair();
    let (ctrl1_public, ctrl1_private) = generate_ed25519_keypair();
    let (ctrl2_public, ctrl2_private) = generate_ed25519_keypair();
    let host_id = "win-desktop-01".to_string();
    let pair_nonce = random_token_b64(32);
    let capabilities = HostCapabilities::default();
    let monitors = vec![MonitorInfo {
        index: 0,
        name: "Display".into(),
        width: 1920,
        height: 1080,
        left: 0,
        top: 0,
        primary: true,
    }];

    let mut host = connect(&url).await;
    let ts = now_unix_ms();
    let hello_sig = ed25519_sign(
        &host_private,
        &host_hello_sig_message(&host_id, &host_public, "Office PC", ts),
    )
    .unwrap();
    send(
        &mut host,
        &SignalingMessage::HostHello {
            host_id: host_id.clone(),
            host_public_key: host_public.clone(),
            display_name: "Office PC".into(),
            timestamp_ms: ts,
            signature: hello_sig,
            monitors: monitors.clone(),
            capabilities: capabilities.clone(),
        },
    )
    .await;
    match recv(&mut host).await {
        SignalingMessage::HostRegistered { host_id: id, ice_servers } => {
            assert_eq!(id, host_id);
            assert_eq!(ice_servers.len(), 1);
        }
        other => panic!("unexpected: {other:?}"),
    }

    // 控制端 1 扫码配对
    let mut ctrl1 = connect(&url).await;
    send(
        &mut ctrl1,
        &SignalingMessage::PairRequest {
            host_id: host_id.clone(),
            pair_nonce: pair_nonce.clone(),
            controller_id: "phone-01".into(),
            controller_name: "Phone 1".into(),
            controller_public_key: ctrl1_public.clone(),
        },
    )
    .await;
    match recv(&mut host).await {
        SignalingMessage::PairRequest {
            controller_id,
            controller_public_key,
            ..
        } => {
            assert_eq!(controller_id, "phone-01");
            assert_eq!(controller_public_key, ctrl1_public);
        }
        other => panic!("unexpected: {other:?}"),
    }
    let pair_ts = now_unix_ms();
    let pair_sig = ed25519_sign(
        &host_private,
        &pair_accepted_sig_message(&host_id, "phone-01", &ctrl1_public, pair_ts),
    )
    .unwrap();
    send(
        &mut host,
        &SignalingMessage::PairAccepted {
            host_id: host_id.clone(),
            controller_id: "phone-01".into(),
            host_signature: pair_sig,
            timestamp_ms: pair_ts,
            monitors: monitors.clone(),
            capabilities: capabilities.clone(),
            ice_servers: vec![],
        },
    )
    .await;
    match recv(&mut ctrl1).await {
        SignalingMessage::PairAccepted { controller_id, .. } => assert_eq!(controller_id, "phone-01"),
        other => panic!("unexpected: {other:?}"),
    }

    // 重连鉴权
    send(
        &mut ctrl1,
        &SignalingMessage::ControllerHello {
            host_id: host_id.clone(),
            controller_id: "phone-01".into(),
            controller_name: "Phone 1".into(),
            controller_public_key: ctrl1_public.clone(),
        },
    )
    .await;
    assert!(matches!(recv(&mut host).await, SignalingMessage::ControllerHello { .. }));
    let challenge = random_token_b64(24);
    send(
        &mut host,
        &SignalingMessage::AuthChallenge {
            host_id: host_id.clone(),
            controller_id: "phone-01".into(),
            nonce: challenge.clone(),
        },
    )
    .await;
    match recv(&mut ctrl1).await {
        SignalingMessage::AuthChallenge { nonce, .. } => assert_eq!(nonce, challenge),
        other => panic!("unexpected: {other:?}"),
    }
    let proof = ed25519_sign(
        &ctrl1_private,
        &auth_proof_sig_message(&host_id, "phone-01", &challenge),
    )
    .unwrap();
    send(
        &mut ctrl1,
        &SignalingMessage::AuthProof {
            host_id: host_id.clone(),
            controller_id: "phone-01".into(),
            signature: proof.clone(),
        },
    )
    .await;
    match recv(&mut host).await {
        SignalingMessage::AuthProof { signature, .. } => assert_eq!(signature, proof),
        other => panic!("unexpected: {other:?}"),
    }
    let authorize_ts = now_unix_ms();
    let authorize_sig = ed25519_sign(
        &host_private,
        &host_authorized_sig_message(&host_id, "phone-01", &challenge),
    )
    .unwrap();
    send(
        &mut host,
        &SignalingMessage::ControllerAuthorized {
            host_id: host_id.clone(),
            controller_id: "phone-01".into(),
            host_signature: authorize_sig,
            timestamp_ms: authorize_ts,
        },
    )
    .await;
    assert!(matches!(recv(&mut ctrl1).await, SignalingMessage::ControllerAuthorized { .. }));

    // 会话建立
    send(
        &mut ctrl1,
        &SignalingMessage::SessionRequest { host_id: host_id.clone() },
    )
    .await;
    let session_id = match recv(&mut host).await {
        SignalingMessage::IncomingSession { session_id, controller_id, .. } => {
            assert_eq!(controller_id, "phone-01");
            session_id
        }
        other => panic!("unexpected: {other:?}"),
    };
    match recv(&mut ctrl1).await {
        SignalingMessage::SessionAccepted { session_id: sid, host, .. } => {
            assert_eq!(sid, session_id);
            assert_eq!(host.host_id, host_id);
        }
        other => panic!("unexpected: {other:?}"),
    }
    send(
        &mut ctrl1,
        &SignalingMessage::RtcOffer {
            session_id: session_id.clone(),
            sdp: "offer".into(),
            signature: None,
        },
    )
    .await;
    match recv(&mut host).await {
        SignalingMessage::RtcOffer { sdp, .. } => assert_eq!(sdp, "offer"),
        other => panic!("unexpected: {other:?}"),
    }
    send(
        &mut host,
        &SignalingMessage::RtcAnswer {
            session_id: session_id.clone(),
            sdp: "answer".into(),
            signature: None,
        },
    )
    .await;
    match recv(&mut ctrl1).await {
        SignalingMessage::RtcAnswer { sdp, .. } => assert_eq!(sdp, "answer"),
        other => panic!("unexpected: {other:?}"),
    }

    // 控制端 2 完成配对鉴权后请求会话，应得到 HostBusy
    let mut ctrl2 = connect(&url).await;
    send(
        &mut ctrl2,
        &SignalingMessage::ControllerHello {
            host_id: host_id.clone(),
            controller_id: "phone-02".into(),
            controller_name: "Phone 2".into(),
            controller_public_key: ctrl2_public.clone(),
        },
    )
    .await;
    assert!(matches!(recv(&mut host).await, SignalingMessage::ControllerHello { .. }));
    let challenge2 = random_token_b64(24);
    send(
        &mut host,
        &SignalingMessage::AuthChallenge {
            host_id: host_id.clone(),
            controller_id: "phone-02".into(),
            nonce: challenge2.clone(),
        },
    )
    .await;
    assert!(matches!(recv(&mut ctrl2).await, SignalingMessage::AuthChallenge { .. }));
    let proof2 = ed25519_sign(
        &ctrl2_private,
        &auth_proof_sig_message(&host_id, "phone-02", &challenge2),
    )
    .unwrap();
    send(
        &mut ctrl2,
        &SignalingMessage::AuthProof {
            host_id: host_id.clone(),
            controller_id: "phone-02".into(),
            signature: proof2,
        },
    )
    .await;
    assert!(matches!(recv(&mut host).await, SignalingMessage::AuthProof { .. }));
    send(
        &mut host,
        &SignalingMessage::ControllerAuthorized {
            host_id: host_id.clone(),
            controller_id: "phone-02".into(),
            host_signature: "sig".into(),
            timestamp_ms: now_unix_ms(),
        },
    )
    .await;
    assert!(matches!(recv(&mut ctrl2).await, SignalingMessage::ControllerAuthorized { .. }));
    send(
        &mut ctrl2,
        &SignalingMessage::SessionRequest { host_id: host_id.clone() },
    )
    .await;
    match recv(&mut ctrl2).await {
        SignalingMessage::SessionRejected { code, .. } => assert_eq!(code, ErrorCode::HostBusy),
        other => panic!("unexpected: {other:?}"),
    }

    // 关闭会话后主机与手机均收到 SessionClose
    send(
        &mut ctrl1,
        &SignalingMessage::SessionClose {
            session_id: session_id.clone(),
            reason: Some("test_done".into()),
        },
    )
    .await;
    assert!(matches!(recv(&mut host).await, SignalingMessage::SessionClose { .. }));
    assert!(matches!(recv(&mut ctrl1).await, SignalingMessage::SessionClose { .. }));

    let _ = HostSummary {
        host_id: host_id.clone(),
        display_name: "Office PC".into(),
        online: true,
        monitors,
        capabilities,
        active_session: false,
        active_client_name: None,
    };
}

#[tokio::test]
async fn same_controller_id_with_different_public_key_cannot_hijack_authorization() {
    let url = spawn_server().await;
    let (host_public, host_private) = generate_ed25519_keypair();
    let (ctrl_public, ctrl_private) = generate_ed25519_keypair();
    let (attacker_public, _attacker_private) = generate_ed25519_keypair();
    let host_id = "win-desktop-hijack".to_string();
    let controller_id = "phone-victim".to_string();
    let capabilities = HostCapabilities::default();
    let monitors = Vec::new();

    let mut host = connect(&url).await;
    let ts = now_unix_ms();
    let hello_sig = ed25519_sign(
        &host_private,
        &host_hello_sig_message(&host_id, &host_public, "PC", ts),
    )
    .unwrap();
    send(
        &mut host,
        &SignalingMessage::HostHello {
            host_id: host_id.clone(),
            host_public_key: host_public.clone(),
            display_name: "PC".into(),
            timestamp_ms: ts,
            signature: hello_sig,
            monitors,
            capabilities,
        },
    )
    .await;
    assert!(matches!(recv(&mut host).await, SignalingMessage::HostRegistered { .. }));

    // 合法控制端 C 发起重连握手
    let mut ctrl = connect(&url).await;
    send(
        &mut ctrl,
        &SignalingMessage::ControllerHello {
            host_id: host_id.clone(),
            controller_id: controller_id.clone(),
            controller_name: "Phone".into(),
            controller_public_key: ctrl_public.clone(),
        },
    )
    .await;
    assert!(matches!(recv(&mut host).await, SignalingMessage::ControllerHello { .. }));
    let challenge = random_token_b64(24);
    send(
        &mut host,
        &SignalingMessage::AuthChallenge {
            host_id: host_id.clone(),
            controller_id: controller_id.clone(),
            nonce: challenge.clone(),
        },
    )
    .await;
    match recv(&mut ctrl).await {
        SignalingMessage::AuthChallenge { nonce, .. } => assert_eq!(nonce, challenge),
        other => panic!("unexpected: {other:?}"),
    }

    // 攻击者 A 用相同 controller_id 但不同公钥抢占索引
    let mut attacker = connect(&url).await;
    send(
        &mut attacker,
        &SignalingMessage::ControllerHello {
            host_id: host_id.clone(),
            controller_id: controller_id.clone(),
            controller_name: "Attacker".into(),
            controller_public_key: attacker_public.clone(),
        },
    )
    .await;
    match recv(&mut attacker).await {
        SignalingMessage::Error { code, .. } => assert_eq!(code, ErrorCode::Unauthorized),
        other => panic!("expected Unauthorized error, got {other:?}"),
    }

    // C 提交合法挑战签名，授权必须回到 C 而不是 A
    let proof = ed25519_sign(
        &ctrl_private,
        &auth_proof_sig_message(&host_id, &controller_id, &challenge),
    )
    .unwrap();
    send(
        &mut ctrl,
        &SignalingMessage::AuthProof {
            host_id: host_id.clone(),
            controller_id: controller_id.clone(),
            signature: proof,
        },
    )
    .await;
    assert!(matches!(recv(&mut host).await, SignalingMessage::AuthProof { .. }));
    let auth_sig = ed25519_sign(
        &host_private,
        &host_authorized_sig_message(&host_id, &controller_id, &challenge),
    )
    .unwrap();
    send(
        &mut host,
        &SignalingMessage::ControllerAuthorized {
            host_id: host_id.clone(),
            controller_id: controller_id.clone(),
            host_signature: auth_sig,
            timestamp_ms: now_unix_ms(),
        },
    )
    .await;
    assert!(matches!(recv(&mut ctrl).await, SignalingMessage::ControllerAuthorized { .. }));

    // 攻击者未获授权，SessionRequest 必须被拒绝
    send(
        &mut attacker,
        &SignalingMessage::SessionRequest { host_id: host_id.clone() },
    )
    .await;
    match recv(&mut attacker).await {
        SignalingMessage::SessionRejected { code, .. } => assert_eq!(code, ErrorCode::AuthRequired),
        other => panic!("expected SessionRejected, got {other:?}"),
    }

    // 合法控制端可以正常建立会话，且服务端下发的 IncomingSession 携带公钥
    send(
        &mut ctrl,
        &SignalingMessage::SessionRequest { host_id: host_id.clone() },
    )
    .await;
    match recv(&mut host).await {
        SignalingMessage::IncomingSession {
            controller_public_key, ..
        } => assert_eq!(controller_public_key.as_deref(), Some(ctrl_public.as_str())),
        other => panic!("unexpected: {other:?}"),
    }
    assert!(matches!(recv(&mut ctrl).await, SignalingMessage::SessionAccepted { .. }));
}

#[tokio::test]
async fn unauthenticated_controller_unbind_is_ignored() {
    let url = spawn_server().await;
    let (host_public, host_private) = generate_ed25519_keypair();
    let host_id = "win-desktop-unbind".to_string();
    let mut host = connect(&url).await;
    let ts = now_unix_ms();
    let hello_sig = ed25519_sign(
        &host_private,
        &host_hello_sig_message(&host_id, &host_public, "PC", ts),
    )
    .unwrap();
    send(
        &mut host,
        &SignalingMessage::HostHello {
            host_id: host_id.clone(),
            host_public_key: host_public.clone(),
            display_name: "PC".into(),
            timestamp_ms: ts,
            signature: hello_sig,
            monitors: Vec::new(),
            capabilities: HostCapabilities::default(),
        },
    )
    .await;
    assert!(matches!(recv(&mut host).await, SignalingMessage::HostRegistered { .. }));

    let mut attacker = connect(&url).await;
    send(
        &mut attacker,
        &SignalingMessage::ControllerUnbind {
            host_id: host_id.clone(),
            controller_id: "phone-victim".into(),
        },
    )
    .await;
    let unexpected = tokio::time::timeout(
        std::time::Duration::from_millis(300),
        recv(&mut host),
    )
    .await;
    assert!(unexpected.is_err(), "unauthenticated unbind must not reach host");
}
