//! #684 Stage 3B-3f：discovery 临时态 Redis 后端真实取证（`redis` feature）。
//!
//! 仅在 server 启用 `redis` feature 时编译（`#![cfg(feature = "redis")]`）。有
//! `WXLIKE_TEST_REDIS_URL` 就连真实 Redis 跑，没设置就开头 return 跳过（**不使用
//! `#[ignore]`**）；测试函数统一 `redis_` 前缀。
//!
//! 覆盖（需求 1/3）：
//! 1. presence 写入/读取/列举/删除 + 滑动窗口限流（第 max+1 次 RateLimited）；
//! 2. 摇一摇 ticket/proposal 增删查、按用户找活跃 ticket、冷却读写；
//! 3. location_share 活跃会话与成员位置写入/列举/删除；
//! 4. 扫码 nonce 一次性：首次 consume 成功、重放失败、过期/空 nonce 拒绝。
//!
//! 键统一 `disc:` 前缀；测试用唯一 suffix 隔离，清理走各 store 的 remove 方法，
//! 冷却键靠短 TTL 自然淘汰。

#![cfg(feature = "redis")]

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU64, Ordering};

use wxlike_discovery::backends::{
    RedisLocationShareStore, RedisNonceStore, RedisPresenceStore, RedisShakeStore,
};
use wxlike_discovery::crypto::NonceStore;
use wxlike_discovery::geo::{Cell, PresenceStore, PresenceView, Visibility};
use wxlike_discovery::location_share::{
    Coord, CoordSystem, LocationShareStore, PositionRecord, SessionRecord, SharePrecision,
    ShareState,
};
use wxlike_discovery::matching::{ShakeProposalRecord, ShakeStore, ShakeTicketRecord};
use wxlike_discovery::DiscoveryError;

static SEQ: AtomicU64 = AtomicU64::new(0);

fn unique_suffix() -> u64 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos() as u64;
    nanos.wrapping_add(SEQ.fetch_add(1, Ordering::Relaxed))
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_millis() as i64
}

fn redis_url() -> Option<String> {
    std::env::var("WXLIKE_TEST_REDIS_URL")
        .ok()
        .filter(|s| !s.is_empty())
}

fn presence_view(now: i64) -> PresenceView {
    PresenceView {
        cell: Cell::quantize(39.9, 116.4).expect("cell"),
        visibility: Visibility::Everyone,
        expires_at_ms: now + 60_000,
        updated_at_ms: now,
    }
}

// 1) presence CRUD + 滑动窗口限流。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn redis_discovery_presence_crud_and_rate_limit() {
    let Some(url) = redis_url() else {
        eprintln!("skip: WXLIKE_TEST_REDIS_URL not set (env-gated Redis integration test)");
        return;
    };
    let store = RedisPresenceStore::open(&url)
        .await
        .expect("open RedisPresenceStore");
    let suffix = unique_suffix();
    let user = format!("rdisc_p_{suffix}");
    let now = now_ms();

    store
        .put(&user, presence_view(now), 60_000)
        .await
        .expect("put presence");
    let got = store
        .get(&user)
        .await
        .expect("get presence")
        .expect("presence row");
    assert_eq!(got.expires_at_ms, now + 60_000);
    let active = store.list_active(now).await.expect("list active");
    assert!(active.iter().any(|(u, _)| u == &user));

    // 窗口内 max=2：前两次放行，第三次限流。
    store
        .check_rate(&user, now, 60_000, 2)
        .await
        .expect("rate hit 1");
    store
        .check_rate(&user, now, 60_000, 2)
        .await
        .expect("rate hit 2");
    let err = store
        .check_rate(&user, now, 60_000, 2)
        .await
        .expect_err("rate hit 3");
    assert_eq!(err, DiscoveryError::RateLimited);

    store.remove(&user).await.expect("remove presence");
    assert!(store.get(&user).await.expect("get after remove").is_none());
}

