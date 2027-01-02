//! 原生 PostgreSQL 收藏仓储 + 根迁移轨道真实集成测试（issue #682 PR 2.1）。
//!
//! 仅在 `WXLIKE_TEST_PG_URL` 存在时执行（pg-integration job 注入并已由
//! scripts/pg_apply_root_migrations.sh 应用 migrations/0001）；缺失时开头 return 跳过，
//! 不计 ignored、不报错。所有测试函数统一 `postgres_` 前缀，由
//! ci/jobs/build/pg_platform_tests.sh 的 PG-FAVORITES-TESTS 段自动发现。
//!
//! 覆盖验收点：
//! * 根迁移重放幂等（sqlx::raw_sql 连跑两次不炸、对象存在）；
//! * public.schema_migrations 版本防重（同 version 重复插入只留一行）；
//! * pg_advisory_xact_lock 并发串行化（持锁期间 try 锁失败，提交后可获取）；
//! * 对象收藏部分唯一索引 (user, source_kind, kind, source_id) WHERE source_id<>''；
//! * 消息收藏幂等唯一索引；notes.client_id 幂等 + 乐观锁冲突；
//! * 多用户隔离；表情包安装幂等。

use std::hash::{Hash, Hasher};
use std::time::{SystemTime, UNIX_EPOCH};

use sqlx::Acquire;
use wxlike_content::favorites::{
    AuthoritativeMessage, MessageFavoriteInput, PgFavoritesStore, StickerPackInput,
};

/// 根迁移 SQL（与 scripts/pg_apply_root_migrations.sh 应用的是同一份文件）。
const MIGRATION_SQL: &str =
    include_str!("../../../../migrations/0001_content_favorites_native.sql");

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
    format!("pgfav-{}-{nanos}", std::process::id())
}

async fn connect() -> Option<(PgFavoritesStore, String)> {
    let url = pg_url()?;
    let tag = unique_tag();
    let store = PgFavoritesStore::open(&url)
        .await
        .expect("connect to real PostgreSQL");
    Some((store, tag))
}

/// 只清理本测试 tag 前缀写入的行；清理失败显式打印（不静默吞错）。
async fn cleanup(store: &PgFavoritesStore, tag: &str) {
    let pool = store.pool();
    let like = format!("{tag}-%");
    let statements = [
        "DELETE FROM favorites.user_stickers WHERE user_id LIKE $1",
        "DELETE FROM favorites.favorites WHERE user_id LIKE $1",
        "DELETE FROM favorites.note_versions WHERE user_id LIKE $1",
        "DELETE FROM favorites.notes WHERE user_id LIKE $1",
        "DELETE FROM favorites.stickers WHERE pack_id IN (SELECT id FROM favorites.sticker_packs WHERE creator_id LIKE $1)",
        "DELETE FROM favorites.sticker_packs WHERE creator_id LIKE $1",
    ];
    for sql in statements {
        if let Err(e) = sqlx::query(sql).bind(&like).execute(pool).await {
            eprintln!("cleanup [{tag}] failed for `{sql}`: {e}");
        }
    }
}

fn is_unique_violation(e: &sqlx::Error) -> bool {
    matches!(e, sqlx::Error::Database(db) if db.code().as_deref() == Some("23505"))
}

