//! 共享 wire 帧的往返/互操作测试（#685 起浏览器与 hub 共用 `wxlike-wire`）。
//!
//! 历史上这里把浏览器侧 wire 镜像与 hub 帧双向解码，防止 bincode 位置编码
//! 漂移；#685 后两侧是同一份 `wxlike_wire::WireFrame`（`wxlike_net::wire` 即其
//! re-export），测试改为钉住共享 codec 的变体序号、protocol 常量，以及
//! `wxlike_core::Envelope` 与帧的互操作（core 的 `Envelope` 同样 re-export 自
//! `wxlike_wire`）。

use wxlike_core::Envelope;
use wxlike_net::wire::{MsgBody, WireFrame, CAP_RESUME, PROTOCOL_V3};

#[test]
fn browser_client_hello_is_the_server_frame() {
    let frame = WireFrame::ClientHello {
        device_id: "web-abc".into(),
        protocol: PROTOCOL_V3,
        caps: CAP_RESUME,
    };
    let bytes = frame.to_bytes().expect("encode");
    let server = WireFrame::from_bytes(&bytes).expect("decode");
    match server {
        WireFrame::ClientHello {
            device_id,
            protocol,
            caps,
        } => {
            assert_eq!(device_id, "web-abc");
            assert_eq!(protocol, 3);
            assert_eq!(caps, 2);
        }
        other => panic!("decoded wrong variant: {other:?}"),
    }
}

#[test]
fn browser_hello_and_subscribe_match_the_server() {
    let hello = WireFrame::Hello {
        token: "tok".into(),
    };
    let bytes = hello.to_bytes().expect("encode");
    assert!(matches!(
        WireFrame::from_bytes(&bytes).expect("decode"),
        WireFrame::Hello { token } if token == "tok"
    ));

    let subscribe = WireFrame::Subscribe {
        scopes: vec!["conv:*".into(), "conv:g-1".into()],
    };
    let bytes = subscribe.to_bytes().expect("encode");
    match WireFrame::from_bytes(&bytes).expect("decode") {
        WireFrame::Subscribe { scopes } => {
            assert_eq!(scopes, vec!["conv:*".to_string(), "conv:g-1".to_string()]);
        }
        other => panic!("decoded wrong variant: {other:?}"),
    }
}

#[test]
fn server_auth_and_resume_decode_in_the_browser() {
    let auth = WireFrame::Auth {
        user_id: "u-alice".into(),
        device_id: "web-abc".into(),
        session_id: "s-1".into(),
        version: 3,
    };
    let bytes = auth.to_bytes().expect("server encode");
    match WireFrame::from_bytes(&bytes).expect("browser decode") {
        WireFrame::Auth {
            user_id,
            device_id,
            version,
            ..
        } => {
            assert_eq!(user_id, "u-alice");
            assert_eq!(device_id, "web-abc");
            assert_eq!(version, 3);
        }
        other => panic!("decoded wrong variant: {other:?}"),
    }

    let resume = WireFrame::Resume {
        conv_id: "g-1".into(),
        cursor: 41,
    };
    let bytes = resume.to_bytes().expect("server encode");
    match WireFrame::from_bytes(&bytes).expect("browser decode") {
        WireFrame::Resume { conv_id, cursor } => {
            assert_eq!(conv_id, "g-1");
            assert_eq!(cursor, 41);
        }
        other => panic!("decoded wrong variant: {other:?}"),
    }
}

#[test]
fn server_message_decodes_into_the_browser_envelope() {
    let env = Envelope::text("d-alice~bob", "u-alice", 42, "hello");
    let bytes = WireFrame::Msg(env).to_bytes().expect("server encode");
    match WireFrame::from_bytes(&bytes).expect("browser decode") {
        WireFrame::Msg(env) => {
            assert_eq!(env.version, 2);
            assert_eq!(env.conv_id, "d-alice~bob");
            assert_eq!(env.sender, "u-alice");
            assert_eq!(env.seq, 42);
            assert_eq!(env.body, MsgBody::Text("hello".into()));
        }
        other => panic!("decoded wrong variant: {other:?}"),
    }
}
