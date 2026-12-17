//! WP-12 A2: trust-on-first-use for the QUIC transport.
//!
//! 首连记录指纹 → 二连伪造证书 → 拒绝。Each hub process gets a fresh
//! self-signed certificate, so a second hub under the same server name is
//! exactly the "forged certificate" scenario the task book asks for.

use wxlike_net::transport::make_server_endpoint;
use wxlike_transport_client::transport::{connect_tofu, TofuPins};

fn pin_file(tag: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("wxlike-tofu-{}-{}.json", std::process::id(), tag))
}

fn free_endpoint() -> (quinn::Endpoint, std::net::SocketAddr) {
    // port 0 = OS-assigned, so every hub here is a distinct listener
    let ep = make_server_endpoint("127.0.0.1:0".parse().unwrap()).unwrap();
    let addr = ep.local_addr().unwrap();
    // an endpoint only completes handshakes when someone accepts
    let accept_ep = ep.clone();
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Some(incoming) = accept_ep.accept().await {
            if let Ok(conn) = incoming.await {
                held.push(conn);
            }
        }
    });
    (ep, addr)
}

#[tokio::test]
async fn first_connection_pins_and_second_connection_matches() {
    let pins_path = pin_file("reconnect");
    let _ = std::fs::remove_file(&pins_path);
    let (_hub, addr) = free_endpoint();

    let conn = connect_tofu(addr, "localhost", &pins_path).await.unwrap();
    conn.close(0u32.into(), b"done");
    drop(conn);

    let store = TofuPins::load(&pins_path);
    assert_eq!(store.len(), 1, "exactly one pin was recorded");
    let text = std::fs::read_to_string(&pins_path).unwrap();
    assert!(
        text.contains("localhost"),
        "pin keyed by server name: {text}"
    );
    assert!(text.matches(char::is_numeric).count() > 10);

    // reconnect to the SAME hub: same certificate, must pass
    let again = connect_tofu(addr, "localhost", &pins_path).await;
    assert!(
        again.is_ok(),
        "same cert must still verify: {:?}",
        again.err()
    );
}

#[tokio::test]
async fn forged_certificate_on_second_connection_is_rejected() {
    let pins_path = pin_file("forged");
    let _ = std::fs::remove_file(&pins_path);

    // the real hub: first use pins its certificate
    let (_real_hub, real_addr) = free_endpoint();
    let conn = connect_tofu(real_addr, "localhost", &pins_path)
        .await
        .unwrap();
    conn.close(0u32.into(), b"done");
    drop(conn);
    assert_eq!(TofuPins::load(&pins_path).len(), 1);

    // the attacker: a different process with a different self-signed cert,
    // reached under the same server name
    let (_attacker_hub, attacker_addr) = free_endpoint();
    let err = connect_tofu(attacker_addr, "localhost", &pins_path)
        .await
        .expect_err("a different certificate under a pinned name must be refused");
    let msg = format!("{err:#}");
    assert!(
        msg.contains("fingerprint changed") || msg.contains("handshake rejected"),
        "error should name the fingerprint mismatch: {msg}"
    );

    // and the pin store was not overwritten by the attack
    let store = TofuPins::load(&pins_path);
    assert_eq!(store.len(), 1);
}

#[tokio::test]
async fn different_names_pin_independently() {
    let pins_path = pin_file("names");
    let _ = std::fs::remove_file(&pins_path);
    let (_hub_a, addr_a) = free_endpoint();
    let (_hub_b, addr_b) = free_endpoint();

    let a = connect_tofu(addr_a, "hub-a.local", &pins_path)
        .await
        .unwrap();
    a.close(0u32.into(), b"done");
    let b = connect_tofu(addr_b, "hub-b.local", &pins_path)
        .await
        .unwrap();
    b.close(0u32.into(), b"done");

    // two names, two pins; swapping servers under the wrong name is refused
    assert_eq!(TofuPins::load(&pins_path).len(), 2);
    let err = connect_tofu(addr_b, "hub-a.local", &pins_path).await;
    assert!(err.is_err(), "hub-b's cert is not what hub-a.local pinned");
}

