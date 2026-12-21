//! 原生 PostgreSQL 内容仓储真实集成测试（issue #682 PR 2.1）。
//!
//! 仅在 `WXLIKE_TEST_PG_URL` 存在时执行（pg-integration job 注入并已应用
//! migrations/0001）；缺失时开头 return 跳过，不计 ignored。测试函数统一 `postgres_`
//! 前缀，由 ci/jobs/build/pg_platform_tests.sh 的 PG-CONTENT-TESTS 段自动发现。
//!
//! 覆盖验收点：
//! * 删帖→撤销对象收藏在【同一 PG 事务】内成功（提交后帖子软删、收藏 revoked）；
//! * 同一事务回滚后帖子仍 active、收藏仍在且未撤销（失败整体回滚，不半提交）；
//! * 点赞/取消点赞计数在事务内正确（重复点赞幂等、饱和减法）；
//! * 通知 dedupe 部分唯一索引；公开内容索引 upsert + 搜索；
//! * 多用户隔离（非作者不能删他人帖子，返回 NotFound 且数据不变）；
//! * 核心朋友圈发布/列表/评论行为。

use std::time::{SystemTime, UNIX_EPOCH};

use wxlike_content::{PgContentStore, PgFavoritesStore};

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
    format!("pgcnt-{}-{nanos}", std::process::id())
}

async fn connect() -> Option<(PgContentStore, PgFavoritesStore, String)> {
    let url = pg_url()?;
    let tag = unique_tag();
    let content = PgContentStore::open(&url)
        .await
        .expect("connect content store");
    let favorites = PgFavoritesStore::from_pool(content.pool().clone());
    Some((content, favorites, tag))
}

