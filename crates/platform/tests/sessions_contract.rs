//! `SessionsRepo` 实现方的行为契约测试（SQLite 内存库，跨平台无外部依赖）。
//!
//! 背景：`SqliteSessionsRepo` / `BackendSessionsRepo` 与 `device_id_by_token`
//! 自由函数在 `crates/platform/src/domain/repo/sessions.rs` 里是
//! `pub(in crate::domain)`，集成测试 crate（`tests/`）无法直接命名这些类型；
//! 同时 `delete_expired_batch` 在生产代码里没有任何调用方。因此本文件走**公开
//! 门面 / HTTP 面驱动真实实现**（`AccountSessions` → `Platform` →
//! `BackendSessionsRepo` → `SqliteSessionsRepo`），再用 `Platform::db()` 拿到
//! 同一条内存 SQLite 连接做落库断言，不另造 harness、不复制实现 SQL。
//!
//! 已钉住的契约：
//! 1. 空 `device_name` 经 `insert` 原样落为空串（不拒绝、不写成 NULL）；
//! 2. 空 `device_id` 同样原样落 `''`（`NOT NULL DEFAULT ''`）；
//! 3. token 行不存在（外层 `None`）在认证边界表现为 401，不会被当成空设备放行；
//! 4. 行存在但 `device_id` 为空（两层 `Option` 的“内层空”）时，
//!    `patch_device` 经真实 `device_id_by_token` 放行并把空值记入偏好行；
//! 5. `list_for_user` 的过期清理在 `expires_at <= now` 闭区间生效（过期行真删）。
//!
//! 未能在 `tests/` 下直接覆盖的 repo 级契约（可见性/调用方限制，详见 PR 说明）：
//! - `delete_expired_batch` 的 `limit=0/1/超量/分页不丢行`：类型私有且零调用方；
//! - 失败回滚“不留半行”：SQLite repo 方法多为单语句，且无公开失败注入路径；
//! - `device_id_by_token` 精确的 `Option<Option<String>>` 外层 `None` 返回值：
//!   该方法私有，唯一生产调用方 `patch_device` 又在 `Authed` 之后，外层缺失先被 401。

mod common;

use axum::http::StatusCode;
use serde_json::json;
use wxlike_platform::{AccountSessions, Platform};

/// 契约 1：空 `device_name` 是 repo `insert` 的既定语义——原样绑定为空串。
///
/// `SqliteSessionsRepo::insert` 对 `device_name` 不做校验/归一化，列定义为
/// `TEXT NOT NULL DEFAULT ''`。这里经公开门面 `create_session_for_device`
/// 走完整真实写入链，再用同库连接断言落库值与门面读面。
#[tokio::test]
async fn empty_device_name_is_persisted_verbatim_as_empty_text() {
    let p = Platform::in_memory().expect("in-memory platform");
    let uid = p.register("alice", "pw123456").await.expect("register");

    let token = p
        .create_session_for_device(&uid, 60_000, "dev-1", "", "127.0.0.1")
        .await
        .expect("create session with empty device_name");

    // 先释放 `db()` 守卫，再走门面（同一 std Mutex 不可重入）。
    let (device_name, name_is_null, device_id) = {
        let conn = p.db().lock().expect("db lock");
        conn.query_row(
            "SELECT device_name, device_name IS NULL, device_id \
             FROM sessions WHERE user_id = ?1 ORDER BY rowid DESC LIMIT 1",
            rusqlite::params![uid],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                ))
            },
        )
        .expect("latest session row")
    };
    assert_eq!(
        device_name, "",
        "空 device_name 必须原样存为空串：实现既不拒绝也不写成 NULL"
    );
    assert_eq!(name_is_null, 0, "NOT NULL 列的空值落 '' 而非 SQL NULL");
    assert_eq!(device_id, "dev-1");

    let rows = p.sessions_of(&uid, &token).await.expect("sessions_of");
    let current = rows.iter().find(|r| r.current).expect("current session");
    assert_eq!(
        current.device_name, "",
        "门面读面必须透出空串而非默认设备名"
    );
}

/// 契约 2：空 `device_id` 同样原样落 `''`（为两层 Option 的“内层空”打底）。
#[tokio::test]
async fn empty_device_id_is_persisted_verbatim_and_not_null() {
    let p = Platform::in_memory().expect("in-memory platform");
    let uid = p.register("bob", "pw123456").await.expect("register");

    p.create_session_for_device(&uid, 60_000, "", "phone", "127.0.0.1")
        .await
        .expect("create session with empty device_id");

    let (device_id, is_null) = {
        let conn = p.db().lock().expect("db lock");
        conn.query_row(
            "SELECT device_id, device_id IS NULL FROM sessions \
             WHERE user_id = ?1 ORDER BY rowid DESC LIMIT 1",
            rusqlite::params![uid],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
        )
        .expect("latest session row")
    };
    assert_eq!(device_id, "");
    assert_eq!(
        is_null, 0,
        "device_id 列为 NOT NULL DEFAULT ''，空串不是 NULL"
    );
}

