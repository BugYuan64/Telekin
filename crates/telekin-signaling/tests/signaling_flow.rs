//! `telekin-signaling` v2 邮箱账号绑定、账号隔离与单设备独占控制集成测试。

use futures_util::{SinkExt, StreamExt};
use telekin_protocol::{
    ClientDeviceInfo, ClientDeviceSummary, DeviceKind, DeviceOs, ErrorCode, HostCapabilities,
    MonitorInfo, SignalingMessage,
};
use telekin_signaling::{AccountStore, MailConfig, SignalingConfig, SignalingState, build_router};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::{Duration, timeout};
use tokio_tungstenite::connect_async;
use tokio_tungstenite::tungstenite::Message;

async fn spawn_test_server(auth_max_failures: usize) -> (String, SignalingState) {
    let cfg = SignalingConfig {
        data_dir: None, // 纯内存模式，确保测试隔离无残留文件
        auth_max_failures,
        auth_window_secs: 60,
        ..SignalingConfig::default()
    };
    spawn_test_server_with_config(cfg).await
}

async fn spawn_test_server_with_config(cfg: SignalingConfig) -> (String, SignalingState) {
    let state = SignalingState::new(cfg).expect("init state");
    let app = build_router(state.clone(), None);

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local addr");
    tokio::spawn(async move {
        axum::serve(listener, app).await.expect("serve");
    });
    (format!("ws://{addr}/ws"), state)
}

async fn send_msg(
    ws: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
    msg: &SignalingMessage,
) {
    let text = serde_json::to_string(msg).expect("serialize");
    ws.send(Message::Text(text.into())).await.expect("send");
}

async fn recv_msg(
    ws: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
) -> SignalingMessage {
    loop {
        let next = ws.next().await.expect("stream open").expect("ws frame");
        if let Message::Text(text) = next {
            return serde_json::from_str(&text).expect("parse signaling msg");
        }
    }
}

fn sample_monitors() -> Vec<MonitorInfo> {
    vec![MonitorInfo {
        index: 0,
        name: "Primary".to_string(),
        width: 1920,
        height: 1080,
        left: 0,
        top: 0,
        primary: true,
    }]
}

fn sample_caps() -> HostCapabilities {
    HostCapabilities {
        video_codecs: vec!["H264".to_string()],
        audio: true,
        clipboard: true,
        max_fps: 60,
    }
}

