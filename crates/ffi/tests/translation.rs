//! FFI 翻译薄封装的离线集成测试。
//!
//! 不访问外网：只验证 FFI 对象构造、模式开关、consent 闸门、入参校验与
//! `off` / `server_proxy 未配置` 等**不发请求**的诚实错误码。真实联网路径由
//! `crates/translation` 的 `examples/direct_translate.rs` 与 `#[ignore]` 冒烟覆盖。

use wxlike_ffi::{translation_default_mode, FfiTranslationClient, FfiTranslationError};

fn code(err: FfiTranslationError) -> String {
    err.code()
}

#[test]
fn default_mode_is_local_direct() {
    assert_eq!(translation_default_mode(), "local_direct");
}

#[test]
fn off_mode_returns_disabled_without_network() {
    let client = FfiTranslationClient::new("off".to_string(), None).expect("construct off client");
    assert_eq!(client.mode(), "off");
    let err = client
        .translate("hello".to_string(), None, "zh".to_string())
        .expect_err("off 模式必须报错，不得假成功");
    assert_eq!(code(err), "TRANSLATION_DISABLED");
}

#[test]
fn unknown_mode_rejected_on_set() {
    let client = FfiTranslationClient::new("local_direct".to_string(), None).unwrap();
    let err = client.set_mode("bogus".to_string()).unwrap_err();
    assert_eq!(code(err), "TRANSLATION_INVALID_ARGUMENT");
    // 切换失败后模式保持不变。
    assert_eq!(client.mode(), "local_direct");
}

#[test]
fn consent_gate_and_status() {
    let client = FfiTranslationClient::new("local_direct".to_string(), None).unwrap();
    let before = client.consent_status();
    assert!(!before.granted);

    let expires = client.grant_consent(Some(600_000)).expect("grant consent");
    assert!(expires > 0);
    let after = client.consent_status();
    assert!(after.granted);
    assert_eq!(after.expires_at_ms, expires);

    client.revoke_consent().expect("revoke consent");
    assert!(!client.consent_status().granted);
}

#[test]
fn empty_text_rejected_before_network() {
    let client = FfiTranslationClient::new("local_direct".to_string(), None).unwrap();
    let err = client
        .translate("   ".to_string(), None, "zh".to_string())
        .unwrap_err();
    assert_eq!(code(err), "TRANSLATION_INVALID_ARGUMENT");
}

#[test]
fn server_proxy_without_url_is_honest_config_error() {
    let client = FfiTranslationClient::new("server_proxy".to_string(), None).unwrap();
    client.grant_consent(Some(600_000)).unwrap();
    let err = client
        .translate(
            "hello".to_string(),
            Some("en".to_string()),
            "zh".to_string(),
        )
        .unwrap_err();
    assert_eq!(code(err), "TRANSLATION_SERVER_PROXY_UNCONFIGURED");
}

#[test]
fn set_server_url_accepts_https() {
    let client = FfiTranslationClient::new("server_proxy".to_string(), None).unwrap();
    client
        .set_server_url("https://api.example.com".to_string())
        .expect("https url accepted");
    let err = client.set_server_url("ftp://bad".to_string()).unwrap_err();
    assert_eq!(code(err), "TRANSLATION_INVALID_ARGUMENT");
}