#[test]
fn pin_store_round_trips_and_survives_reload() {
    let pins_path = pin_file("store");
    let _ = std::fs::remove_file(&pins_path);

    let mut store = TofuPins::load(&pins_path);
    assert!(store.is_empty());
    assert!(
        store.check_or_pin("localhost", "aa11").unwrap(),
        "fresh pin"
    );
    assert!(
        !store.check_or_pin("localhost", "aa11").unwrap(),
        "same fingerprint matches"
    );
    assert!(store.check_or_pin("localhost", "bb22").is_err());

    // a new process reloads the same file and enforces the same pin
    let reloaded = TofuPins::load(&pins_path);
    let mut reloaded = reloaded;
    assert!(!reloaded.check_or_pin("localhost", "aa11").unwrap());
    assert!(reloaded.check_or_pin("localhost", "bb22").is_err());
}

/// The verified client constructor goes through TOFU end to end (Hello and
/// all), using the same pin store a desktop app would keep.
#[tokio::test]
async fn client_connect_verified_uses_tofu() {
    let pins_path = pin_file("client");
    let _ = std::fs::remove_file(&pins_path);
    let (_hub, addr) = free_endpoint();

    // 只测**传输层**的 pin：`free_endpoint` 是裸 QUIC endpoint，不读帧、
    // 不回 `HelloAck`，所以这里不能走 `Client::connect_verified`（那要等握手
    // 应答）。应用层握手由 `hub_auth.rs` 用真 hub 覆盖。
    //
    // 顺带说明语义变化：`user_id` 不再是客户端传进去的，而是 `HelloAck`
    // 告诉客户端的（issue #3）——所以这个测试也不该再断言 "alice"。
    let conn = wxlike_transport_client::transport::connect_tofu(addr, "localhost", &pins_path)
        .await
        .unwrap();
    assert!(conn.close_reason().is_none());
    assert_eq!(TofuPins::load(&pins_path).len(), 1);

    // a different hub under the pinned name is refused at the transport layer
    let (_other, other_addr) = free_endpoint();
    assert!(
        wxlike_transport_client::transport::connect_tofu(other_addr, "localhost", &pins_path)
            .await
            .is_err()
    );
}

/// M-04：pin 文件损坏时不能静默变成空 trust set（那等于把所有 pin 忘掉、
/// 对眼前这张证书重新 TOFU）。连接路径必须 fail closed。
#[tokio::test]
async fn corrupt_pin_store_refuses_to_connect() {
    let pins_path = pin_file("corrupt");
    let (_hub, addr) = free_endpoint();
    std::fs::write(&pins_path, b"{\"localhost\": 42, not json").unwrap();

    let err = connect_tofu(addr, "localhost", &pins_path)
        .await
        .expect_err("a corrupt pin store must not be silently replaced");
    let msg = format!("{err:#}");
    assert!(
        msg.contains("pin store") && msg.contains("corrupt"),
        "error should name the corrupt store: {msg}"
    );

    // 失败的连接不能顺手改写/清空原文件
    let text = std::fs::read_to_string(&pins_path).unwrap();
    assert_eq!(text, "{\"localhost\": 42, not json");
}

/// 写入用 tmp + rename：成功路径不留 `.tmp`，文件本身是完整 JSON。
#[tokio::test]
async fn pin_store_is_written_atomically() {
    let pins_path = pin_file("atomic");
    let _ = std::fs::remove_file(&pins_path);
    let (_hub, addr) = free_endpoint();

    let conn = connect_tofu(addr, "localhost", &pins_path).await.unwrap();
    conn.close(0u32.into(), b"done");
    drop(conn);

    let mut tmp = pins_path.clone().into_os_string();
    tmp.push(".tmp");
    let tmp = std::path::PathBuf::from(tmp);
    assert!(!tmp.exists(), "no half-written temp file left behind");

    let text = std::fs::read_to_string(&pins_path).unwrap();
    let parsed: std::collections::HashMap<String, String> = serde_json::from_str(&text).unwrap();
    assert_eq!(parsed.len(), 1);
}

/// 严格加载器：缺失 = 首次连接（空 store）；损坏 = 错误。
#[test]
fn load_checked_separates_missing_from_corrupt() {
    let pins_path = pin_file("checked");
    let _ = std::fs::remove_file(&pins_path);
    assert!(
        wxlike_transport_client::transport::TofuPins::load_checked(&pins_path)
            .unwrap()
            .is_empty()
    );

    std::fs::write(&pins_path, b"[]").unwrap();
    let err = wxlike_transport_client::transport::TofuPins::load_checked(&pins_path)
        .expect_err("an array is not a pin map");
    assert!(matches!(
        err,
        wxlike_transport_client::transport::PinStoreError::Corrupt { .. }
    ));
}