#[tokio::test]
async fn account_isolation_auto_bind_and_single_device_control() {
    let (ws_url, state) = spawn_test_server(5).await;

    // 1. 注册两个独立邮箱账号 Alice 和 Bob
    let (_, alice_token) = state
        .accounts()
        .register("alice@example.com", "AlicePass123", Some("Alice"), "test")
        .await
        .expect("register alice");
    let (_, bob_token) = state
        .accounts()
        .register("bob@example.com", "BobPass123", Some("Bob"), "test")
        .await
        .expect("register bob");

    // 2. Alice 的两台被控端登录并自动绑定到 Alice 账号
    let (mut host1_ws, _) = connect_async(&ws_url).await.expect("host1 connect");
    send_msg(
        &mut host1_ws,
        &SignalingMessage::HostLoginRegister {
            email: "alice@example.com".to_string(),
            password: "AlicePass123".to_string(),
            register_if_missing: false,
            host_id: "alice-pc-1".to_string(),
            display_name: "Alice Office PC".to_string(),
            monitors: sample_monitors(),
            capabilities: sample_caps(),
        },
    )
    .await;
    match recv_msg(&mut host1_ws).await {
        SignalingMessage::HostRegistered {
            host_id,
            access_token,
            ..
        } => {
            assert_eq!(host_id, "alice-pc-1");
            assert!(access_token.is_some());
        }
        other => panic!("expected HostRegistered, got {other:?}"),
    }

    let (mut host2_ws, _) = connect_async(&ws_url).await.expect("host2 connect");
    send_msg(
        &mut host2_ws,
        &SignalingMessage::HostRegister {
            token: alice_token.clone(),
            host_id: "alice-pc-2".to_string(),
            display_name: "Alice Home PC".to_string(),
            monitors: sample_monitors(),
            capabilities: sample_caps(),
        },
    )
    .await;
    match recv_msg(&mut host2_ws).await {
        SignalingMessage::HostRegistered { host_id, .. } => assert_eq!(host_id, "alice-pc-2"),
        other => panic!("expected HostRegistered, got {other:?}"),
    }

    // 3. Bob 登录控制端：完全看不到 Alice 的设备，也无法发起连接
    let (mut bob_client_ws, _) = connect_async(&ws_url).await.expect("bob client");
    send_msg(
        &mut bob_client_ws,
        &SignalingMessage::ClientAuth {
            token: bob_token,
            device: None,
        },
    )
    .await;
    match recv_msg(&mut bob_client_ws).await {
        SignalingMessage::ClientAuthenticated { hosts, .. } => assert!(hosts.is_empty()),
        other => panic!("expected ClientAuthenticated, got {other:?}"),
    }
    send_msg(
        &mut bob_client_ws,
        &SignalingMessage::SessionRequest {
            host_id: "alice-pc-1".to_string(),
            client_name: "Bob Browser".to_string(),
            force_switch: false,
        },
    )
    .await;
    match recv_msg(&mut bob_client_ws).await {
        SignalingMessage::SessionRejected { code, .. } => assert_eq!(code, ErrorCode::HostNotFound),
        other => panic!("expected HostNotFound for cross-account access, got {other:?}"),
    }

    // 4. Alice 登录控制端：看到名下两台在线设备
    let (mut alice_client_ws, _) = connect_async(&ws_url).await.expect("alice client");
    send_msg(
        &mut alice_client_ws,
        &SignalingMessage::ClientAuth {
            token: alice_token,
            device: None,
        },
    )
    .await;
    match recv_msg(&mut alice_client_ws).await {
        SignalingMessage::ClientAuthenticated { hosts, .. } => {
            assert_eq!(hosts.len(), 2);
            assert!(hosts.iter().all(|h| h.online));
        }
        other => panic!("expected ClientAuthenticated, got {other:?}"),
    }

    // 5. 控制 alice-pc-1 成功
    send_msg(
        &mut alice_client_ws,
        &SignalingMessage::SessionRequest {
            host_id: "alice-pc-1".to_string(),
            client_name: "Alice Phone".to_string(),
            force_switch: false,
        },
    )
    .await;
    let sid1 = loop {
        match recv_msg(&mut alice_client_ws).await {
            SignalingMessage::SessionAccepted {
                session_id, host, ..
            } => {
                assert_eq!(host.host_id, "alice-pc-1");
                break session_id;
            }
            SignalingMessage::HostList { .. } => continue,
            other => panic!("expected SessionAccepted, got {other:?}"),
        }
    };
    match recv_msg(&mut host1_ws).await {
        SignalingMessage::IncomingSession { session_id, .. } => assert_eq!(session_id, sid1),
        other => panic!("expected IncomingSession on host1, got {other:?}"),
    }

    // 6. 未断开前直接请求控制 alice-pc-2（force_switch=false）必须被单控约束拦截
    send_msg(
        &mut alice_client_ws,
        &SignalingMessage::SessionRequest {
            host_id: "alice-pc-2".to_string(),
            client_name: "Alice Phone".to_string(),
            force_switch: false,
        },
    )
    .await;
    loop {
        match recv_msg(&mut alice_client_ws).await {
            SignalingMessage::SessionRejected {
                code,
                active_host_id,
                ..
            } => {
                assert_eq!(code, ErrorCode::AlreadyControlling);
                assert_eq!(active_host_id.as_deref(), Some("alice-pc-1"));
                break;
            }
            SignalingMessage::HostList { .. } => continue,
            other => panic!("expected AlreadyControlling, got {other:?}"),
        }
    }

    // 7. 显式切换（force_switch=true）：旧设备 host1 收到 SessionClose，新设备 host2 建立会话
    send_msg(
        &mut alice_client_ws,
        &SignalingMessage::SessionRequest {
            host_id: "alice-pc-2".to_string(),
            client_name: "Alice Phone".to_string(),
            force_switch: true,
        },
    )
    .await;
    let sid2 = loop {
        match recv_msg(&mut alice_client_ws).await {
            SignalingMessage::SessionAccepted {
                session_id, host, ..
            } => {
                assert_eq!(host.host_id, "alice-pc-2");
                break session_id;
            }
            SignalingMessage::SessionClose { session_id, .. } => assert_eq!(session_id, sid1),
            SignalingMessage::HostList { .. } => continue,
            other => panic!("expected SessionAccepted for pc-2, got {other:?}"),
        }
    };
    match recv_msg(&mut host1_ws).await {
        SignalingMessage::SessionClose {
            session_id, reason, ..
        } => {
            assert_eq!(session_id, sid1);
            assert_eq!(reason.as_deref(), Some("switched_target_device"));
        }
        other => panic!("expected SessionClose on host1, got {other:?}"),
    }
    match recv_msg(&mut host2_ws).await {
        SignalingMessage::IncomingSession { session_id, .. } => assert_eq!(session_id, sid2),
        other => panic!("expected IncomingSession on host2, got {other:?}"),
    }

    // 8. host2 离线后仍保留在账号绑定列表中（online=false）
    drop(host2_ws);
    loop {
        match recv_msg(&mut alice_client_ws).await {
            SignalingMessage::HostList { hosts, .. } => {
                if let Some(h2) = hosts.iter().find(|h| h.host_id == "alice-pc-2")
                    && !h2.online
                {
                    break;
                }
            }
            SignalingMessage::SessionClose { .. } => continue,
            other => panic!("expected offline HostList update, got {other:?}"),
        }
    }
}