// --------------------------------------------------------------------------- migrations

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_root_migration_replay_is_idempotent() {
    let Some((store, _tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG 迁移重放测试");
        return;
    };
    let pool = store.pool();

    // 连跑两次：全部 IF NOT EXISTS / CREATE OR REPLACE，不得报错。
    sqlx::raw_sql(MIGRATION_SQL)
        .execute(pool)
        .await
        .expect("first migration apply");
    sqlx::raw_sql(MIGRATION_SQL)
        .execute(pool)
        .await
        .expect("second migration replay must be idempotent");

    // 原生表与版本账本都在。
    for table in [
        "favorites.favorites",
        "favorites.notes",
        "favorites.sticker_packs",
        "content.moments",
        "content.notifications",
        "content.content_index",
        "public.schema_migrations",
    ] {
        let exists: Option<String> = sqlx::query_scalar("SELECT to_regclass($1)::text")
            .bind(table)
            .fetch_one(pool)
            .await
            .expect("to_regclass");
        assert!(exists.is_some(), "迁移后应存在表 {table}");
    }

    // 撤权函数可调用（返回 BIGINT）。
    let n: i64 = sqlx::query_scalar(
        "SELECT favorites.revoke_object_favorites('', 'object', 'moment', 'no-such-id')",
    )
    .fetch_one(pool)
    .await
    .expect("revoke function callable");
    assert_eq!(n, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_schema_migrations_version_dedupes() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 schema_migrations 防重测试");
        return;
    };
    let pool = store.pool();
    let version = format!("test-{tag}");

    sqlx::query(
        "INSERT INTO public.schema_migrations (version, name, applied_at) VALUES ($1,$2,0) \
         ON CONFLICT (version) DO NOTHING",
    )
    .bind(&version)
    .bind("dedup-test")
    .execute(pool)
    .await
    .expect("first insert");
    // 重复插入（模拟并发执行器/重放）不得产生第二行。
    sqlx::query(
        "INSERT INTO public.schema_migrations (version, name, applied_at) VALUES ($1,$2,0) \
         ON CONFLICT (version) DO NOTHING",
    )
    .bind(&version)
    .bind("dedup-test")
    .execute(pool)
    .await
    .expect("second insert");

    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM public.schema_migrations WHERE version=$1")
            .bind(&version)
            .fetch_one(pool)
            .await
            .expect("count");
    assert_eq!(count, 1, "schema_migrations 同版本必须防重");

    sqlx::query("DELETE FROM public.schema_migrations WHERE version=$1")
        .bind(&version)
        .execute(pool)
        .await
        .expect("cleanup version row");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_advisory_lock_serializes_concurrent_runners() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 advisory lock 测试");
        return;
    };
    let pool = store.pool();
    // 每个测试用独立 bigint 键，避免与其他测试/CI 并发互相干扰。
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    format!("wxlike-root-{tag}").hash(&mut hasher);
    let key: i64 = hasher.finish() as i64;

    let mut conn1 = pool.acquire().await.expect("acquire conn1");
    let mut tx1 = conn1.begin().await.expect("begin tx1");
    sqlx::query("SELECT pg_advisory_xact_lock($1)")
        .bind(key)
        .execute(&mut *tx1)
        .await
        .expect("tx1 acquires lock");

    let mut conn2 = pool.acquire().await.expect("acquire conn2");
    let mut tx2 = conn2.begin().await.expect("begin tx2");
    let held: bool = sqlx::query_scalar("SELECT pg_try_advisory_xact_lock($1)")
        .bind(key)
        .fetch_one(&mut *tx2)
        .await
        .expect("try lock while held");
    assert!(!held, "tx1 持锁期间 tx2 的 try 锁必须失败（串行化）");

    tx1.commit().await.expect("commit tx1 releases lock");

    let acquired: bool = sqlx::query_scalar("SELECT pg_try_advisory_xact_lock($1)")
        .bind(key)
        .fetch_one(&mut *tx2)
        .await
        .expect("try lock after release");
    assert!(acquired, "tx1 提交后 tx2 应能获取锁");
    tx2.rollback().await.expect("rollback tx2");
}