/// 契约 3（外层 None 的可观测语义）：token 行被删除后，偏好补丁必须 401，
/// 不能把“记录不存在”当成“空设备”放行。
///
/// 精确的 repo 返回值 `Option<Option<String>>::None`（外层 None = 无此行）
/// 因 `pub(in crate::domain)` 无法在集成测试直接调用；这里经真实 HTTP 鉴权链
/// （`Authed` → `lookup_token` → `lookup_live`）钉住同一语义的外部表现。
#[tokio::test]
async fn revoked_session_token_is_rejected_when_patching_preferences() {
    let state = common::platform();
    let app = common::app(state.clone());
    let (_uid, token) = common::signup(&app, "carol").await;

    // 撤销走 `delete_by_token` 真实路径，sessions 行消失（外层 None 的数据前提）。
    state.revoke_session(&token).await.expect("revoke session");
    assert_eq!(
        state.lookup_token(&token).await.expect("lookup"),
        None,
        "撤销后 token 必须解析为空"
    );

    let (status, body) = common::call(
        &app,
        common::req(
            "PUT",
            "/api/preferences",
            Some(json!({ "patch": { "notify.dm": "on" }, "device_id": "" })),
            Some(&token),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "会话行不存在（外层 None）时必须 401，不能按空设备放行: {body}"
    );
}

/// 契约 4（内层空的可观测语义）：会话行存在但 `device_id` 为空串时，
/// `patch_device` 经生产路径 `device_id_by_token` 读到“行在、字段空”，
/// 必须放行偏好补丁并把空 `device_id` 原样写入 `identity_pref`。
///
/// SQLite 的 `sessions.device_id` 是 `NOT NULL DEFAULT ''`，因此内层空在
/// SQLite 下的可达形态是 `Some(Some(""))`（空串）；PG 历史数据可能是 SQL NULL
/// （`Some(None)`），两者在 `patch_device` 都归约为 `unwrap_or_default()` 的空串。
#[tokio::test]
async fn existing_session_with_empty_device_id_is_accepted_as_empty_device() {
    let state = common::platform();
    let app = common::app(state.clone());
    let uid = state.register("dave", "pw123456").await.expect("register");

    // 门面签发一条 device_id 为空串的会话（repo insert 原样落 ''）。
    let token = state
        .create_session_for_device(&uid, 60_000, "", "phone", "127.0.0.1")
        .await
        .expect("session with empty device_id");

    let (status, body) = common::call(
        &app,
        common::req(
            "PUT",
            "/api/preferences",
            Some(json!({ "patch": { "notify.dm": "on" }, "device_id": "" })),
            Some(&token),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "行存在但 device_id 为空（内层空）时应按空设备处理，而不是 401: {body}"
    );

    let device_id = {
        let conn = state.db().lock().expect("db lock");
        conn.query_row(
            "SELECT device_id FROM identity_pref WHERE user_id = ?1 \
             ORDER BY seq DESC LIMIT 1",
            rusqlite::params![uid],
            |r| r.get::<_, String>(0),
        )
        .expect("preference row written")
    };
    assert_eq!(device_id, "", "空 device_id 必须原样写入偏好行");
}

/// 契约 5：`list_for_user` 的过期清理在 `expires_at <= now` 闭区间生效——
/// `ttl_ms = 0` 签发的会话 `expires_at == created_at`，列表读取时必须被真删，
/// 而不是仅从返回列表里过滤掉。
#[tokio::test]
async fn list_for_user_purges_expired_sessions_at_inclusive_boundary() {
    let p = Platform::in_memory().expect("in-memory platform");
    let uid = p.register("erin", "pw123456").await.expect("register");

    let token = p
        .create_session_for_device(&uid, 0, "dev-1", "phone", "127.0.0.1")
        .await
        .expect("create already-expired session");

    let rows = p.sessions_of(&uid, &token).await.expect("sessions_of");
    assert!(
        rows.is_empty(),
        "过期会话应被 list_for_user 顺手删除（expires_at <= now），实际返回 {rows:?}"
    );

    let count: i64 = {
        let conn = p.db().lock().expect("db lock");
        conn.query_row(
            "SELECT COUNT(*) FROM sessions WHERE user_id = ?1",
            rusqlite::params![uid],
            |r| r.get(0),
        )
        .expect("count sessions")
    };
    assert_eq!(count, 0, "过期行必须从表里删除，不能只在内存列表中过滤");
}
