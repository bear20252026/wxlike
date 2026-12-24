//! #684 3B-5 身份域原生 async PG 持久化端口（`wxlike_identity::pg_identity`）集成/并发测试。
//!
//! 仅在 `WXLIKE_TEST_PG_URL` 存在时执行（pg-integration job 注入，库已应用
//! G05 兼容表 `devices` / `prekey_bundles` / `captcha` / `recovery_codes`）；
//! 缺失时 early-return，**不使用 `#[ignore]`**。测试函数统一 `postgres_` 前缀，
//! 由 `ci/jobs/build/pg_platform_tests.sh` 的 server 段自动发现。
//!
//! 覆盖目标表的核心链路与竞争点：
//!
//! * devices：注册（首次 `None` / 换绑返回旧 token）、读取、列表、撤销；
//! * prekey_bundles：发布包、身份公钥、整包读取；**并发认领**——两个无状态实例
//!   同时 `claim_pop`，同一把 OTK 不会被发两份，耗尽后 `one_time_key = None`；
//! * captcha：签发、读取、原子消费（重复消费 false）；
//! * recovery_codes：签发、未占用标记、原子占用（重复占用 false）。
//!
//! 数据隔离：唯一 `tag` 前缀的 user_id / id；pg-integration 容器按 job 销毁，
//! 不做 sqlx 直连清理（与 `postgres_history_archive_write_port.rs` 一致）。

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use wxlike_identity::pg_identity::{IdentityStorePort, PgIdentityStore};

fn pg_url() -> Option<String> {
    std::env::var("WXLIKE_TEST_PG_URL")
        .ok()
        .filter(|s| !s.is_empty())
}

fn unique_tag() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("pgidentstore-{}-{nanos}", std::process::id())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_identity_devices_register_list_token_revoke() {
    let Some(url) = pg_url() else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过身份 PG 设备端口测试");
        return;
    };
    let tag = unique_tag();
    let user = format!("{tag}-dev");
    let store = PgIdentityStore::open(&url)
        .await
        .expect("open identity PG store");

    let old = store
        .upsert_device(&user, "android", "push-token-1", 1_700_000_000_000)
        .await
        .expect("first upsert");
    assert!(old.is_none(), "首次注册应返回 None");

    let token = store
        .device_token(&user, "android")
        .await
        .expect("device_token");
    assert_eq!(token.as_deref(), Some("push-token-1"));

    let old2 = store
        .upsert_device(&user, "android", "push-token-2", 1_700_000_000_100)
        .await
        .expect("second upsert");
    assert_eq!(old2.as_deref(), Some("push-token-1"), "换绑应返回旧 token");

    let list = store.list_devices(&user).await.expect("list_devices");
    assert_eq!(list.len(), 1, "每 user+platform 一行");
    assert_eq!(list[0].device_token, "push-token-2");

    let removed = store
        .delete_device(&user, "android")
        .await
        .expect("delete_device");
    assert_eq!(removed, 1, "撤销应命中一行");
    assert!(store
        .device_token(&user, "android")
        .await
        .expect("token after delete")
        .is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_identity_bundle_concurrent_claim_one_otk_once() {
    let Some(url) = pg_url() else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过身份 PG 密钥并发认领测试");
        return;
    };
    let tag = unique_tag();
    let user = format!("{tag}-keys");
    let store_a = Arc::new(PgIdentityStore::open(&url).await.expect("open store A"));
    let store_b = Arc::new(PgIdentityStore::open(&url).await.expect("open store B"));

    let otks = r#"[["otk-1","sig-1"],["otk-2","sig-2"]]"#;
    store_a
        .upsert_bundle(
            &user,
            "identity-pub",
            "identity-signing",
            "bundle-sig",
            otks,
            1_700_000_000_000,
        )
        .await
        .expect("upsert_bundle");

    assert_eq!(
        store_a
            .identity_for(&user)
            .await
            .expect("identity_for")
            .as_deref(),
        Some("identity-pub")
    );
    let row = store_a
        .bundle_row(&user)
        .await
        .expect("bundle_row")
        .expect("bundle present");
    assert_eq!(row.signature, "bundle-sig");

    // 两个无状态实例并发认领：两个 OTK 各被领走一次，不重复、不丢失。
    let a = tokio::spawn({
        let store = store_a.clone();
        let user = user.clone();
        async move { store.claim_pop(&user).await.expect("claim A") }
    });
    let b = tokio::spawn({
        let store = store_b.clone();
        let user = user.clone();
        async move { store.claim_pop(&user).await.expect("claim B") }
    });
    let (claim_a, claim_b) = (a.await.expect("join A"), b.await.expect("join B"));

    let claimed: Vec<(String, String)> = [claim_a.as_ref(), claim_b.as_ref()]
        .into_iter()
        .filter_map(|c| c.and_then(|c| c.one_time_key.clone()))
        .collect();
    assert_eq!(claimed.len(), 2, "两把 OTK 应各被领走一次");
    let mut keys: Vec<&str> = claimed.iter().map(|(k, _)| k.as_str()).collect();
    keys.sort();
    assert_eq!(keys, ["otk-1", "otk-2"], "不应重复领同一把 OTK");

    // 耗尽后再认领：键包仍在，但 one_time_key 为 None。
    let drained = store_a
        .claim_pop(&user)
        .await
        .expect("claim drained")
        .expect("drained bundle still present");
    assert!(drained.one_time_key.is_none(), "OTK 耗尽后认领应返回 None");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_identity_captcha_issue_consume_once() {
    let Some(url) = pg_url() else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过身份 PG 验证码测试");
        return;
    };
    let tag = unique_tag();
    let id = format!("{tag}-captcha");
    let store = PgIdentityStore::open(&url).await.expect("open store");

    store
        .insert_captcha(&id, "answer-hash", 1_700_000_000_000, 1_700_000_300_000)
        .await
        .expect("insert_captcha");
    let row = store
        .captcha_row(&id)
        .await
        .expect("captcha_row")
        .expect("captcha present");
    assert_eq!(row.answer_hash, "answer-hash");
    assert_eq!(row.used, 0);

    assert!(
        store.consume_captcha(&id).await.expect("consume once"),
        "首次消费应成功"
    );
    assert!(
        !store.consume_captcha(&id).await.expect("consume again"),
        "重复消费应返回 false"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_identity_recovery_code_issue_mark_once() {
    let Some(url) = pg_url() else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过身份 PG 恢复码测试");
        return;
    };
    let tag = unique_tag();
    let user = format!("{tag}-recovery");
    let store = PgIdentityStore::open(&url).await.expect("open store");

    store
        .upsert_recovery_code(&user, "code-hash", 1_700_000_000_000)
        .await
        .expect("upsert_recovery_code");

    let used_at = store
        .recovery_used_at(&user)
        .await
        .expect("recovery_used_at")
        .expect("row present");
    assert!(used_at.is_none(), "刚签发应未占用");

    let row = store
        .recovery_row(&user)
        .await
        .expect("recovery_row")
        .expect("recovery present");
    assert_eq!(row.code_hash, "code-hash");

    assert!(
        store
            .mark_recovery_used(&user, 1_700_000_000_500)
            .await
            .expect("mark once"),
        "首次占用应成功"
    );
    assert!(
        !store
            .mark_recovery_used(&user, 1_700_000_000_600)
            .await
            .expect("mark again"),
        "重复占用应返回 false"
    );
    let used_at = store
        .recovery_used_at(&user)
        .await
        .expect("recovery_used_at after")
        .expect("row present");
    assert_eq!(used_at, Some(1_700_000_000_500));
}