// ----------------------------------------------------------------- favorites

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_object_favorite_partial_unique_index() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过对象收藏唯一索引测试");
        return;
    };
    let user = format!("{tag}-u");
    let pool = store.pool();

    let first = store
        .add_object_favorite(&user, "moment", "src-1", "摘要一")
        .await
        .expect("first object favorite");
    let second = store
        .add_object_favorite(&user, "moment", "src-1", "摘要一-重复")
        .await
        .expect("duplicate object favorite idempotent");
    assert_eq!(
        first.id, second.id,
        "同 (user,kind,source_id) 重复收藏返回同一行"
    );

    // 绕过仓储直接 INSERT，证明数据库层部分唯一索引真实存在（23505）。
    let raw_err = sqlx::query(
        "INSERT INTO favorites.favorites \
         (id,user_id,source_kind,source_conv,source_msg_id,source_id,kind,text,media_id,sender,\
          sent_at_ms,snapshot_label,sort_order,revoked,created_at,updated_at) \
         VALUES ($1,$2,'object','','','src-1','moment','','','',0,'',0,FALSE,0,0)",
    )
    .bind(format!("{tag}-rawdup"))
    .bind(&user)
    .execute(pool)
    .await
    .expect_err("raw duplicate must violate partial unique index");
    assert!(
        is_unique_violation(&raw_err),
        "应为 23505 唯一冲突: {raw_err}"
    );

    // 空 source_id 不参与部分唯一索引：两条可共存（消息快照语义）。
    for i in 0..2 {
        sqlx::query(
            "INSERT INTO favorites.favorites \
             (id,user_id,source_kind,source_conv,source_msg_id,source_id,kind,text,media_id,sender,\
              sent_at_ms,snapshot_label,sort_order,revoked,created_at,updated_at) \
             VALUES ($1,$2,'message','c1',$3,'','message','','','',0,'',0,FALSE,0,0)",
        )
        .bind(format!("{tag}-empty-{i}"))
        .bind(&user)
        .bind(format!("msg-{i}"))
        .execute(pool)
        .await
        .expect("empty source_id rows excluded from object unique index");
    }

    cleanup(&store, &tag).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_message_favorite_idempotent_and_snapshot() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过消息收藏幂等测试");
        return;
    };
    let user = format!("{tag}-u");
    let input = MessageFavoriteInput {
        source_conv: "conv-1".into(),
        source_msg_id: "msg-1".into(),
        kind: "text".into(),
        text: "客户端不可信文本".into(),
        media_id: String::new(),
        sender: "sender-1".into(),
        sent_at_ms: 123,
        snapshot_label: String::new(),
    };
    let auth = AuthoritativeMessage {
        kind: "text".into(),
        text: "权威快照正文".into(),
        media_id: String::new(),
        sender: "sender-1".into(),
        sent_at_ms: 123,
    };

    let a = store
        .add_message_favorite(&user, &input, &auth)
        .await
        .expect("first");
    let b = store
        .add_message_favorite(&user, &input, &auth)
        .await
        .expect("repeat");
    assert_eq!(a.id, b.id, "同会话同消息幂等");
    assert_eq!(a.text, "权威快照正文", "落库的是权威快照而非客户端字段");

    // 不同消息是不同收藏。
    let mut input2 = input.clone();
    input2.source_msg_id = "msg-2".into();
    let c = store
        .add_message_favorite(&user, &input2, &auth)
        .await
        .expect("second msg");
    assert_ne!(a.id, c.id);

    cleanup(&store, &tag).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_notes_client_id_idempotent_and_optimistic_lock() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过笔记幂等/乐观锁测试");
        return;
    };
    let user = format!("{tag}-u");
    let client_id = format!("cli-{tag}");

    let n1 = store
        .create_note(&user, &client_id, "标题", "正文")
        .await
        .expect("create note");
    let n2 = store
        .create_note(&user, &client_id, "标题-重复", "正文-重复")
        .await
        .expect("idempotent create");
    assert_eq!(n1.id, n2.id, "同 (user,client_id) 幂等返回既有笔记");
    assert_eq!(n1.title, "标题", "幂等不得覆盖既有内容");

    // 乐观锁：v1 更新成功到 v2；再用旧版本 v1 更新必须冲突并返回当前版本 2。
    let updated = store
        .update_note_optimistic(&user, &n1.id, 1, "新标题", "新正文")
        .await
        .expect("update v1");
    let note = updated.expect("v1 matches");
    assert_eq!(note.version, 2);

    let conflict = store
        .update_note_optimistic(&user, &n1.id, 1, "旧版本", "x")
        .await
        .expect("conflict returns Ok(Err(current))");
    let current = conflict.expect_err("stale version must conflict");
    assert_eq!(current, 2, "冲突应回传当前版本");

    cleanup(&store, &tag).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_favorites_multi_user_isolation() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过多用户隔离测试");
        return;
    };
    let alice = format!("{tag}-alice");
    let bob = format!("{tag}-bob");

    let fav = store
        .add_object_favorite(&alice, "moment", "secret-src", "alice 收藏")
        .await
        .expect("alice favorite");

    // Bob 读不到、删不掉 Alice 的收藏。
    assert!(store
        .get_favorite(&bob, &fav.id)
        .await
        .expect("get")
        .is_none());
    assert!(!store
        .delete_favorite(&bob, &fav.id)
        .await
        .expect("delete by bob"));
    // Alice 本人可读可删。
    assert!(store
        .get_favorite(&alice, &fav.id)
        .await
        .expect("get")
        .is_some());
    assert!(store
        .delete_favorite(&alice, &fav.id)
        .await
        .expect("delete by alice"));

    cleanup(&store, &tag).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_sticker_pack_and_install_idempotent() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过表情包测试");
        return;
    };
    let user = format!("{tag}-u");
    let pack = store
        .create_sticker_pack(
            &user,
            &StickerPackInput {
                name: "测试包".into(),
                license: "cc0-1.0".into(),
                visibility: "public".into(),
                stickers: vec![],
            },
        )
        .await
        .expect("create pack");

    // 非法 license 必须 fail-closed 拒绝。
    let bad = store
        .create_sticker_pack(
            &user,
            &StickerPackInput {
                name: "bad".into(),
                license: "unknown-license".into(),
                visibility: "public".into(),
                stickers: vec![],
            },
        )
        .await;
    assert!(bad.is_err(), "非白名单 license 必须拒绝");

    // 直接插一张贴纸用于安装。
    let sticker_id = format!("{tag}-stk");
    sqlx::query(
        "INSERT INTO favorites.stickers (id,pack_id,media_id,name,sort_order,created_at) \
         VALUES ($1,$2,$3,'s',0,0)",
    )
    .bind(&sticker_id)
    .bind(&pack.id)
    .bind(format!("{tag}-media"))
    .execute(store.pool())
    .await
    .expect("insert sticker");

    store
        .install_sticker(&user, &sticker_id)
        .await
        .expect("install");
    store
        .install_sticker(&user, &sticker_id)
        .await
        .expect("install repeat idempotent");
    let installed = store.list_installed_stickers(&user).await.expect("list");
    assert_eq!(installed.len(), 1, "重复安装幂等，只一行");
    assert!(store
        .uninstall_sticker(&user, &sticker_id)
        .await
        .expect("uninstall"));
    assert!(store
        .list_installed_stickers(&user)
        .await
        .expect("list after uninstall")
        .is_empty());

    cleanup(&store, &tag).await;
}

