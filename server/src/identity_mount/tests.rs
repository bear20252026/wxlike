//! `identity_mount` 路由响应组装的单元测试（从原 `mod.rs` 内联 `#[cfg(test)]` 迁出）。

use wxlike_identity::qr_login;

use super::qr::{qr_create_response, qr_refresh_response};

fn ticket() -> qr_login::Ticket {
    qr_login::Ticket {
        id: "qid123".to_string(),
        secret: "sec456".to_string(),
        expires_at: 1_700_000_000_000,
        poll_interval_ms: 2_000,
    }
}

#[tokio::test]
async fn create_response_carries_unified_qr_content_and_legacy_aliases() {
    let v = qr_create_response(&ticket());
    assert_eq!(
        v["qr_content"].as_str(),
        Some("wxlike://login?qr_id=qid123&secret=sec456")
    );
    assert_eq!(v["qr_id"].as_str(), Some("qid123"));
    // 旧桥按 ticket 取 id：与 qr_id 同值别名，不破坏旧客户端。
    assert_eq!(v["ticket"].as_str(), Some("qid123"));
    assert_eq!(v["secret"].as_str(), Some("sec456"));
    assert_eq!(v["expires_at"].as_i64(), Some(1_700_000_000_000));
    assert_eq!(v["poll_interval_ms"].as_i64(), Some(2_000));
    assert_eq!(v["verifier_required"].as_bool(), Some(true));
    assert_eq!(
        v["bind_endpoint"].as_str(),
        Some("/api/qr/login/qid123/bind")
    );
}

#[tokio::test]
async fn refresh_response_carries_qr_content_and_aliases() {
    let v = qr_refresh_response(&ticket());
    assert_eq!(
        v["qr_content"].as_str(),
        Some("wxlike://login?qr_id=qid123&secret=sec456")
    );
    assert_eq!(v["challenge_id"].as_str(), Some("qid123"));
    assert_eq!(v["qr_id"].as_str(), Some("qid123"));
    assert_eq!(v["ticket"].as_str(), Some("qid123"));
    assert_eq!(v["secret"].as_str(), Some("sec456"));
}