#[tokio::test]
async fn login_rate_limiting_and_token_revocation() {
    let (_, state) = spawn_test_server(2).await;
    let (_, token) = state
        .accounts()
        .register("limit@example.com", "ValidPass99", None, "test")
        .await
        .expect("register");

    assert!(state.accounts().verify_token(&token).await.is_some());
    state.accounts().revoke_token(&token).await.expect("revoke");
    assert!(state.accounts().verify_token(&token).await.is_none());

    for _ in 0..2 {
        let err = state
            .accounts()
            .login("limit@example.com", "WrongPass99", "test")
            .await
            .expect_err("wrong pass");
        assert_eq!(err.0, ErrorCode::AuthFailed);
    }

    let limited = state
        .accounts()
        .login("limit@example.com", "ValidPass99", "test")
        .await
        .expect_err("rate limited");
    assert_eq!(limited.0, ErrorCode::RateLimited);
}

#[tokio::test]
async fn single_controller_per_device_blocks_second_controller_until_release() {
    let (ws_url, state) = spawn_test_server(5).await;
    let (_, token) = state
        .accounts()
        .register("mutex@example.com", "MutexPass123", Some("Mutex"), "test")
        .await
        .expect("register");

    let (mut host_ws, _) = connect_async(&ws_url).await.expect("host connect");
    send_msg(
        &mut host_ws,
        &SignalingMessage::HostRegister {
            token: token.clone(),
            host_id: "win-mutex-01".to_string(),
            display_name: "Workstation".to_string(),
            monitors: sample_monitors(),
            capabilities: sample_caps(),
        },
    )
    .await;
    let _ = recv_msg(&mut host_ws).await;

    // 同一账号的两个控制端（例如电脑浏览器 + 手机浏览器）同时在线
    let (mut ctrl_a, _) = connect_async(&ws_url).await.expect("ctrl_a");
    let (mut ctrl_b, _) = connect_async(&ws_url).await.expect("ctrl_b");
    send_msg(
        &mut ctrl_a,
        &SignalingMessage::ClientAuth {
            token: token.clone(),
            device: None,
        },
    )
    .await;
    send_msg(
        &mut ctrl_b,
        &SignalingMessage::ClientAuth {
            token,
            device: None,
        },
    )
    .await;
    let _ = recv_msg(&mut ctrl_a).await;
    let _ = recv_msg(&mut ctrl_b).await;

    // 控制端 A 成功接管 win-mutex-01
    send_msg(
        &mut ctrl_a,
        &SignalingMessage::SessionRequest {
            host_id: "win-mutex-01".to_string(),
            client_name: "Laptop Chrome".to_string(),
            force_switch: false,
        },
    )
    .await;
    let sid_a = loop {
        match recv_msg(&mut ctrl_a).await {
            SignalingMessage::SessionAccepted {
                session_id, host, ..
            } => {
                assert_eq!(host.active_client_name.as_deref(), Some("Laptop Chrome"));
                break session_id;
            }
            SignalingMessage::HostList { .. } => continue,
            other => panic!("expected SessionAccepted for ctrl_a, got {other:?}"),
        }
    };
    let _ = recv_msg(&mut host_ws).await;

    // 控制端 B 尝试连接同一台设备（即使传 force_switch=true）必须被 HostBusy 严格拒绝
    for force in [false, true] {
        send_msg(
            &mut ctrl_b,
            &SignalingMessage::SessionRequest {
                host_id: "win-mutex-01".to_string(),
                client_name: "Phone Safari".to_string(),
                force_switch: force,
            },
        )
        .await;
        loop {
            match recv_msg(&mut ctrl_b).await {
                SignalingMessage::SessionRejected { code, reason, .. } => {
                    assert_eq!(code, ErrorCode::HostBusy);
                    assert!(reason.contains("Laptop Chrome"));
                    break;
                }
                SignalingMessage::HostList { hosts, .. } => {
                    assert_eq!(
                        hosts[0].active_client_name.as_deref(),
                        Some("Laptop Chrome")
                    );
                    continue;
                }
                other => panic!("expected HostBusy for ctrl_b, got {other:?}"),
            }
        }
    }

    // 控制端 A 主动关闭会话后，控制端 B 立刻可以合法接管
    send_msg(
        &mut ctrl_a,
        &SignalingMessage::SessionClose {
            session_id: sid_a,
            reason: Some("done".to_string()),
        },
    )
    .await;
    let _ = recv_msg(&mut host_ws).await;

    send_msg(
        &mut ctrl_b,
        &SignalingMessage::SessionRequest {
            host_id: "win-mutex-01".to_string(),
            client_name: "Phone Safari".to_string(),
            force_switch: false,
        },
    )
    .await;
    loop {
        match recv_msg(&mut ctrl_b).await {
            SignalingMessage::SessionAccepted { host, .. } => {
                assert_eq!(host.active_client_name.as_deref(), Some("Phone Safari"));
                break;
            }
            SignalingMessage::HostList { .. } => continue,
            other => panic!("expected ctrl_b to connect after release, got {other:?}"),
        }
    }
}