// ----------------------------------------------------------------- revoke SQL 函数

/// 直接种一条对象收藏（可指定快照三列），用于 SQL 撤权函数真实行测试。
async fn seed_revoke_row(
    pool: &sqlx::PgPool,
    id: &str,
    user_id: &str,
    kind: &str,
    source_id: &str,
    text: &str,
    media_id: &str,
    label: &str,
) {
    sqlx::query(
        "INSERT INTO favorites.favorites \
         (id,user_id,source_kind,source_conv,source_msg_id,source_id,kind,text,media_id,sender,\
          sent_at_ms,snapshot_label,sort_order,revoked,created_at,updated_at) \
         VALUES ($1,$2,'object','','',$3,$4,$5,$6,'sender',0,$7,0,FALSE,0,0)",
    )
    .bind(id)
    .bind(user_id)
    .bind(source_id)
    .bind(kind)
    .bind(text)
    .bind(media_id)
    .bind(label)
    .execute(pool)
    .await
    .expect("seed revoke row");
}

async fn fetch_revoke_cols(pool: &sqlx::PgPool, id: &str) -> (bool, String, String, String) {
    sqlx::query_as::<_, (bool, String, String, String)>(
        "SELECT revoked, text, media_id, snapshot_label FROM favorites.favorites WHERE id=$1",
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .expect("fetch revoke cols")
}

async fn call_revoke_fn(pool: &sqlx::PgPool, user_id: &str, kind: &str, source_id: &str) -> i64 {
    sqlx::query_scalar::<_, i64>("SELECT favorites.revoke_object_favorites($1,'object',$2,$3)")
        .bind(user_id)
        .bind(kind)
        .bind(source_id)
        .fetch_one(pool)
        .await
        .expect("call revoke function")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_revoke_sql_function_kind_and_user_semantics() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过撤权函数语义测试");
        return;
    };
    let pool = store.pool();

    // kind 维度：同一 source_id 不同 kind 互不误撤（#654 HIGH 8）。
    let u = format!("{tag}-u1");
    seed_revoke_row(
        pool,
        &format!("{tag}-k-moment"),
        &u,
        "moment",
        "shared-src",
        "m-text",
        "m-media",
        "m-label",
    )
    .await;
    seed_revoke_row(
        pool,
        &format!("{tag}-k-video"),
        &u,
        "video",
        "shared-src",
        "v-text",
        "v-media",
        "v-label",
    )
    .await;
    let n = call_revoke_fn(pool, "", "moment", "shared-src").await;
    assert_eq!(n, 1, "只撤 moment 一条，video 同 source_id 不受影响");
    let m = fetch_revoke_cols(pool, &format!("{tag}-k-moment")).await;
    assert!(
        m.0 && m.1.is_empty() && m.2.is_empty() && m.3.is_empty(),
        "moment 撤权后三列清空"
    );
    let v = fetch_revoke_cols(pool, &format!("{tag}-k-video")).await;
    assert!(
        !v.0 && v.1 == "v-text" && v.2 == "v-media" && v.3 == "v-label",
        "video 行不得被误撤"
    );

    // p_user_id='' 撤销所有收藏者（作者删帖场景）。
    let a = format!("{tag}-all-a");
    let b = format!("{tag}-all-b");
    seed_revoke_row(
        pool,
        &format!("{tag}-all-a"),
        &a,
        "moment",
        "src-all",
        "t",
        "m",
        "l",
    )
    .await;
    seed_revoke_row(
        pool,
        &format!("{tag}-all-b"),
        &b,
        "moment",
        "src-all",
        "t",
        "m",
        "l",
    )
    .await;
    let n = call_revoke_fn(pool, "", "moment", "src-all").await;
    assert_eq!(n, 2, "p_user_id='' 应撤销所有收藏者");
    assert!(fetch_revoke_cols(pool, &format!("{tag}-all-a")).await.0);
    assert!(fetch_revoke_cols(pool, &format!("{tag}-all-b")).await.0);

    // 非空 p_user_id 只撤该用户，其他收藏者保留。
    let c = format!("{tag}-one-c");
    let d = format!("{tag}-one-d");
    seed_revoke_row(
        pool,
        &format!("{tag}-one-c"),
        &c,
        "moment",
        "src-one",
        "t",
        "m",
        "l",
    )
    .await;
    seed_revoke_row(
        pool,
        &format!("{tag}-one-d"),
        &d,
        "moment",
        "src-one",
        "t",
        "m",
        "l",
    )
    .await;
    let n = call_revoke_fn(pool, &c, "moment", "src-one").await;
    assert_eq!(n, 1, "指定 p_user_id 只撤该用户一条");
    assert!(fetch_revoke_cols(pool, &format!("{tag}-one-c")).await.0);
    assert!(
        !fetch_revoke_cols(pool, &format!("{tag}-one-d")).await.0,
        "其他用户收藏不受影响"
    );

    cleanup(&store, &tag).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_revoke_sql_function_rollback_restores_snapshot() {
    let Some((store, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过撤权函数回滚测试");
        return;
    };
    let pool = store.pool();
    let u = format!("{tag}-u");
    let id = format!("{tag}-rb");
    seed_revoke_row(
        pool,
        &id,
        &u,
        "moment",
        "src-rb",
        "原始正文",
        "原始媒体",
        "原始标签",
    )
    .await;

    // 事务内调用函数：命中并清空三列；随后回滚，行与快照全部恢复。
    let mut tx = pool.begin().await.expect("begin");
    let n =
        sqlx::query_scalar::<_, i64>("SELECT favorites.revoke_object_favorites($1,'object',$2,$3)")
            .bind(&u)
            .bind("moment")
            .bind("src-rb")
            .fetch_one(&mut *tx)
            .await
            .expect("in-tx revoke");
    assert_eq!(n, 1);
    let inside = sqlx::query_as::<_, (bool, String, String, String)>(
        "SELECT revoked, text, media_id, snapshot_label FROM favorites.favorites WHERE id=$1",
    )
    .bind(&id)
    .fetch_one(&mut *tx)
    .await
    .expect("inside tx");
    assert!(
        inside.0 && inside.1.is_empty() && inside.2.is_empty() && inside.3.is_empty(),
        "事务内三列已清空"
    );
    tx.rollback().await.expect("rollback");

    let after = fetch_revoke_cols(pool, &id).await;
    assert!(!after.0, "回滚后 revoked 恢复 FALSE");
    assert_eq!(after.1, "原始正文", "回滚后 text 恢复");
    assert_eq!(after.2, "原始媒体", "回滚后 media_id 恢复");
    assert_eq!(after.3, "原始标签", "回滚后 snapshot_label 恢复");

    cleanup(&store, &tag).await;
}
