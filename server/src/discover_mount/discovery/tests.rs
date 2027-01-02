//! 发现域挂载离线测试（从 discovery_mount.rs 目录化拆分迁移，行为不变）。

use std::sync::Arc;

use serde_json::json;
use wxlike_discovery::crypto::MemoryNonceStore;
use wxlike_discovery::qr::{DeeplinkPolicy, QrCodec, QrScanner, QrTarget, ScanAction};

use super::qr::{encode_qr, group_qr_authorize, parse_qr_target, GroupQrDeny, QrTargetParse};

#[tokio::test]
async fn parse_qr_target_distinguishes_unknown_and_invalid() {
    assert_eq!(parse_qr_target(None), Err(QrTargetParse::Unknown));
    assert_eq!(
        parse_qr_target(Some(&json!({}))),
        Err(QrTargetParse::Unknown)
    );
    assert_eq!(
        parse_qr_target(Some(&json!({"kind": "bogus"}))),
        Err(QrTargetParse::Unknown)
    );
    // 已知 kind 但缺必填字段 → Invalid（不是 Unknown）。
    assert_eq!(
        parse_qr_target(Some(&json!({"kind": "friend"}))),
        Err(QrTargetParse::Invalid)
    );
    let group = parse_qr_target(Some(&json!({"kind": "group", "group_id": "g1"}))).unwrap();
    assert!(matches!(group, QrTarget::Group { group_id } if group_id == "g1"));
    let payment = parse_qr_target(Some(&json!({
        "kind": "payment", "intent_id": "i1", "amount_minor": 100,
        "currency": "CNY", "payee_id": "p1"
    })))
    .unwrap();
    assert!(matches!(payment, QrTarget::Payment { .. }));
    let miniapp = parse_qr_target(Some(&json!({
        "kind": "miniapp", "app_id": "wx1", "path": "pages/index"
    })))
    .unwrap();
    assert!(matches!(miniapp, QrTarget::MiniApp { .. }));
    // 域内 serde canonical tag `mini_app` 同样可解析。
    let mini_app_canonical = parse_qr_target(Some(&json!({
        "kind": "mini_app", "app_id": "wx1", "path": "pages/index"
    })))
    .unwrap();
    assert!(matches!(mini_app_canonical, QrTarget::MiniApp { .. }));
}

#[tokio::test]
async fn group_qr_authorize_enforces_existence_membership_and_private_manager() {
    assert_eq!(
        group_qr_authorize(false, false, None, None, None),
        Err(GroupQrDeny::NotFound)
    );
    assert_eq!(
        group_qr_authorize(true, false, None, None, None),
        Err(GroupQrDeny::Forbidden)
    );
    // 公开群：成员即可分享。
    assert_eq!(
        group_qr_authorize(true, true, Some("member"), None, None),
        Ok(())
    );
    // private 群：owner/admin 可分享，普通成员拒绝。
    assert_eq!(
        group_qr_authorize(true, true, Some("owner"), Some("private"), None),
        Ok(())
    );
    assert_eq!(
        group_qr_authorize(true, true, Some("admin"), Some("private"), None),
        Ok(())
    );
    assert_eq!(
        group_qr_authorize(true, true, Some("member"), Some("private"), None),
        Err(GroupQrDeny::PrivateManagerOnly)
    );
    // 解散群一律拒绝。
    assert_eq!(
        group_qr_authorize(true, true, Some("owner"), None, Some(true)),
        Err(GroupQrDeny::Dissolved)
    );
}

#[tokio::test]
async fn scan_returns_pending_external_and_confirm_enforces_whitelist() {
    let scanner = QrScanner::new(
        QrCodec::new(vec![1u8; 32]),
        vec![2u8; 32],
        DeeplinkPolicy::strict(),
        Arc::new(MemoryNonceStore::default()),
    );
    // scan 只产出 pending action，绝不自动执行/跳转。
    let result = scanner
        .scan_text("u1", "https://example.com/x", 1_000)
        .unwrap();
    assert!(matches!(result.action, ScanAction::External { .. }));
    assert!(result.requires_confirmation);
    // 严格策略（未配白名单）：confirm 也不放行。
    assert!(scanner.execute_external("https://example.com/x").is_err());
    // 非 https 与歧义 authority 拒绝。
    assert!(scanner.execute_external("http://example.com/x").is_err());
    assert!(scanner
        .execute_external("https://example.com.evil.com/x")
        .is_err());
}

#[tokio::test]
async fn encode_qr_emits_wire_and_optional_png() {
    let codec = QrCodec::new(vec![9u8; 32]);
    let target = QrTarget::Friend {
        user_id: "u1".to_string(),
    };
    let with_png = encode_qr(&codec, &target, "n1", Some(2_000), true).unwrap();
    assert!(with_png["wire"]
        .as_str()
        .unwrap()
        .starts_with("wxlike://v1/friend"));
    assert!(with_png["png_base64"].as_str().is_some());
    let no_png = encode_qr(&codec, &target, "n2", None, false).unwrap();
    assert!(no_png["png_base64"].is_null());
}
