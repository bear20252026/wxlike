//! 纯客户端 WS 实时长连接：握手、服务端推送、断线重连、凭据拒绝。

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;
use wxlike_core::Envelope;
use wxlike_transport_client::{spawn_realtime, ws_url, RealtimeConfig, RealtimeEvent};
use wxlike_wire::WireFrame;

type ServerSocket = WebSocketStream<TcpStream>;

async fn recv_frame(sock: &mut ServerSocket) -> WireFrame {
    loop {
        let msg = sock.next().await.unwrap().unwrap();
        match msg {
            Message::Binary(bytes) => return WireFrame::from_bytes(&bytes).unwrap(),
            Message::Ping(_) | Message::Pong(_) => continue,
            other => panic!("unexpected ws message: {other:?}"),
        }
    }
}

async fn send_frame(sock: &mut ServerSocket, frame: &WireFrame) {
    sock.send(Message::Binary(frame.to_bytes().unwrap()))
        .await
        .unwrap();
}

async fn accept_v3_hello(sock: &mut ServerSocket, expect_token: &str) -> String {
    let device_id = match recv_frame(sock).await {
        WireFrame::ClientHello {
            device_id,
            protocol,
            caps,
        } => {
            assert_eq!(protocol, wxlike_wire::PROTOCOL_V3);
            assert_eq!(caps, wxlike_wire::CAP_RESUME);
            assert!(!device_id.is_empty());
            device_id
        }
        other => panic!("expected ClientHello, got {other:?}"),
    };
    match recv_frame(sock).await {
        WireFrame::Hello { token } => assert_eq!(token, expect_token),
        other => panic!("expected Hello, got {other:?}"),
    }
    send_frame(
        sock,
        &WireFrame::HelloAck {
            user_id: "u-1".to_string(),
            session_id: "s-1".to_string(),
        },
    )
    .await;
    send_frame(
        sock,
        &WireFrame::Auth {
            user_id: "u-1".to_string(),
            device_id: device_id.clone(),
            session_id: "s-1".to_string(),
            version: wxlike_wire::PROTOCOL_V3,
        },
    )
    .await;
    match recv_frame(sock).await {
        WireFrame::Subscribe { scopes } => assert_eq!(scopes, vec!["conv:*".to_string()]),
        other => panic!("expected Subscribe, got {other:?}"),
    }
    device_id
}

#[test]
fn ws_url_maps_http_schemes() {
    assert_eq!(
        ws_url("http://127.0.0.1:8080", "/ws").unwrap(),
        "ws://127.0.0.1:8080/ws"
    );
    assert_eq!(
        ws_url("https://wxlike.example/", "ws").unwrap(),
        "wss://wxlike.example/ws"
    );
    assert_eq!(
        ws_url("ws://127.0.0.1:9/base", "").unwrap(),
        "ws://127.0.0.1:9/base"
    );
    assert!(ws_url("ftp://example.invalid", "/ws").is_err());
}

#[tokio::test]
async fn realtime_receives_server_push_without_polling() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let pushed = Envelope::direct("conv-1", "u-2", vec!["u-1".to_string()], 7, "pushed");
    let expected = pushed.clone();
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut sock = tokio_tungstenite::accept_async(stream).await.unwrap();
        accept_v3_hello(&mut sock, "tok-1").await;
        send_frame(&mut sock, &WireFrame::Msg(pushed)).await;
        // 客户端停止后连接关闭，服务端任务即可结束。
        let _ = sock.next().await;
    });

    let (tx, mut rx) = mpsc::unbounded_channel();
    let cfg = RealtimeConfig::new(format!("http://{addr}"), "tok-1");
    let mut handle = spawn_realtime(cfg, move |ev| {
        let _ = tx.send(ev);
    });

    let mut saw_connected = false;
    let mut received = None;
    for _ in 0..4 {
        let ev = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .unwrap()
            .unwrap();
        match ev {
            RealtimeEvent::Connected {
                user_id,
                session_id,
            } => {
                assert_eq!(user_id, "u-1");
                assert_eq!(session_id, "s-1");
                saw_connected = true;
            }
            RealtimeEvent::Message(env) => {
                received = Some(env);
                break;
            }
            other => panic!("unexpected event {other:?}"),
        }
    }
    assert!(saw_connected, "must see Connected after Auth");
    let env = received.expect("must receive pushed message");
    assert_eq!(env.conv_id, expected.conv_id);
    assert_eq!(env.msg_id, expected.msg_id);
    assert!(handle.is_connected());
    handle.stop();
    assert!(!handle.is_connected());
    let _ = tokio::time::timeout(Duration::from_secs(5), server).await;
}