/// 通过 HTTP 解绑已建立会话的设备，验证两个 WebSocket 均收到撤销通知。
#[tokio::test]
async fn unbind_device_delivers_session_close_to_active_host_and_client() {
    let (ws_url, state) = spawn_test_server(5).await;
    let (_, token) = state
        .accounts()
        .register("unbind@example.com", "UnbindPass123", None, "test")
        .await
        .expect("register");
    let host_id = "unbind-pc";

    timeout(Duration::from_secs(5), async {
        let (mut host, _) = connect_async(&ws_url).await.expect("host connect");
        send_msg(
            &mut host,
            &SignalingMessage::HostRegister {
                token: token.clone(),
                host_id: host_id.to_string(),
                display_name: "Workstation".to_string(),
                monitors: sample_monitors(),
                capabilities: sample_caps(),
            },
        )
        .await;
        assert!(matches!(recv_msg(&mut host).await, SignalingMessage::HostRegistered { .. }));

        let (mut client, _) = connect_async(&ws_url).await.expect("client connect");
        send_msg(&mut client, &SignalingMessage::ClientAuth { token: token.clone(), device: None }).await;
        assert!(matches!(recv_msg(&mut client).await, SignalingMessage::ClientAuthenticated { .. }));
        send_msg(
            &mut client,
            &SignalingMessage::SessionRequest {
                host_id: host_id.to_string(),
                client_name: "Controller".to_string(),
                force_switch: false,
            },
        )
        .await;
        let active_session_id = loop {
            match recv_msg(&mut client).await {
                SignalingMessage::HostList { .. } => continue,
                SignalingMessage::SessionAccepted { session_id, .. } => break session_id,
                other => panic!("expected SessionAccepted, got {other:?}"),
            }
        };
        assert!(matches!(recv_msg(&mut host).await,
            SignalingMessage::IncomingSession { session_id, .. } if session_id == active_session_id
        ));

        let addr = ws_url.trim_start_matches("ws://").trim_end_matches("/ws");
        let mut http = TcpStream::connect(addr).await.expect("HTTP connect");
        let request = format!(
            "DELETE /api/devices/{host_id} HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n"
        );
        http.write_all(request.as_bytes()).await.expect("send DELETE");
        let mut response = String::new();
        http.read_to_string(&mut response).await.expect("read DELETE response");
        assert!(response.starts_with("HTTP/1.1 200 "), "{response}");

        for (peer, socket) in [("host", &mut host), ("client", &mut client)] {
            match recv_msg(socket).await {
                SignalingMessage::SessionClose { session_id, reason } => {
                    assert_eq!(session_id, active_session_id, "{peer}");
                    assert_eq!(reason.as_deref(), Some("device_unbound"), "{peer}");
                }
                other => panic!("expected SessionClose on {peer}, got {other:?}"),
            }
        }
        assert!(matches!(recv_msg(&mut client).await,
            SignalingMessage::HostList { hosts, active_host_id: None, .. } if hosts.is_empty()
        ));
        assert_eq!(state.total_online_hosts().await, 0);
    })
    .await
    .expect("device unbind notifies both peers promptly");
}