// 2) 摇一摇 ticket/proposal/冷却。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn redis_discovery_shake_ticket_proposal_and_cooldown() {
    let Some(url) = redis_url() else {
        eprintln!("skip: WXLIKE_TEST_REDIS_URL not set (env-gated Redis integration test)");
        return;
    };
    let store = RedisShakeStore::open(&url)
        .await
        .expect("open RedisShakeStore");
    let suffix = unique_suffix();
    let user = format!("rdisc_s_{suffix}");
    let ticket_id = format!("t-{suffix}");
    let proposal_id = format!("p-{suffix}");
    let now = now_ms();

    let ticket = ShakeTicketRecord {
        user_id: user.clone(),
        expires_at_ms: now + 60_000,
        proposal_id: None,
    };
    store
        .ticket_put(&ticket_id, ticket, 60_000)
        .await
        .expect("ticket put");
    let got = store
        .ticket_get(&ticket_id)
        .await
        .expect("ticket get")
        .expect("ticket row");
    assert_eq!(got.user_id, user);
    let active = store
        .ticket_find_active_by_user(&user, now)
        .await
        .expect("find active ticket")
        .expect("active ticket");
    assert_eq!(active.user_id, user);

    store
        .ticket_remove(&ticket_id)
        .await
        .expect("ticket remove");
    assert!(store
        .ticket_get(&ticket_id)
        .await
        .expect("ticket after remove")
        .is_none());

    let proposal = ShakeProposalRecord {
        ticket_id: ticket_id.clone(),
        host: user.clone(),
        guest: format!("rdisc_g_{suffix}"),
        host_confirmed: false,
        guest_confirmed: false,
        expires_at_ms: now + 60_000,
    };
    store
        .proposal_put(&proposal_id, proposal, 60_000)
        .await
        .expect("proposal put");
    let p = store
        .proposal_get(&proposal_id)
        .await
        .expect("proposal get")
        .expect("proposal row");
    assert_eq!(p.ticket_id, ticket_id);
    store
        .proposal_remove(&proposal_id)
        .await
        .expect("proposal remove");
    assert!(store
        .proposal_get(&proposal_id)
        .await
        .expect("proposal after remove")
        .is_none());

    store
        .cooldown_set(std::slice::from_ref(&user), now + 60_000, 60_000)
        .await
        .expect("cooldown set");
    let until = store
        .cooldown_get(&user)
        .await
        .expect("cooldown get")
        .expect("cooldown");
    assert_eq!(until, now + 60_000);
}

// 3) location_share 会话与成员位置。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn redis_discovery_location_share_session_and_positions() {
    let Some(url) = redis_url() else {
        eprintln!("skip: WXLIKE_TEST_REDIS_URL not set (env-gated Redis integration test)");
        return;
    };
    let store = RedisLocationShareStore::open(&url)
        .await
        .expect("open RedisLocationShareStore");
    let suffix = unique_suffix();
    let host = format!("rdisc_lh_{suffix}");
    let guest = format!("rdisc_lg_{suffix}");
    let session_id = format!("s-{suffix}");
    let now = now_ms();

    let session = SessionRecord {
        conversation_id: format!("conv-{suffix}"),
        host: host.clone(),
        members: BTreeSet::from([host.clone(), guest.clone()]),
        joined: BTreeSet::from([host.clone()]),
        expires_at_ms: now + 60_000,
        interval_ms: 5_000,
        precision: SharePrecision::Exact,
        background_limited: false,
        state: ShareState::Active,
        seq: 0,
    };
    store
        .session_put(&session_id, session, 60_000)
        .await
        .expect("session put");
    let got = store
        .session_get(&session_id)
        .await
        .expect("session get")
        .expect("session row");
    assert_eq!(got.host, host);
    let active = store
        .session_find_active_by_host(&host, now)
        .await
        .expect("find active session")
        .expect("active session");
    assert_eq!(active.host, host);

    let position = PositionRecord {
        coord: Coord::new(39.9, 116.4, CoordSystem::Gcj02).expect("coord"),
        accuracy_m: 8.0,
        seq: 1,
        updated_at_ms: now,
    };
    store
        .position_put(&session_id, &host, position, 60_000)
        .await
        .expect("position put");
    let pos = store
        .position_get(&session_id, &host)
        .await
        .expect("position get")
        .expect("position row");
    assert_eq!(pos.seq, 1);
    let positions = store
        .positions_list(&session_id)
        .await
        .expect("positions list");
    assert_eq!(positions.len(), 1);
    store
        .position_remove(&session_id, &host)
        .await
        .expect("position remove");
    assert!(store
        .position_get(&session_id, &host)
        .await
        .expect("position after remove")
        .is_none());

    store
        .session_remove(&session_id)
        .await
        .expect("session remove");
    assert!(store
        .session_get(&session_id)
        .await
        .expect("session after remove")
        .is_none());
}

// 4) 扫码 nonce 一次性（同步客户端，SET NX EX）。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn redis_discovery_nonce_is_single_use() {
    let Some(url) = redis_url() else {
        eprintln!("skip: WXLIKE_TEST_REDIS_URL not set (env-gated Redis integration test)");
        return;
    };
    let nonces = RedisNonceStore::open(&url).expect("open RedisNonceStore");
    let suffix = unique_suffix();
    let nonce = format!("rdisc_n_{suffix}");
    let now = now_ms();
    let expires = now + 60_000;

    assert!(
        nonces.consume(&nonce, expires, now),
        "first consume must win"
    );
    assert!(
        !nonces.consume(&nonce, expires, now),
        "replay must be rejected"
    );
    assert!(
        !nonces.consume(&format!("{nonce}_expired"), now - 1, now),
        "expired nonce must be rejected"
    );
    assert!(
        !nonces.consume("", expires, now),
        "empty nonce must be rejected"
    );
}
