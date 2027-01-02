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

use async_trait::async_trait;
use wxlike_content::favorites::ObjectAuthority;
use wxlike_content::{
    AuthorNamePort, ContentError, PgContentError, PgContentStore, PgFavoritesError,
    PgFavoritesStore, PgNotificationInput,
};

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
        "DELETE FROM content.video_comments WHERE video_id IN (SELECT id FROM content.video_posts WHERE author_id LIKE $1)",
        "DELETE FROM content.video_posts WHERE author_id LIKE $1",
        "DELETE FROM content.status_audit WHERE owner_id LIKE $1",
        "DELETE FROM content.statuses WHERE owner_id LIKE $1",
        "DELETE FROM favorites.favorites WHERE user_id LIKE $1",
    ];
    for sql in statements {
        if let Err(e) = sqlx::query(sql).bind(&like).execute(pool).await {
            eprintln!("cleanup [{tag}] failed for `{sql}`: {e}");
        }
    }
}

/// 绕过仓储直接种一条带 `text/media_id/snapshot_label` 的对象收藏（模拟真实引用快照），
/// 用于断言撤权后三列被清空、回滚后原样恢复。
async fn seed_rich_object_favorite(
    pool: &sqlx::PgPool,
    tag: &str,
    user_id: &str,
    kind: &str,
    source_id: &str,
) -> String {
    let id = format!("{tag}-fav-{kind}");
    sqlx::query(
        "INSERT INTO favorites.favorites \
         (id,user_id,source_kind,source_conv,source_msg_id,source_id,kind,text,media_id,sender,\
          sent_at_ms,snapshot_label,sort_order,revoked,created_at,updated_at) \
         VALUES ($1,$2,'object','','',$3,$4,$5,$6,'sender-1',$7,$8,0,FALSE,$9,$9)",
    )
    .bind(&id)
    .bind(user_id)
    .bind(source_id)
    .bind(kind)
    .bind("收藏正文快照")
    .bind("media-123")
    .bind(1_700_000_000_000_i64)
    .bind("摘要标签")
    .bind(1_700_000_000_000_i64)
    .execute(pool)
    .await
    .expect("seed rich object favorite");
    id
}

async fn count_content_index(pool: &sqlx::PgPool, kind: &str, doc_id: &str) -> i64 {
    sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM content.content_index WHERE kind=$1 AND doc_id=$2",
    )
    .bind(kind)
    .bind(doc_id)
    .fetch_one(pool)
    .await
    .expect("count content_index")
}

async fn count_media_refs(pool: &sqlx::PgPool, kind: &str, ref_id: &str) -> i64 {
    sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM content.content_media_refs WHERE kind=$1 AND ref_id=$2",
    )
    .bind(kind)
    .bind(ref_id)
    .fetch_one(pool)
    .await
    .expect("count content_media_refs")
}