/// 验证重复认证入口均拒绝改变连接身份，且原控制端仍能查询设备。
#[tokio::test]
async fn authenticated_connections_reject_reauthentication() {
    let (ws_url, state) = spawn_test_server(5).await;
    let (_, token) = state
        .accounts()
        .register("role@example.com", "RolePass123", None, "test")
        .await
        .expect("register");
    let host_register = SignalingMessage::HostRegister {
        token: token.clone(),
        host_id: "role-pc".to_string(),
        display_name: "Workstation".to_string(),
        monitors: sample_monitors(),
        capabilities: sample_caps(),
    };
    let client_auth = SignalingMessage::ClientAuth {
        token,
        device: None,
    };

    timeout(Duration::from_secs(5), async {
        let (mut host, _) = connect_async(&ws_url).await.expect("host connect");
        send_msg(&mut host, &host_register).await;
        assert!(matches!(
            recv_msg(&mut host).await,
            SignalingMessage::HostRegistered { .. }
        ));
        send_msg(&mut host, &client_auth).await;
        assert!(matches!(
            recv_msg(&mut host).await,
            SignalingMessage::Error {
                code: ErrorCode::InvalidPayload,
                ..
            }
        ));

        let (mut client, _) = connect_async(&ws_url).await.expect("client connect");
        send_msg(&mut client, &client_auth).await;
        assert!(matches!(
            recv_msg(&mut client).await,
            SignalingMessage::ClientAuthenticated { .. }
        ));
        for msg in [
            client_auth,
            host_register,
            SignalingMessage::HostLoginRegister {
                email: "role@example.com".to_string(),
                password: "RolePass123".to_string(),
                register_if_missing: false,
                host_id: "role-other-pc".to_string(),
                display_name: "Other workstation".to_string(),
                monitors: sample_monitors(),
                capabilities: sample_caps(),
            },
        ] {
            send_msg(&mut client, &msg).await;
            assert!(matches!(
                recv_msg(&mut client).await,
                SignalingMessage::Error {
                    code: ErrorCode::InvalidPayload,
                    ..
                }
            ));
        }
        send_msg(&mut client, &SignalingMessage::ClientListHosts).await;
        assert!(matches!(recv_msg(&mut client).await,
            SignalingMessage::HostList { hosts, .. } if hosts.len() == 1 && hosts[0].online
        ));
    })
    .await
    .expect("authenticated connections respond promptly");
}

#[tokio::test]
async fn password_reset_verifies_code_rotates_password_and_revokes_tokens() {
    let (_, state) = spawn_test_server(5).await;

    let (_, old_token) = state
        .accounts()
        .register("reset@example.com", "OldPass123", Some("ResetUser"), "test")
        .await
        .expect("register");
    assert!(state.accounts().verify_token(&old_token).await.is_some());

    // 未注册邮箱返回 None 且不报错
    let missing = state
        .accounts()
        .prepare_password_reset("nobody@example.com")
        .await
        .expect("prepare missing");
    assert!(missing.is_none());

    // 已注册邮箱签发 6 位验证码，冷却期内禁止重复发送
    let (_, code) = state
        .accounts()
        .prepare_password_reset("reset@example.com")
        .await
        .expect("prepare reset")
        .expect("user exists");
    assert_eq!(code.len(), 6);
    assert!(code.bytes().all(|b| b.is_ascii_digit()));

    let cooldown_err = state
        .accounts()
        .prepare_password_reset("reset@example.com")
        .await
        .expect_err("cooldown enforced");
    assert_eq!(cooldown_err.0, ErrorCode::RateLimited);

    // 错误验证码被拒
    let wrong_code = if code == "000000" { "111111" } else { "000000" };
    let wrong_err = state
        .accounts()
        .confirm_password_reset("reset@example.com", wrong_code, "NewPass456")
        .await
        .expect_err("wrong code rejected");
    assert_eq!(wrong_err.0, ErrorCode::AuthFailed);

    // 正确验证码重置密码并吊销全部旧会话令牌
    state
        .accounts()
        .confirm_password_reset("reset@example.com", &code, "NewPass456")
        .await
        .expect("confirm reset");
    assert!(state.accounts().verify_token(&old_token).await.is_none());

    // 旧密码失效，新密码可正常登录，验证码不可复用
    let old_login = state
        .accounts()
        .login("reset@example.com", "OldPass123", "test")
        .await
        .expect_err("old password rejected");
    assert_eq!(old_login.0, ErrorCode::AuthFailed);

    let (_, new_token) = state
        .accounts()
        .login("reset@example.com", "NewPass456", "test")
        .await
        .expect("new password login");
    assert!(state.accounts().verify_token(&new_token).await.is_some());

    let replay = state
        .accounts()
        .confirm_password_reset("reset@example.com", &code, "Another789")
        .await
        .expect_err("code cannot be replayed");
    assert_eq!(replay.0, ErrorCode::AuthFailed);
}