/// 只清理本测试 tag 前缀写入的行；清理失败显式打印（不静默吞错）。
/// favorites 与 content 共享同一 PgPool，故收藏行也经 content 池清理。
async fn cleanup(content: &PgContentStore, _favorites: &PgFavoritesStore, tag: &str) {
    let pool = content.pool();
    let like = format!("{tag}-%");
    let statements = [
        "DELETE FROM content.moment_likes WHERE moment_id IN (SELECT id FROM content.moments WHERE author_id LIKE $1)",
        "DELETE FROM content.moment_comments WHERE moment_id IN (SELECT id FROM content.moments WHERE author_id LIKE $1)",
        "DELETE FROM content.moments WHERE author_id LIKE $1",
        "DELETE FROM content.notifications WHERE user_id LIKE $1",
        "DELETE FROM content.content_index WHERE author_id LIKE $1",
        "DELETE FROM content.content_media_refs WHERE owner_id LIKE $1",
        "DELETE FROM content.articles WHERE author_id LIKE $1",
        "DELETE FROM content.video_posts WHERE author_id LIKE $1",
        "DELETE FROM content.statuses WHERE owner_id LIKE $1",
        "DELETE FROM favorites.favorites WHERE user_id LIKE $1",
    ];
    for sql in statements {
        if let Err(e) = sqlx::query(sql).bind(&like).execute(pool).await {
            eprintln!("cleanup [{tag}] failed for `{sql}`: {e}");
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_delete_moment_revokes_favorites_in_one_tx_commit() {
    let Some((content, favorites, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过删帖撤收藏提交测试");
        return;
    };
    let author = format!("{tag}-author");
    let fan = format!("{tag}-fan");

    let moment = content
        .publish_moment(&author, "删帖撤收藏", "public", "", &[])
        .await
        .expect("publish moment");
    let fav = favorites
        .add_object_favorite(&fan, "moment", &moment.id, "摘要")
        .await
        .expect("fan favorites moment");

    // 作者删帖：同一事务软删 + 撤销所有收藏者的对象收藏。
    let revoked = content
        .delete_moment_and_revoke_favorites(&author, &moment.id)
        .await
        .expect("delete + revoke commit");
    assert!(revoked >= 1, "应至少撤销 fan 的一条收藏，实际 {revoked}");

    let after = content
        .get_moment(&moment.id)
        .await
        .expect("get")
        .expect("moment");
    assert_eq!(after.state, "deleted", "帖子应软删");
    assert!(after.deleted_at.is_some(), "deleted_at 应落库");

    let fav_after = favorites
        .get_favorite(&fan, &fav.id)
        .await
        .expect("get favorite")
        .expect("favorite row still exists (revoked, not deleted)");
    assert!(fav_after.revoked, "收藏应被撤销");
    assert_eq!(fav_after.text, "", "撤销后正文应清空（引用语义）");

    cleanup(&content, &favorites, &tag).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_delete_moment_revoke_rollback_keeps_favorite() {
    let Some((content, favorites, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过回滚保留测试");
        return;
    };
    let author = format!("{tag}-author");
    let fan = format!("{tag}-fan");

    let moment = content
        .publish_moment(&author, "回滚测试", "public", "", &[])
        .await
        .expect("publish moment");
    let fav = favorites
        .add_object_favorite(&fan, "moment", &moment.id, "摘要")
        .await
        .expect("fan favorites moment");

    // 显式事务：执行删帖+撤收藏后【回滚】，模拟中途失败整体撤销。
    let mut tx = content.pool().begin().await.expect("begin");
    let revoked =
        PgContentStore::delete_moment_and_revoke_favorites_in_tx(&mut *tx, &author, &moment.id)
            .await
            .expect("in-tx delete+revoke");
    assert_eq!(revoked, 1, "事务内撤销 1 条");
    tx.rollback().await.expect("rollback");

    // 回滚后：帖子仍 active，收藏仍在且未撤销。
    let after = content
        .get_moment(&moment.id)
        .await
        .expect("get")
        .expect("moment");
    assert_eq!(after.state, "active", "回滚后帖子必须仍 active");
    assert!(after.deleted_at.is_none(), "回滚后 deleted_at 必须为空");

    let fav_after = favorites
        .get_favorite(&fan, &fav.id)
        .await
        .expect("get favorite")
        .expect("favorite must survive rollback");
    assert!(!fav_after.revoked, "回滚后收藏必须恢复为未撤销");
    assert_eq!(fav_after.text, "摘要", "回滚后收藏正文应恢复");

    cleanup(&content, &favorites, &tag).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_moment_like_count_transactional() {
    let Some((content, _favorites, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过点赞计数测试");
        return;
    };
    let author = format!("{tag}-author");
    let user = format!("{tag}-user");
    let moment = content
        .publish_moment(&author, "点赞", "public", "", &[])
        .await
        .expect("publish");

    let first = content.like_moment(&user, &moment.id).await.expect("like");
    assert!(first, "首次点赞返回 true");
    let second = content
        .like_moment(&user, &moment.id)
        .await
        .expect("repeat like");
    assert!(!second, "重复点赞幂等返回 false");

    let m = content
        .get_moment(&moment.id)
        .await
        .expect("get")
        .expect("m");
    assert_eq!(m.like_count, 1, "计数只 +1");

    let unliked = content
        .unlike_moment(&user, &moment.id)
        .await
        .expect("unlike");
    assert!(unliked);
    let m2 = content
        .get_moment(&moment.id)
        .await
        .expect("get")
        .expect("m");
    assert_eq!(m2.like_count, 0, "取消后计数饱和归零");

    cleanup(&content, &_favorites, &tag).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_notification_dedupe_partial_unique() {
    let Some((content, _favorites, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过通知去重测试");
        return;
    };
    let user = format!("{tag}-user");
    let first = content
        .insert_notification(
            &user, 1, "like", "actor", "moment", "m1", "赞了", "dedupe-1",
        )
        .await
        .expect("first insert");
    assert!(first.is_some());
    let second = content
        .insert_notification(
            &user, 2, "like", "actor", "moment", "m1", "赞了", "dedupe-1",
        )
        .await
        .expect("duplicate insert");
    assert!(second.is_none(), "相同 dedupe_key 必须被部分唯一索引去重");

    let list = content
        .list_notifications(&user, 50, 0)
        .await
        .expect("list");
    assert_eq!(list.len(), 1, "只保留一条通知");

    cleanup(&content, &_favorites, &tag).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_content_index_upsert_and_search() {
    let Some((content, _favorites, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过内容索引测试");
        return;
    };
    let author = format!("{tag}-author");
    content
        .upsert_content_index("moment", "doc-1", &author, "public", "独特关键词阿尔法")
        .await
        .expect("upsert 1");
    content
        .upsert_content_index(
            "moment",
            "doc-1",
            &author,
            "public",
            "独特关键词阿尔法-更新",
        )
        .await
        .expect("upsert 2 same doc");

    let hits = content
        .search_content_index("阿尔法", Some("moment"), 20)
        .await
        .expect("search");
    assert_eq!(hits.len(), 1, "同 (kind,doc_id) upsert 只一行");
    assert_eq!(hits[0].text, "独特关键词阿尔法-更新");

    cleanup(&content, &_favorites, &tag).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_non_author_cannot_delete_others_moment() {
    let Some((content, _favorites, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过多用户隔离测试");
        return;
    };
    let alice = format!("{tag}-alice");
    let bob = format!("{tag}-bob");
    let moment = content
        .publish_moment(&alice, "Alice 的帖子", "public", "", &[])
        .await
        .expect("alice publish");

    // Bob 尝试删除 Alice 的帖子：FOR UPDATE 归属校验失败 → NotFound，数据不变。
    let err = content
        .delete_moment_and_revoke_favorites(&bob, &moment.id)
        .await
        .expect_err("non-author delete must fail closed");
    assert!(
        matches!(err, wxlike_content::PgContentError::NotFound(_)),
        "应为 NotFound，实际: {err}"
    );
    let after = content
        .get_moment(&moment.id)
        .await
        .expect("get")
        .expect("m");
    assert_eq!(after.state, "active", "越权删除不得改变帖子状态");

    cleanup(&content, &_favorites, &tag).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_moment_publish_feed_and_comment() {
    let Some((content, _favorites, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过核心朋友圈行为测试");
        return;
    };
    let author = format!("{tag}-author");
    let moment = content
        .publish_moment(&author, "核心行为", "public", "", &[])
        .await
        .expect("publish");

    let feed = content.list_active_moments(50, 0).await.expect("feed");
    assert!(feed.iter().any(|m| m.id == moment.id), "feed 应包含新帖");

    let comment = content
        .comment_moment(&author, &moment.id, "", 0, "评论一条")
        .await
        .expect("comment");
    assert_eq!(comment.moment_id, moment.id);
    let m = content
        .get_moment(&moment.id)
        .await
        .expect("get")
        .expect("m");
    assert_eq!(m.comment_count, 1, "评论计数 +1");

    cleanup(&content, &_favorites, &tag).await;
}