async fn video_state(pool: &sqlx::PgPool, video_id: &str) -> String {
    sqlx::query_scalar::<_, String>("SELECT state FROM content.video_posts WHERE id=$1")
        .bind(video_id)
        .fetch_one(pool)
        .await
        .expect("video state")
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
    // 带 text/media_id/snapshot_label 的真实引用快照收藏。
    let fav_id = seed_rich_object_favorite(content.pool(), &tag, &fan, "moment", &moment.id).await;
    // 公开索引与媒体引用，删帖须在同一事务清除。
    content
        .upsert_content_index("moment", &moment.id, &author, "public", "删帖索引关键词")
        .await
        .expect("seed content_index");
    content
        .add_media_ref(&author, "media-123", "moment", &moment.id)
        .await
        .expect("seed media_ref");

    // 作者删帖：同一事务软删 + 清索引/媒体 + 撤销所有收藏者的对象收藏。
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
        .get_favorite(&fan, &fav_id)
        .await
        .expect("get favorite")
        .expect("favorite row still exists (revoked, not deleted)");
    assert!(fav_after.revoked, "收藏应被撤销");
    // BLOCKING-1：撤权必须清空引用快照三列（对齐 SQLite service.rs:730）。
    assert_eq!(fav_after.text, "", "撤销后 text 应清空");
    assert_eq!(fav_after.media_id, "", "撤销后 media_id 应清空");
    assert_eq!(fav_after.snapshot_label, "", "撤销后 snapshot_label 应清空");

    assert_eq!(
        count_content_index(content.pool(), "moment", &moment.id).await,
        0,
        "提交后 content_index 应同事务删除"
    );
    assert_eq!(
        count_media_refs(content.pool(), "moment", &moment.id).await,
        0,
        "提交后 content_media_refs 应同事务删除"
    );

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
    let fav_id = seed_rich_object_favorite(content.pool(), &tag, &fan, "moment", &moment.id).await;
    content
        .upsert_content_index("moment", &moment.id, &author, "public", "回滚索引关键词")
        .await
        .expect("seed content_index");
    content
        .add_media_ref(&author, "media-123", "moment", &moment.id)
        .await
        .expect("seed media_ref");

    // 显式事务：执行删帖+清索引/媒体+撤收藏后【回滚】，模拟中途失败整体撤销。
    let mut tx = content.pool().begin().await.expect("begin");
    let revoked =
        PgContentStore::delete_moment_and_revoke_favorites_in_tx(&mut tx, &author, &moment.id)
            .await
            .expect("in-tx delete+revoke");
    assert_eq!(revoked, 1, "事务内撤销 1 条");
    tx.rollback().await.expect("rollback");

    // 回滚后：帖子仍 active，收藏仍在且未撤销，快照三列恢复。
    let after = content
        .get_moment(&moment.id)
        .await
        .expect("get")
        .expect("moment");
    assert_eq!(after.state, "active", "回滚后帖子必须仍 active");
    assert!(after.deleted_at.is_none(), "回滚后 deleted_at 必须为空");

    let fav_after = favorites
        .get_favorite(&fan, &fav_id)
        .await
        .expect("get favorite")
        .expect("favorite must survive rollback");
    assert!(!fav_after.revoked, "回滚后收藏必须恢复为未撤销");
    assert_eq!(fav_after.text, "收藏正文快照", "回滚后 text 应恢复");
    assert_eq!(fav_after.media_id, "media-123", "回滚后 media_id 应恢复");
    assert_eq!(
        fav_after.snapshot_label, "摘要标签",
        "回滚后 snapshot_label 应恢复"
    );

    assert_eq!(
        count_content_index(content.pool(), "moment", &moment.id).await,
        1,
        "回滚后 content_index 必须恢复"
    );
    assert_eq!(
        count_media_refs(content.pool(), "moment", &moment.id).await,
        1,
        "回滚后 content_media_refs 必须恢复"
    );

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
        .insert_notification(PgNotificationInput {
            user_id: &user,
            seq: 1,
            kind: "like",
            actor_id: "actor",
            target_kind: "moment",
            target_id: "m1",
            text: "赞了",
            created_at: 1_700_000_000_000,
            dedupe_key: "dedupe-1",
        })
        .await
        .expect("first insert");
    assert!(first.is_some());
    let second = content
        .insert_notification(PgNotificationInput {
            user_id: &user,
            seq: 2,
            kind: "like",
            actor_id: "actor",
            target_kind: "moment",
            target_id: "m1",
            text: "赞了",
            created_at: 1_700_000_000_000,
            dedupe_key: "dedupe-1",
        })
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_delete_video_revoke_rollback_keeps_favorite() {
    let Some((content, favorites, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过删视频回滚测试");
        return;
    };
    let author = format!("{tag}-author");
    let fan = format!("{tag}-fan");

    let video = content
        .publish_video(&author, "vid-media-1", "视频文案", "", 0)
        .await
        .expect("publish video");
    let fav_id = seed_rich_object_favorite(content.pool(), &tag, &fan, "video", &video.id).await;
    content
        .upsert_content_index("video", &video.id, &author, "public", "视频索引")
        .await
        .expect("seed video index");
    content
        .add_media_ref(&author, "vid-media-1", "video", &video.id)
        .await
        .expect("seed video media_ref");

    let mut tx = content.pool().begin().await.expect("begin");
    let revoked =
        PgContentStore::delete_video_and_revoke_favorites_in_tx(&mut tx, &author, &video.id)
            .await
            .expect("in-tx delete video + revoke");
    assert_eq!(revoked, 1, "事务内撤销 1 条视频收藏");
    tx.rollback().await.expect("rollback");

    assert_eq!(
        video_state(content.pool(), &video.id).await,
        "published",
        "回滚后视频仍 published"
    );
    let fav = favorites
        .get_favorite(&fan, &fav_id)
        .await
        .expect("get")
        .expect("fav survives");
    assert!(!fav.revoked, "回滚后视频收藏恢复未撤销");
    assert_eq!(fav.media_id, "media-123", "回滚后收藏快照恢复");
    assert_eq!(
        count_content_index(content.pool(), "video", &video.id).await,
        1
    );
    assert_eq!(
        count_media_refs(content.pool(), "video", &video.id).await,
        1
    );

    cleanup(&content, &favorites, &tag).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_delete_article_revoke_rollback_keeps_favorite() {
    let Some((content, favorites, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过删文章回滚测试");
        return;
    };
    let author = format!("{tag}-author");
    let fan = format!("{tag}-fan");

    let article = content
        .create_article(&author, &author, "文章标题", "{}", "<p>body</p>")
        .await
        .expect("create article");
    let published = content
        .publish_article(&article.id, &author)
        .await
        .expect("publish article");
    assert!(published, "文章发布成功");

    let fav_id =
        seed_rich_object_favorite(content.pool(), &tag, &fan, "article", &article.id).await;
    content
        .upsert_content_index("article", &article.id, &author, "public", "文章索引")
        .await
        .expect("seed article index");
    content
        .add_media_ref(&author, "art-media-1", "article", &article.id)
        .await
        .expect("seed article media_ref");

    let mut tx = content.pool().begin().await.expect("begin");
    let revoked =
        PgContentStore::delete_article_and_revoke_favorites_in_tx(&mut tx, &author, &article.id)
            .await
            .expect("in-tx delete article + revoke");
    assert_eq!(revoked, 1, "事务内撤销 1 条文章收藏");
    tx.rollback().await.expect("rollback");

    let after = content
        .get_article(&article.id)
        .await
        .expect("get")
        .expect("article survives");
    assert_eq!(after.state, "published", "回滚后文章仍 published");
    let fav = favorites
        .get_favorite(&fan, &fav_id)
        .await
        .expect("get")
        .expect("fav survives");
    assert!(!fav.revoked, "回滚后文章收藏恢复未撤销");
    assert_eq!(fav.snapshot_label, "摘要标签", "回滚后收藏快照恢复");
    assert_eq!(
        count_content_index(content.pool(), "article", &article.id).await,
        1
    );
    assert_eq!(
        count_media_refs(content.pool(), "article", &article.id).await,
        1
    );

    cleanup(&content, &favorites, &tag).await;
}

/// 测试用作者名投影：content schema 不冗余用户表，经端口注入。
struct TagAuthorNames;
impl AuthorNamePort for TagAuthorNames {
    fn author_name(&self, author_id: &str) -> Option<String> {
        Some(format!("pg-name-{author_id}"))
    }
}

/// §9.3⑤ PG 视频评论：复合游标 (created_at,id) 同毫秒跨页不丢/不重 + author_name 投影
/// + 软删（视频作者可删、他人越权 Forbidden、计数重算）。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_video_comments_composite_cursor_and_soft_delete() {
    let Some((content, _favorites, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过视频评论复合游标测试");
        return;
    };
    let author = format!("{tag}-author");
    let other = format!("{tag}-other");
    let video = content
        .publish_video(&author, "vid-comment-media", "评论游标视频", "", 0)
        .await
        .expect("publish video");

    // 五条评论同一毫秒 1_700_000_000_000，id 字典序 vc1..vc5；DESC 应为 vc5..vc1。
    let ts = 1_700_000_000_000_i64;
    let mut ids = Vec::new();
    for i in 1..=5 {
        let cid = format!("{tag}-vc{i}");
        ids.push(cid.clone());
        sqlx::query(
            "INSERT INTO content.video_comments (id,video_id,author_id,parent_id,depth,text,state,created_at) \
             VALUES ($1,$2,$3,'',0,$4,'active',$5)",
        )
        .bind(&cid)
        .bind(&video.id)
        .bind(&author)
        .bind(format!("comment-{i}"))
        .bind(ts)
        .execute(content.pool())
        .await
        .expect("seed video comment");
    }

    // 每页 2 条，用复合游标翻完，断言无丢/重且顺序为 id DESC。
    let mut seen: Vec<String> = Vec::new();
    let mut cursor: Option<(i64, String)> = None;
    let mut pages = 0;
    loop {
        let page = content
            .video_comments_list(&video.id, cursor, 2, Some(&TagAuthorNames))
            .await
            .expect("list comments page");
        if page.is_empty() {
            break;
        }
        for c in &page {
            seen.push(c.id.clone());
            assert_eq!(
                c.author_name,
                format!("pg-name-{author}"),
                "author_name 投影"
            );
            assert_eq!(c.created_at, ts);
        }
        pages += 1;
        let last = page.last().expect("last");
        cursor = Some((last.created_at, last.id.clone()));
        if page.len() < 2 {
            break;
        }
        assert!(pages <= 10);
    }
    let expected: Vec<String> = (1..=5).rev().map(|i| format!("{tag}-vc{i}")).collect();
    assert_eq!(seen, expected, "同毫秒复合游标跨页必须有序且不丢/重");
    assert_eq!(pages, 3);

    // 视频作者软删 vc1：成功且列表只剩 4 条，comment_count 重算为 4。
    let vc1 = format!("{tag}-vc1");
    content
        .video_comment_delete(&author, &video.id, &vc1)
        .await
        .expect("video author deletes comment");
    let remaining = content
        .video_comments_list(&video.id, None, 100, Some(&TagAuthorNames))
        .await
        .expect("list after delete");
    assert_eq!(remaining.len(), 4);
    assert!(remaining.iter().all(|c| c.id != vc1));
    let count: i64 =
        sqlx::query_scalar("SELECT comment_count FROM content.video_posts WHERE id=$1")
            .bind(&video.id)
            .fetch_one(content.pool())
            .await
            .expect("comment_count");
    assert_eq!(count, 4, "软删后 comment_count 同事务重算");

    // 非视频作者、非评论作者 → Forbidden（不被 NotFound 掩盖）。
    let vc2 = format!("{tag}-vc2");
    let err = content
        .video_comment_delete(&other, &video.id, &vc2)
        .await
        .expect_err("stranger cannot delete");
    assert!(
        matches!(err, PgContentError::Forbidden(_)),
        "越权删除必须 Forbidden，实际: {err:?}"
    );

    cleanup(&content, &_favorites, &tag).await;
}

/// §9.3① PG 到期 sweep：同事务置 expired + 写 status_audit(expire/ttl_24h)
/// + 撤销 kind='status' 对象收藏，提交后全部可见。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_status_sweep_expires_audits_and_revokes_in_one_tx() {
    let Some((content, favorites, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 status sweep 成功测试");
        return;
    };
    let owner = format!("{tag}-owner");
    let fan = format!("{tag}-fan");
    let status = content
        .set_status(
            &owner,
            "text",
            "即将过期",
            "",
            "friends",
            "",
            24 * 3600 * 1000,
        )
        .await
        .expect("set status");
    sqlx::query("UPDATE content.statuses SET expires_at=0 WHERE id=$1")
        .bind(&status.id)
        .execute(content.pool())
        .await
        .expect("force expired");
    let fav_id = seed_rich_object_favorite(content.pool(), &tag, &fan, "status", &status.id).await;

    let swept = content
        .sweep_expired_statuses(1_700_000_000_000)
        .await
        .expect("sweep");
    assert_eq!(swept, 1);

    let state: String = sqlx::query_scalar("SELECT state FROM content.statuses WHERE id=$1")
        .bind(&status.id)
        .fetch_one(content.pool())
        .await
        .expect("state");
    assert_eq!(state, "expired");
    let action: String =
        sqlx::query_scalar("SELECT action FROM content.status_audit WHERE status_id=$1")
            .bind(&status.id)
            .fetch_one(content.pool())
            .await
            .expect("audit action");
    assert_eq!(action, "expire");
    let reason: String =
        sqlx::query_scalar("SELECT reason FROM content.status_audit WHERE status_id=$1")
            .bind(&status.id)
            .fetch_one(content.pool())
            .await
            .expect("audit reason");
    assert_eq!(reason, "ttl_24h");
    let fav = favorites
        .get_favorite(&fan, &fav_id)
        .await
        .expect("get fav")
        .expect("fav");
    assert!(fav.revoked, "sweep 必须撤销 kind=status 对象收藏");

    cleanup(&content, &favorites, &tag).await;
}

/// §9.3① PG sweep 回滚：调用事务原语后 rollback，状态仍 active、无审计、收藏未撤。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_status_sweep_rollback_keeps_status_audit_and_favorite() {
    let Some((content, favorites, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 status sweep 回滚测试");
        return;
    };
    let owner = format!("{tag}-owner");
    let fan = format!("{tag}-fan");
    let status = content
        .set_status(
            &owner,
            "text",
            "回滚状态",
            "",
            "friends",
            "",
            24 * 3600 * 1000,
        )
        .await
        .expect("set status");
    sqlx::query("UPDATE content.statuses SET expires_at=0 WHERE id=$1")
        .bind(&status.id)
        .execute(content.pool())
        .await
        .expect("force expired");
    let fav_id = seed_rich_object_favorite(content.pool(), &tag, &fan, "status", &status.id).await;

    let mut tx = content.pool().begin().await.expect("begin");
    let swept = PgContentStore::sweep_expired_statuses_in_tx(&mut tx, 1_700_000_000_000)
        .await
        .expect("in-tx sweep");
    assert_eq!(swept, 1);
    tx.rollback().await.expect("rollback");

    let state: String = sqlx::query_scalar("SELECT state FROM content.statuses WHERE id=$1")
        .bind(&status.id)
        .fetch_one(content.pool())
        .await
        .expect("state");
    assert_eq!(state, "active", "回滚后状态恢复 active");
    let audit_count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM content.status_audit WHERE status_id=$1")
            .bind(&status.id)
            .fetch_one(content.pool())
            .await
            .expect("audit count");
    assert_eq!(audit_count, 0, "回滚后审计不残留");
    let fav = favorites
        .get_favorite(&fan, &fav_id)
        .await
        .expect("get fav")
        .expect("fav");
    assert!(!fav.revoked, "回滚后收藏恢复未撤销");

    cleanup(&content, &favorites, &tag).await;
}

/// §9.3② PG 手动 clear_status：写 status_audit(clear/manual)，但**不**撤销对象收藏。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_clear_status_writes_audit_without_revoking_favorite() {
    let Some((content, favorites, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 clear_status 审计测试");
        return;
    };
    let owner = format!("{tag}-owner");
    let fan = format!("{tag}-fan");
    let status = content
        .set_status(
            &owner,
            "text",
            "手动清除",
            "",
            "friends",
            "",
            24 * 3600 * 1000,
        )
        .await
        .expect("set status");
    let fav_id = seed_rich_object_favorite(content.pool(), &tag, &fan, "status", &status.id).await;

    let cleared = content
        .clear_status(&owner, &status.id)
        .await
        .expect("clear");
    assert!(cleared);
    let state: String = sqlx::query_scalar("SELECT state FROM content.statuses WHERE id=$1")
        .bind(&status.id)
        .fetch_one(content.pool())
        .await
        .expect("state");
    assert_eq!(state, "cleared");
    let action: String =
        sqlx::query_scalar("SELECT action FROM content.status_audit WHERE status_id=$1")
            .bind(&status.id)
            .fetch_one(content.pool())
            .await
            .expect("audit action");
    assert_eq!(action, "clear");
    let reason: String =
        sqlx::query_scalar("SELECT reason FROM content.status_audit WHERE status_id=$1")
            .bind(&status.id)
            .fetch_one(content.pool())
            .await
            .expect("audit reason");
    assert_eq!(reason, "manual");
    let fav = favorites
        .get_favorite(&fan, &fav_id)
        .await
        .expect("get fav")
        .expect("fav");
    assert!(!fav.revoked, "手动清除不得撤销对象收藏");

    cleanup(&content, &favorites, &tag).await;
}

/// 测试用对象收藏权威端口：可注入 允许/明确不可见/仓储故障 三种裁决。
#[derive(Clone, Copy)]
enum StubAuthVerdict {
    Allow,
    Deny,
    Fail,
}
struct StubObjectAuthority {
    verdict: StubAuthVerdict,
}
#[async_trait]
impl ObjectAuthority for StubObjectAuthority {
    async fn visible(
        &self,
        _viewer: &str,
        _kind: &str,
        _source_id: &str,
    ) -> Result<bool, ContentError> {
        match self.verdict {
            StubAuthVerdict::Allow => Ok(true),
            StubAuthVerdict::Deny => Ok(false),
            StubAuthVerdict::Fail => Err(ContentError::Internal("authority db down".into())),
        }
    }
    async fn snapshot_label(&self, _kind: &str, _source_id: &str) -> Result<String, ContentError> {
        Ok("权威摘要".to_string())
    }
}

/// §9.3③ PG 对象收藏落库前授权（fail-closed）：
/// 允许→落库且快照取自权威端口；明确不可见→NotFound(404) 且不写行；
/// 权威仓储故障→Internal(500)，不得伪装成 NotFound，且不写行。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn postgres_object_favorite_authority_fail_closed() {
    let Some((content, favorites, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过对象收藏授权测试");
        return;
    };
    let fan = format!("{tag}-fan");
    let oid = format!("{tag}-obj-1");

    let allowed = favorites
        .add_object_favorite_authorized(
            &fan,
            "moment",
            &oid,
            "",
            &StubObjectAuthority {
                verdict: StubAuthVerdict::Allow,
            },
        )
        .await
        .expect("allow 裁决应落库");
    assert_eq!(allowed.source_id, oid);
    assert_eq!(
        allowed.snapshot_label, "权威摘要",
        "空客户端标签时取权威快照"
    );

    let deny = favorites
        .add_object_favorite_authorized(
            &fan,
            "moment",
            &format!("{tag}-obj-2"),
            "",
            &StubObjectAuthority {
                verdict: StubAuthVerdict::Deny,
            },
        )
        .await;
    assert!(
        matches!(deny, Err(PgFavoritesError::NotFound(_))),
        "明确不可见必须 NotFound(404)，实际: {deny:?}"
    );

    let fail = favorites
        .add_object_favorite_authorized(
            &fan,
            "moment",
            &format!("{tag}-obj-3"),
            "",
            &StubObjectAuthority {
                verdict: StubAuthVerdict::Fail,
            },
        )
        .await;
    assert!(
        matches!(fail, Err(PgFavoritesError::Internal(_))),
        "权威仓储故障必须 Internal(500)，不得伪装成 NotFound，实际: {fail:?}"
    );

    let rows = favorites
        .list_favorites(&fan, 100, 0, Some("object"))
        .await
        .expect("list object favorites");
    assert_eq!(rows.len(), 1, "仅 allow 裁决落库一条");
    assert_eq!(rows[0].source_id, oid);

    cleanup(&content, &favorites, &tag).await;
}