/// 验证注册验证码的格式、尝试上限、冷却、回滚和一次性消费。
#[tokio::test]
async fn registration_verification_is_rate_limited_and_consumed() {
    let accounts = AccountStore::open(None, 5, 60, 1).unwrap();
    let (email, code) = accounts
        .prepare_register_verification(" Verify@Example.COM ")
        .await
        .unwrap();
    assert_eq!(email, "verify@example.com");
    assert_eq!(code.len(), 6);
    assert!(code.bytes().all(|b| b.is_ascii_digit()));
    assert_eq!(
        accounts
            .prepare_register_verification(&email)
            .await
            .unwrap_err()
            .0,
        ErrorCode::RateLimited
    );
    let password = "VerifyPass123";
    for _ in 0..5 {
        assert_eq!(
            accounts
                .register_with_verification(&email, password, None, "abc", "test")
                .await
                .unwrap_err()
                .0,
            ErrorCode::InvalidPayload
        );
    }
    let wrong_code = if code == "000000" { "111111" } else { "000000" };
    for _ in 0..5 {
        let error = accounts
            .register_with_verification(&email, password, None, wrong_code, "test")
            .await
            .unwrap_err();
        assert_eq!(
            error,
            (
                ErrorCode::AuthFailed,
                "注册验证码不正确，请检查后重试".to_string()
            )
        );
    }
    let error = accounts
        .register_with_verification(&email, password, None, &code, "test")
        .await
        .unwrap_err();
    assert_eq!(
        error,
        (
            ErrorCode::AuthFailed,
            "注册验证码已过期或错误次数过多，请重新获取".to_string()
        )
    );

    accounts.rollback_register_verification(&email).await;
    let (_, code) = accounts
        .prepare_register_verification(&email)
        .await
        .unwrap();
    let (user, token) = accounts
        .register_with_verification(&email, password, Some("Verified"), &code, "test")
        .await
        .unwrap();
    assert_eq!(accounts.verify_token(&token).await, Some(user));
    assert_eq!(
        accounts
            .prepare_register_verification(&email)
            .await
            .unwrap_err()
            .0,
        ErrorCode::EmailAlreadyExists
    );
    assert_eq!(
        accounts
            .register_with_verification(&email, password, None, &code, "test")
            .await
            .unwrap_err()
            .0,
        ErrorCode::AuthFailed
    );
}

fn sample_client_device() -> ClientDeviceInfo {
    ClientDeviceInfo {
        device_id: "android-01".to_string(),
        display_name: "Android Controller".to_string(),
        device_kind: DeviceKind::Mobile,
        os: DeviceOs::Android,
        linked_host_id: Some("desk-host".to_string()),
    }
}

async fn request_json(
    addr: &str,
    method: &str,
    path: &str,
    token: Option<&str>,
    body: &str,
) -> (u16, serde_json::Value) {
    let mut stream = TcpStream::connect(addr).await.expect("HTTP connect");
    let authorization = token
        .map(|token| format!("Authorization: Bearer {token}\r\n"))
        .unwrap_or_default();
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\n{authorization}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len(),
    );
    stream
        .write_all(request.as_bytes())
        .await
        .expect("send request");
    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .await
        .expect("read response");
    let (headers, body) = response.split_once("\r\n\r\n").expect("HTTP response");
    let status = headers.split_whitespace().nth(1).unwrap().parse().unwrap();
    (status, serde_json::from_str(body).expect("response JSON"))
}

