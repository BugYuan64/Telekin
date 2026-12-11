//! `telekin-signaling` v2 邮箱账号绑定、账号隔离与单设备独占控制集成测试。

use futures_util::{SinkExt, StreamExt};
use telekin_protocol::{ErrorCode, HostCapabilities, MonitorInfo, SignalingMessage};
use telekin_signaling::{SignalingConfig, SignalingState, build_router};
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
    send_msg(&mut bob_client_ws, &SignalingMessage::ClientAuth { token: bob_token }).await;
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
            SignalingMessage::SessionAccepted { session_id, host, .. } => {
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
            SignalingMessage::SessionAccepted { session_id, host, .. } => {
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
    send_msg(&mut ctrl_a, &SignalingMessage::ClientAuth { token: token.clone() }).await;
    send_msg(&mut ctrl_b, &SignalingMessage::ClientAuth { token }).await;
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
            SignalingMessage::SessionAccepted { session_id, host, .. } => {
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
                    assert_eq!(hosts[0].active_client_name.as_deref(), Some("Laptop Chrome"));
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
        send_msg(&mut client, &SignalingMessage::ClientAuth { token: token.clone() }).await;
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
            SignalingMessage::HostList { hosts, active_host_id: None } if hosts.is_empty()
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
    let client_auth = SignalingMessage::ClientAuth { token };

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
