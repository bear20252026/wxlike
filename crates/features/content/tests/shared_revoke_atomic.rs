//! #682 PR2.4 B2：Content 与 Favorites 共享命名内存 SQLite URI 时，
//! 「删帖 → 撤对象收藏」必须在**同一事务**内原子完成。
//!
//! 背景：PR2.4 第一轮把 Content/Favorites 拆成各自独立内存连接，server 适配器
//! `FavoritesRevoke` 忽略 content 事务连接、改走 Favorites 独立连接 best-effort，
//! 破坏了 PR2.2 的同事务原子撤权（删帖提交但撤权失败会留下悬空收藏）。
//!
//! 本测试在不重新引入 g05.db 落盘文件的前提下，验证共享内存 URI
//! （`file:<name>?mode=memory&cache=shared`）+ `revoke_object_on_conn` 的事务语义：
//! 1. 多个连接按同一 URI 共享同一份内存库；
//! 2. 撤权在事务内执行后**回滚** → 收藏恢复未撤（失败整体回滚，无悬空撤权）；
//! 3. 撤权在事务内执行后**提交** → 另一连接可见 revoked=1；
//! 4. 撤权严格限定 `kind + source_id`，不误伤其它对象类型。
//!
//! 注：server 挂载层 `FavoritesRevoke` 是把 content 删帖事务连接透传给
//! `revoke_object_on_conn` 的薄适配器（server crate 内 `pub(crate)`），其接线由
//! 静态检查与本 crate 原语测试共同保证；本测试聚焦共享库与事务原子性本身。

use std::sync::Arc;

use wxlike_content::favorites::{revoke_object_on_conn, DenyObject, Favorites, InMemoryMedia};
use wxlike_content::store::open_conn;

/// 生成进程内唯一的命名共享内存 URI（pid + 纳秒 + 单调序号，避免并行测试串库）。
fn unique_uri(tag: &str) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!(
        "file:wxlike_b2_{tag}_{}_{nanos}_{n}?mode=memory&cache=shared",
        std::process::id()
    )
}

/// 直接在共享库播种一条对象收藏（绕过收藏服务的对象权威，聚焦撤权原语）。
fn seed_object_favorite(conn: &rusqlite::Connection, source_id: &str) {
    conn.execute(
        "INSERT INTO favorites \
         (id, user_id, source_kind, kind, source_id, revoked, created_at, updated_at) \
         VALUES (?1, 'u1', 'object', 'moment', ?2, 0, 1700000000000, 1700000000000)",
        rusqlite::params![format!("fav-{source_id}"), source_id],
    )
    .expect("seed object favorite");
}

fn revoked_flag(conn: &rusqlite::Connection, source_id: &str) -> i64 {
    conn.query_row(
        "SELECT revoked FROM favorites \
         WHERE source_kind='object' AND kind='moment' AND source_id=?1",
        rusqlite::params![source_id],
        |r| r.get(0),
    )
    .expect("favorite row exists")
}

/// Favorites 先开（建 favorites 表），Content 侧连接后开（建 content 表），
/// 两者经同一 `cache=shared` URI 看到同一份内存库。
#[test]
fn shared_memory_uri_is_shared_across_connections() {
    let uri = unique_uri("share");
    let _favorites = Favorites::open(
        Some(&uri),
        Arc::new(InMemoryMedia::default()),
        Arc::new(DenyObject),
    )
    .expect("favorites open shared memory uri");
    let content = open_conn(Some(&uri)).expect("content open shared memory uri");
    seed_object_favorite(&content, "m-share");

    // 第三个连接（模拟组合根/另一服务）必须看到同一行 → cache=shared 生效。
    let other = open_conn(Some(&uri)).expect("second content connection");
    assert_eq!(revoked_flag(&other, "m-share"), 0);
}

/// 删帖事务内撤权后若事务回滚（删帖失败/任何错误），收藏必须恢复为未撤状态：
/// 撤权 UPDATE 与删帖在同一事务，不允许独立提交。
#[test]
fn revoke_rolls_back_when_content_transaction_aborts() {
    let uri = unique_uri("rollback");
    let _favorites = Favorites::open(
        Some(&uri),
        Arc::new(InMemoryMedia::default()),
        Arc::new(DenyObject),
    )
    .expect("favorites open");
    let mut content = open_conn(Some(&uri)).expect("content open");
    seed_object_favorite(&content, "m-rb");

    // 模拟 content 删帖事务：同一事务内执行撤权。
    let tx = content.transaction().expect("begin content tx");
    let affected = revoke_object_on_conn(&tx, "moment", "m-rb").expect("revoke on tx");
    assert_eq!(affected, 1, "应命中 1 条未撤对象收藏");

    // 事务内（同一连接）可见已撤。
    let in_tx: i64 = tx
        .query_row(
            "SELECT revoked FROM favorites WHERE source_id='m-rb'",
            rusqlite::params![],
            |r| r.get(0),
        )
        .expect("row visible in tx");
    assert_eq!(in_tx, 1);

    // 删帖失败 → 事务回滚：撤权一并撤销。
    tx.rollback().expect("rollback content tx");

    assert_eq!(
        revoked_flag(&content, "m-rb"),
        0,
        "回滚后收藏必须仍在（revoked=0），不得留下悬空撤权"
    );
}

/// 删帖事务成功提交后，撤权对其它连接可见（同事务原子落库）。
#[test]
fn revoke_commits_atomically_with_content_transaction() {
    let uri = unique_uri("commit");
    let _favorites = Favorites::open(
        Some(&uri),
        Arc::new(InMemoryMedia::default()),
        Arc::new(DenyObject),
    )
    .expect("favorites open");
    let mut content = open_conn(Some(&uri)).expect("content open");
    seed_object_favorite(&content, "m-ok");

    let tx = content.transaction().expect("begin content tx");
    let affected = revoke_object_on_conn(&tx, "moment", "m-ok").expect("revoke on tx");
    assert_eq!(affected, 1);
    tx.commit().expect("commit content tx");

    // 提交后新连接可见 revoked=1。
    let other = open_conn(Some(&uri)).expect("other connection");
    assert_eq!(
        revoked_flag(&other, "m-ok"),
        1,
        "提交后收藏应已撤权（与删帖同事务原子生效）"
    );
}

/// 撤权严格限定 `kind + source_id`：不同对象类型复用同一 source_id 也不得误撤。
#[test]
fn revoke_matches_kind_and_source_id_only() {
    let uri = unique_uri("scope");
    let _favorites = Favorites::open(
        Some(&uri),
        Arc::new(InMemoryMedia::default()),
        Arc::new(DenyObject),
    )
    .expect("favorites open");
    let content = open_conn(Some(&uri)).expect("content open");
    seed_object_favorite(&content, "m1");

    // 错误 kind：0 行命中，收藏保持未撤。
    let affected = revoke_object_on_conn(&content, "article", "m1").expect("revoke wrong kind");
    assert_eq!(affected, 0);
    assert_eq!(revoked_flag(&content, "m1"), 0);

    // 正确 kind：命中并撤权。
    let affected = revoke_object_on_conn(&content, "moment", "m1").expect("revoke correct kind");
    assert_eq!(affected, 1);
    assert_eq!(revoked_flag(&content, "m1"), 1);
}