/// HTTP 登录绑定设备，WebSocket 更新在线状态，解绑后实时移除列表项。
#[tokio::test]
async fn client_device_auto_binding_broadcasts_presence_and_removal() {
    timeout(Duration::from_secs(10), async {
        let (url, state) = spawn_test_server(5).await;
        let addr = url.trim_start_matches("ws://").trim_end_matches("/ws");
        let (_, observer_token) = state.accounts()
            .register("device@example.com", "DevicePass123", None, "test").await.unwrap();
        let device = sample_client_device();
        let login_body = serde_json::json!({
            "email": "device@example.com", "password": "DevicePass123", "device": &device,
        });
        let (status, response) = request_json(addr, "POST", "/api/auth/login", None, &login_body.to_string()).await;
        assert_eq!(status, 200);
        let login_token = response["access_token"].as_str().unwrap().to_owned();
        let (status, response) = request_json(addr, "GET", "/api/devices", Some(&observer_token), "").await;
        assert_eq!(status, 200);
        let offline: Vec<ClientDeviceSummary> = serde_json::from_value(response["client_devices"].clone()).unwrap();
        assert_eq!(offline.len(), 1);
        assert_eq!(offline[0].device_id, device.device_id);
        assert!(!offline[0].online);

        let (mut observer, _) = connect_async(&url).await.expect("observer connect");
        send_msg(&mut observer, &SignalingMessage::ClientAuth { token: observer_token.clone(), device: None }).await;
        assert!(matches!(recv_msg(&mut observer).await,
            SignalingMessage::ClientAuthenticated { client_devices, .. } if client_devices == offline));

        let (mut client, _) = connect_async(&url).await.expect("client connect");
        let standalone = ClientDeviceInfo { device_id: "ws-only-01".to_string(), ..device };
        let auth = SignalingMessage::ClientAuth { token: login_token, device: Some(standalone.clone()) };
        send_msg(&mut client, &auth).await;
        let SignalingMessage::ClientAuthenticated { client_devices, .. } = recv_msg(&mut client).await else {
            panic!("expected ClientAuthenticated");
        };
        assert_eq!(client_devices.len(), 2);
        assert_eq!(client_devices[0].device_id, standalone.device_id);
        assert!(client_devices[0].online);
        assert_eq!(client_devices[0].linked_host_id, standalone.linked_host_id);
        assert_eq!(client_devices[1], offline[0]);
        assert!(matches!(recv_msg(&mut observer).await,
            SignalingMessage::HostList { client_devices: devices, .. } if devices == client_devices));

        client.close(None).await.expect("close client");
        assert!(matches!(recv_msg(&mut observer).await,
            SignalingMessage::HostList { client_devices, .. }
                if client_devices.len() == 2 && client_devices.iter().all(|device| !device.online)));

        let path = format!("/api/devices/{}", standalone.device_id);
        let (status, _) = request_json(addr, "DELETE", &path, Some(&observer_token), "").await;
        assert_eq!(status, 200);
        assert!(matches!(recv_msg(&mut observer).await,
            SignalingMessage::HostList { client_devices, .. } if client_devices == offline));
        let (status, _) = request_json(addr, "DELETE", &path, Some(&observer_token), "").await;
        assert_eq!(status, 404);
    }).await.expect("device changes published promptly");
}

/// 保留无邮件模式的 HTTP 验证码注册与健康检查兼容行为。
#[tokio::test]
async fn http_registration_uses_supplied_code_without_mailer() {
    timeout(Duration::from_secs(10), async {
        let (url, state) = spawn_test_server(5).await;
        let addr = url.trim_start_matches("ws://").trim_end_matches("/ws");
        let (status, health) = request_json(addr, "GET", "/api/health", None, "").await;
        assert_eq!(status, 200);
        assert_eq!(health["register_verification_required"], false);
        let email = "signup@example.com";
        let body = serde_json::json!({ "email": email });
        let (status, body) = request_json(addr, "POST", "/api/auth/register/code", None, &body.to_string()).await;
        assert_eq!(status, 500);
        assert_eq!(body["code"], "internal_error");
        let (_, code) = state.accounts().prepare_register_verification(email).await.unwrap();
        let body = serde_json::json!({
            "email": email, "password": "SignupPass123", "code": code, "device": sample_client_device(),
        }).to_string();
        let (status, registration) = request_json(addr, "POST", "/api/auth/register", None, &body).await;
        assert_eq!(status, 201);
        let token = registration["access_token"].as_str().unwrap();
        let (_, devices) = request_json(addr, "GET", "/api/devices", Some(token), "").await;
        assert_eq!(devices["client_devices"][0]["device_id"], "android-01");
        assert_eq!(devices["client_devices"][0]["online"], false);
        let (status, _) = request_json(addr, "POST", "/api/auth/register", None, &body).await;
        assert_eq!(status, 401);
    }).await.expect("registration completes promptly");
}