#[tokio::test]
async fn realtime_reconnects_after_disconnect() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        for round in 0..2 {
            let (stream, _) = listener.accept().await.unwrap();
            let mut sock = tokio_tungstenite::accept_async(stream).await.unwrap();
            accept_v3_hello(&mut sock, "tok-2").await;
            if round == 0 {
                // 首连握手后直接断开，迫使客户端重连。
                drop(sock);
            } else {
                send_frame(
                    &mut sock,
                    &WireFrame::Msg(Envelope::direct("conv-2", "u-2", Vec::new(), 1, "back")),
                )
                .await;
                let _ = sock.next().await;
            }
        }
    });

    let (tx, mut rx) = mpsc::unbounded_channel();
    let mut cfg = RealtimeConfig::new(format!("http://{addr}"), "tok-2");
    cfg.reconnect_min = Duration::from_millis(20);
    cfg.reconnect_max = Duration::from_millis(100);
    let mut handle = spawn_realtime(cfg, move |ev| {
        let _ = tx.send(ev);
    });

    let mut connected_count = 0;
    let mut saw_reconnecting = false;
    let mut got_message = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while tokio::time::Instant::now() < deadline && !got_message {
        let Ok(Some(ev)) = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await else {
            break;
        };
        match ev {
            RealtimeEvent::Connected { .. } => connected_count += 1,
            RealtimeEvent::Reconnecting { .. } => saw_reconnecting = true,
            RealtimeEvent::Message(env) => {
                assert_eq!(env.conv_id, "conv-2");
                got_message = true;
            }
            RealtimeEvent::Disconnected { .. } => {}
            other => panic!("unexpected event {other:?}"),
        }
    }
    assert!(connected_count >= 2, "must reconnect: {connected_count}");
    assert!(saw_reconnecting, "must emit Reconnecting");
    assert!(got_message, "must receive message after reconnect");
    handle.stop();
    let _ = tokio::time::timeout(Duration::from_secs(5), server).await;
}

#[tokio::test]
async fn realtime_stops_on_hello_reject() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut sock = tokio_tungstenite::accept_async(stream).await.unwrap();
        accept_v3_hello(&mut sock, "tok-3").await;
        send_frame(
            &mut sock,
            &WireFrame::HelloReject {
                reason: "bad token".to_string(),
            },
        )
        .await;
        let _ = sock.next().await;
    });

    let (tx, mut rx) = mpsc::unbounded_channel();
    let cfg = RealtimeConfig::new(format!("http://{addr}"), "tok-3");
    let mut handle = spawn_realtime(cfg, move |ev| {
        let _ = tx.send(ev);
    });
    let mut rejected = None;
    for _ in 0..3 {
        let ev = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .unwrap()
            .unwrap();
        if let RealtimeEvent::Rejected { reason } = ev {
            rejected = Some(reason);
            break;
        }
    }
    assert_eq!(rejected.as_deref(), Some("bad token"));
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(rx.try_recv().is_err(), "must not reconnect after Reject");
    assert!(handle.status().last_error.contains("bad token"));
    handle.stop();
    let _ = tokio::time::timeout(Duration::from_secs(5), server).await;
}