/// 启用邮件配置后，HTTP 注册缺少验证码时直接拒绝，无需访问邮件服务。
#[tokio::test]
async fn http_registration_requires_code_when_mailer_is_configured() {
    timeout(Duration::from_secs(10), async {
        let (url, state) = spawn_test_server_with_config(SignalingConfig {
            data_dir: None,
            mail: Some(MailConfig {
                from_email: "telekin@example.com".to_string(),
                resend_api_key: Some("test-placeholder".to_string()),
                ..MailConfig::default()
            }),
            ..SignalingConfig::default()
        })
        .await;
        let addr = url.trim_start_matches("ws://").trim_end_matches("/ws");
        let (status, health) = request_json(addr, "GET", "/api/health", None, "").await;
        assert_eq!(status, 200);
        assert_eq!(health["register_verification_required"], true);
        let email = "required@example.com";
        let mut body = serde_json::json!({ "email": email, "password": "RequiredPass123" });
        let (status, error) =
            request_json(addr, "POST", "/api/auth/register", None, &body.to_string()).await;
        assert_eq!(status, 400);
        assert_eq!(error["code"], "invalid_payload");
        let (_, code) = state
            .accounts()
            .prepare_register_verification(email)
            .await
            .unwrap();
        body["code"] = code.into();
        let (status, _) =
            request_json(addr, "POST", "/api/auth/register", None, &body.to_string()).await;
        assert_eq!(status, 201);
    })
    .await
    .expect("verified registration completes promptly");
}

/// 旧快照无需预迁移即可加载，新验证码和控制端记录可跨重启保留。
#[tokio::test]
async fn legacy_json_snapshot_retains_new_registration_and_device_data() {
    let folder = std::env::temp_dir().join(format!("telekin-accounts-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&folder).unwrap();
    let snapshot = folder.join("accounts.json");
    std::fs::write(
        &snapshot,
        r#"{"schema_version":2,"users":{},"email_to_user":{},"tokens":{},"devices":{}}"#,
    )
    .unwrap();
    let (email, code) = AccountStore::open(Some(&folder), 5, 60, 1)
        .unwrap()
        .prepare_register_verification("json@example.com")
        .await
        .unwrap();
    let store = AccountStore::open(Some(&folder), 5, 60, 1).unwrap();
    let (user, token) = store
        .register_with_verification(&email, "SnapshotPass123", None, &code, "test")
        .await
        .unwrap();
    let mut device = sample_client_device();
    device.display_name = format!(" {} ", "设".repeat(65));
    let bound = store
        .bind_or_update_client_device(&user.user_id, &device)
        .await
        .unwrap();
    assert_eq!(bound.display_name.chars().count(), 64);
    drop(store);
    let store = AccountStore::open(Some(&folder), 5, 60, 1).unwrap();
    assert_eq!(store.verify_token(&token).await.as_ref(), Some(&user));
    let persisted = store.list_user_client_devices(&user.user_id).await;
    assert_eq!(persisted.len(), 1);
    assert_eq!(persisted[0].device_id, device.device_id);
    assert_eq!(persisted[0].bound_at_ms, bound.bound_at_ms);
    assert!(
        store
            .unbind_client_device(&user.user_id, &device.device_id)
            .await
            .unwrap()
    );
    assert_eq!(
        store
            .register_with_verification(&email, "SnapshotPass123", None, &code, "test")
            .await
            .unwrap_err()
            .0,
        ErrorCode::AuthFailed
    );
    std::fs::remove_file(snapshot).unwrap();
    std::fs::remove_dir(folder).unwrap();
}
