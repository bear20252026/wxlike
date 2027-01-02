//! 原生 PostgreSQL content/favorites **action 业务分发**真实集成测试（issue #682 PR2.5 切片 D / §9.3④）。
//!
//! 仅在 `WXLIKE_TEST_PG_URL` 存在时执行（pg-integration job 注入并已应用 migrations/0001）；
//! 缺失时开头 return 跳过，不计 ignored。测试函数统一 `postgres_` 前缀，由
//! `ci/jobs/build/pg_platform_tests.sh` 的 PG-CONTENT-TESTS 段按 `postgres_content_*.rs` 自动发现。
//!
//! 覆盖：
//! * 表驱动：`CONTENT_ACTIONS` 全部 50 个 + `FAVORITES_ACTIONS` 全部 25 个在 PG dispatch
//!   match 中都有**真实分支**（空参调用不得返回 `NotImplemented`/501；参数校验失败 400 也算真实分支）；
//! * 朋友圈发布→列表→点赞→删除（作者）CRUD 与私密内容对陌生人 404；
//! * 对象收藏 PG 落库前授权：公开放行、私密拒绝 404、装配缺失 fail-closed 500（§9.3③）；
//! * 消息收藏权威：仓储故障 500、查无 404、权威快照放行（§9.3⑥）；
//! * 笔记乐观锁冲突 409 / 正确版本更新成功；
//! * 表情包建包→安装→列表→发送→卸载。
//!
//! 注：删除同事务撤权、status sweep 成功/回滚、clear_status 审计、视频评论复合游标等
//! 仓储级语义已在 `postgres_content_pg.rs` 覆盖（本文件不重复）。

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use serde_json::{json, Value};
use wxlike_content::favorites::pg_dispatch::PgFavoritesDispatcher;
use wxlike_content::favorites::{
    AuthoritativeMessage, FavError, MediaAuthority, MessageAuthority, MessageAuthorityError,
    PgFavoritesStore,
};
use wxlike_content::pg_dispatch::PgContentDispatcher;
use wxlike_content::{ContentError, ContentReportPort, MediaGate, PgContentStore, RelationGraph};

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
    format!("pgdisp-{}-{nanos}", std::process::id())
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

/// 清理本测试 tag 写入的行（best-effort：失败显式 eprintln，不静默吞错）。
async fn cleanup(content: &PgContentStore, tag: &str) {
    let pool = content.pool();
    let like = format!("{tag}%");
    let statements = [
        "DELETE FROM content.moment_likes WHERE moment_id IN (SELECT id FROM content.moments WHERE author_id LIKE $1)",
        "DELETE FROM content.moment_comments WHERE moment_id IN (SELECT id FROM content.moments WHERE author_id LIKE $1)",
        "DELETE FROM content.moments WHERE author_id LIKE $1",
        "DELETE FROM content.moment_drafts WHERE author_id LIKE $1",
        "DELETE FROM content.notifications WHERE user_id LIKE $1",
        "DELETE FROM content.content_index WHERE author_id LIKE $1",
        "DELETE FROM content.content_media_refs WHERE owner_id LIKE $1",
        "DELETE FROM content.article_reactions WHERE article_id IN (SELECT id FROM content.articles WHERE author_id LIKE $1)",
        "DELETE FROM content.article_reads WHERE article_id IN (SELECT id FROM content.articles WHERE author_id LIKE $1)",
        "DELETE FROM content.article_versions WHERE article_id IN (SELECT id FROM content.articles WHERE author_id LIKE $1)",
        "DELETE FROM content.articles WHERE author_id LIKE $1",
        "DELETE FROM content.publisher_follows WHERE publisher_id IN (SELECT id FROM content.publishers WHERE owner_id LIKE $1)",
        "DELETE FROM content.publisher_read_cursors WHERE publisher_id IN (SELECT id FROM content.publishers WHERE owner_id LIKE $1)",
        "DELETE FROM content.publishers WHERE owner_id LIKE $1",
        "DELETE FROM content.video_likes WHERE video_id IN (SELECT id FROM content.video_posts WHERE author_id LIKE $1)",
        "DELETE FROM content.video_comments WHERE video_id IN (SELECT id FROM content.video_posts WHERE author_id LIKE $1)",
        "DELETE FROM content.video_follows WHERE creator_id IN (SELECT id FROM content.video_posts WHERE author_id LIKE $1) OR user_id LIKE $1",
        "DELETE FROM content.video_posts WHERE author_id LIKE $1",
        "DELETE FROM content.status_reactions WHERE status_id IN (SELECT id FROM content.statuses WHERE owner_id LIKE $1)",
        "DELETE FROM content.status_audit WHERE owner_id LIKE $1",
        "DELETE FROM content.status_background_drafts WHERE owner_id LIKE $1",
        "DELETE FROM content.statuses WHERE owner_id LIKE $1",
        "DELETE FROM favorites.user_stickers WHERE user_id LIKE $1",
        "DELETE FROM favorites.stickers WHERE pack_id IN (SELECT id FROM favorites.sticker_packs WHERE creator_id LIKE $1)",
        "DELETE FROM favorites.sticker_packs WHERE creator_id LIKE $1",
        "DELETE FROM favorites.note_versions WHERE user_id LIKE $1",
        "DELETE FROM favorites.notes WHERE user_id LIKE $1",
        "DELETE FROM favorites.favorites WHERE user_id LIKE $1",
    ];
    for sql in statements {
        if let Err(e) = sqlx::query(sql).bind(&like).execute(pool).await {
            eprintln!("cleanup [{tag}] failed for `{sql}`: {e}");
        }
    }
}

// ---------------------------------------------------------------------------
// 测试桩端口
// ---------------------------------------------------------------------------

/// 全放行关系图（公开内容/作者本人可见；拉黑永不触发）。
struct AllowRelations;
#[async_trait]
impl RelationGraph for AllowRelations {
    async fn is_friend(&self, _a: &str, _b: &str) -> bool {
        true
    }
    async fn friend_group(&self, _owner: &str, _friend: &str) -> Option<String> {
        None
    }
    async fn blocked_either(&self, _a: &str, _b: &str) -> bool {
        false
    }
}

/// 非好友关系图（用于私密内容对陌生人拒绝；未拉黑）。
struct DenyRelations;
#[async_trait]
impl RelationGraph for DenyRelations {
    async fn is_friend(&self, _a: &str, _b: &str) -> bool {
        false
    }
    async fn friend_group(&self, _owner: &str, _friend: &str) -> Option<String> {
        None
    }
    async fn blocked_either(&self, _a: &str, _b: &str) -> bool {
        false
    }
}

/// 定向拉黑关系图：`blocked_viewer` 与 `blocked_author` 任一方向互查均返回 true，
/// 其余关系放行（用于 B1/B3 拉黑负向测试）。
struct BlockRelations {
    blocked_viewer: String,
    blocked_author: String,
}
#[async_trait]
impl RelationGraph for BlockRelations {
    async fn is_friend(&self, _a: &str, _b: &str) -> bool {
        false
    }
    async fn friend_group(&self, _a: &str, _b: &str) -> Option<String> {
        None
    }
    async fn blocked_either(&self, a: &str, b: &str) -> bool {
        (a == self.blocked_viewer && b == self.blocked_author)
            || (a == self.blocked_author && b == self.blocked_viewer)
    }
}

struct AllowMedia;
#[async_trait]
impl MediaGate for AllowMedia {
    async fn owns_uploaded(&self, _user: &str, _media_id: &str) -> bool {
        true
    }
    async fn transcode_succeeded(&self, _media_id: &str) -> bool {
        true
    }
    async fn image_owned(&self, _user: &str, _media_id: &str) -> bool {
        true
    }
}

struct NoopReports;
#[async_trait]
impl ContentReportPort for NoopReports {
    async fn create_report(
        &self,
        _reporter: &str,
        _target_kind: &str,
        _target_id: &str,
        _reason: &str,
        _detail: &str,
    ) -> Result<Value, ContentError> {
        Ok(json!({ "ticket_id": "pgdisp-ticket", "state": "open" }))
    }
}

#[derive(Clone, Copy)]
enum MsgMode {
    Visible,
    Missing,
    Fail,
}

struct StubMessages {
    mode: MsgMode,
}
#[async_trait]
impl MessageAuthority for StubMessages {
    async fn authoritative_message(
        &self,
        _viewer: &str,
        _conv: &str,
        _msg_id: &str,
    ) -> Result<Option<AuthoritativeMessage>, MessageAuthorityError> {
        match self.mode {
            MsgMode::Visible => Ok(Some(AuthoritativeMessage {
                kind: "text".into(),
                text: "权威正文".into(),
                media_id: String::new(),
                sender: "sender-1".into(),
                sent_at_ms: 1_700_000_000_000,
            })),
            MsgMode::Missing => Ok(None),
            MsgMode::Fail => Err(MessageAuthorityError::Storage("message db down".into())),
        }
    }
}

struct AllowFavMedia;
#[async_trait]
impl MediaAuthority for AllowFavMedia {
    async fn owns_image(&self, _user: &str, _media_id: &str) -> bool {
        true
    }
    async fn image_size_bytes(&self, _media_id: &str) -> Option<u64> {
        Some(1024)
    }
}

fn content_dispatcher(
    content: &PgContentStore,
    relations: Arc<dyn RelationGraph>,
) -> PgContentDispatcher {
    PgContentDispatcher::new(
        content.clone(),
        relations,
        Arc::new(AllowMedia),
        Arc::new(NoopReports),
    )
}

fn favorites_dispatcher(
    favorites: &PgFavoritesStore,
    content: Option<&PgContentStore>,
    relations: Arc<dyn RelationGraph>,
    messages: MsgMode,
) -> PgFavoritesDispatcher {
    PgFavoritesDispatcher::new(
        favorites.clone(),
        Arc::new(StubMessages { mode: messages }),
        Arc::new(AllowFavMedia),
        content.cloned(),
        relations,
    )
}

// ---------------------------------------------------------------------------
// 测试
// ---------------------------------------------------------------------------

#[tokio::test]
async fn postgres_all_registered_actions_have_real_pg_arms() {
    let Some((content, favorites, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 PG dispatch 全 action 表驱动测试");
        return;
    };
    let viewer = tag.clone();
    let cdisp = content_dispatcher(&content, Arc::new(AllowRelations));
    let fdisp = favorites_dispatcher(
        &favorites,
        Some(&content),
        Arc::new(DenyRelations),
        MsgMode::Visible,
    );

    // content 50 个动作：空参调用要么成功、要么参数/业务错误，但绝不能是“未注册/501”。
    // 唯一登记例外：`channel.review` 与 SQLite `http.rs` 一致为诚实 501（审核状态机/admin gate
    // 未接线，契约 registry 标记 stubbed），此处锁定它仍是明确的 NotImplemented 而非静默成功。
    for action in wxlike_content::CONTENT_ACTIONS {
        let action = *action;
        match cdisp.dispatch(action, &json!({}), &viewer).await {
            Ok(_) => {
                assert_ne!(action, "channel.review", "channel.review 不得伪造成功");
            }
            Err(ContentError::NotImplemented(msg)) if action == "channel.review" => {
                assert!(
                    msg.contains("channel.review"),
                    "channel.review 应为诚实 501 说明: {msg}"
                );
            }
            Err(ContentError::NotImplemented(msg)) => {
                panic!("content action {action} 在 PG dispatch 中无真实分支: {msg}");
            }
            Err(_) => {}
        }
    }
    // favorites 25 个动作同理。
    for action in wxlike_content::favorites::FAVORITES_ACTIONS {
        match fdisp.dispatch(action, &json!({}), &viewer).await {
            Ok(_) => {}
            Err(FavError::NotImplemented(msg)) => {
                panic!("favorites action {action} 在 PG dispatch 中无真实分支: {msg}");
            }
            Err(_) => {}
        }
    }
    cleanup(&content, &tag).await;
}

#[tokio::test]
async fn postgres_content_moment_crud_and_private_visibility() {
    let Some((content, _favorites, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 moment CRUD");
        return;
    };
    let owner = tag.clone();
    let stranger = format!("stranger-{tag}");
    let disp = content_dispatcher(&content, Arc::new(AllowRelations));

    let published = disp
        .dispatch(
            "moment.publish",
            &json!({ "text": "PG dispatch hello", "visibility": "public" }),
            &owner,
        )
        .await
        .expect("moment.publish");
    let mid = published["id"].as_str().expect("moment id").to_string();

    let feed = disp
        .dispatch("moment.feed", &json!({ "limit": 50 }), &owner)
        .await
        .expect("moment.feed");
    assert!(
        feed["items"]
            .as_array()
            .expect("items array")
            .iter()
            .any(|m| m["id"] == mid),
        "发布后应出现在 feed"
    );

    let liked = disp
        .dispatch("moment.like", &json!({ "moment_id": mid }), &owner)
        .await
        .expect("moment.like");
    assert_eq!(liked["liked"], true);

    let deleted = disp
        .dispatch("moment.delete", &json!({ "moment_id": mid }), &owner)
        .await
        .expect("moment.delete");
    assert_eq!(deleted["deleted"], true);

    let detail = disp
        .dispatch("moment.detail", &json!({ "moment_id": mid }), &owner)
        .await;
    assert!(
        matches!(detail, Err(ContentError::NotFound(_))),
        "删除后详情必须 404"
    );

    // 私密朋友圈对陌生人不可见（404 防探测）。
    let priv_pub = disp
        .dispatch(
            "moment.publish",
            &json!({ "text": "secret", "visibility": "private" }),
            &owner,
        )
        .await
        .expect("private publish");
    let pid = priv_pub["id"].as_str().expect("private id");
    let denied = disp
        .dispatch("moment.detail", &json!({ "moment_id": pid }), &stranger)
        .await;
    assert!(
        matches!(denied, Err(ContentError::NotFound(_))),
        "私密内容对陌生人必须 404"
    );

    cleanup(&content, &tag).await;
}

#[tokio::test]
async fn postgres_favorite_object_add_allow_deny_and_missing_gate_500() {
    let Some((content, favorites, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过对象收藏授权");
        return;
    };
    let owner = tag.clone();
    let stranger = format!("stranger-{tag}");
    let cdisp = content_dispatcher(&content, Arc::new(AllowRelations));
    let fdisp = favorites_dispatcher(
        &favorites,
        Some(&content),
        Arc::new(DenyRelations),
        MsgMode::Visible,
    );

    // 公开朋友圈：放行并幂等落库。
    let pub_m = cdisp
        .dispatch(
            "moment.publish",
            &json!({ "text": "public moment", "visibility": "public" }),
            &owner,
        )
        .await
        .expect("publish public");
    let mid = pub_m["id"].as_str().expect("mid");
    let rec = fdisp
        .dispatch(
            "favorite.object.add",
            &json!({ "kind": "moment", "id": mid }),
            &owner,
        )
        .await
        .expect("公开对象收藏应放行");
    assert!(rec["id"].as_str().is_some(), "返回收藏记录");

    // 私密朋友圈 + 非好友陌生人：明确不可见 → 404（不是 500）。
    let priv_m = cdisp
        .dispatch(
            "moment.publish",
            &json!({ "text": "private moment", "visibility": "private" }),
            &owner,
        )
        .await
        .expect("publish private");
    let pid = priv_m["id"].as_str().expect("pid");
    let denied = fdisp
        .dispatch(
            "favorite.object.add",
            &json!({ "kind": "moment", "id": pid }),
            &stranger,
        )
        .await
        .expect_err("私密对象必须拒绝");
    assert_eq!(denied.status(), 404, "明确不可见必须 404 防探测");

    // 装配缺失（pg_content=None）：fail-closed 500，绝不放行/伪装成功。
    let no_gate = favorites_dispatcher(&favorites, None, Arc::new(DenyRelations), MsgMode::Visible);
    let broken = no_gate
        .dispatch(
            "favorite.object.add",
            &json!({ "kind": "moment", "id": mid }),
            &owner,
        )
        .await
        .expect_err("缺少内容仓储必须 fail-closed");
    assert_eq!(broken.status(), 500, "装配/存储故障必须 500");

    cleanup(&content, &tag).await;
}

#[tokio::test]
async fn postgres_favorite_message_authority_failure_500_missing_404_ok() {
    let Some((content, favorites, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过消息收藏权威");
        return;
    };
    let viewer = tag.clone();

    let fail_disp = favorites_dispatcher(
        &favorites,
        Some(&content),
        Arc::new(DenyRelations),
        MsgMode::Fail,
    );
    let fail = fail_disp
        .dispatch(
            "favorite.message.add",
            &json!({ "source_conv": "c1", "source_msg_id": "m1" }),
            &viewer,
        )
        .await
        .expect_err("权威仓储故障必须上抛");
    assert_eq!(fail.status(), 500, "权威故障不得折叠成 404");

    let missing_disp = favorites_dispatcher(
        &favorites,
        Some(&content),
        Arc::new(DenyRelations),
        MsgMode::Missing,
    );
    let missing = missing_disp
        .dispatch(
            "favorite.message.add",
            &json!({ "source_conv": "c1", "source_msg_id": "m2" }),
            &viewer,
        )
        .await
        .expect_err("查无消息必须 404");
    assert_eq!(missing.status(), 404);

    let ok_disp = favorites_dispatcher(
        &favorites,
        Some(&content),
        Arc::new(DenyRelations),
        MsgMode::Visible,
    );
    let rec = ok_disp
        .dispatch(
            "favorite.message.add",
            &json!({ "source_conv": "c1", "source_msg_id": "m3" }),
            &viewer,
        )
        .await
        .expect("权威快照放行后应落库");
    assert!(rec["id"].as_str().is_some());

    cleanup(&content, &tag).await;
}

#[tokio::test]
async fn postgres_note_optimistic_lock_conflict_and_update() {
    let Some((content, favorites, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过笔记乐观锁");
        return;
    };
    let viewer = tag.clone();
    let disp = favorites_dispatcher(
        &favorites,
        Some(&content),
        Arc::new(DenyRelations),
        MsgMode::Visible,
    );

    let note = disp
        .dispatch(
            "note.create",
            &json!({ "title": "t", "body": "b" }),
            &viewer,
        )
        .await
        .expect("note.create");
    let nid = note["id"].as_str().expect("note id").to_string();
    let version = note["version"].as_i64().expect("version");

    let conflict = disp
        .dispatch(
            "note.update",
            &json!({ "id": nid, "expected_version": version - 1, "title": "x", "body": "y" }),
            &viewer,
        )
        .await
        .expect_err("过期版本必须冲突");
    assert_eq!(conflict.status(), 409, "乐观锁冲突必须 409");

    let updated = disp
        .dispatch(
            "note.update",
            &json!({ "id": nid, "expected_version": version, "title": "t2", "body": "b2" }),
            &viewer,
        )
        .await
        .expect("正确版本应更新");
    assert_eq!(updated["version"].as_i64(), Some(version + 1));

    // 显式 note.update 必须在同一事务写一条新版本快照（CAS 成功后才写版本）。
    let version_rows = sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM favorites.note_versions WHERE note_id=$1 AND version=$2",
    )
    .bind(&nid)
    .bind(version + 1)
    .fetch_one(favorites.pool())
    .await
    .unwrap_or(0);
    assert_eq!(version_rows, 1, "note.update 应同事务写版本快照");

    cleanup(&content, &tag).await;
}

#[tokio::test]
async fn postgres_sticker_pack_install_list_send_uninstall() {
    let Some((content, favorites, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过表情包流程");
        return;
    };
    let viewer = tag.clone();
    let disp = favorites_dispatcher(
        &favorites,
        Some(&content),
        Arc::new(DenyRelations),
        MsgMode::Visible,
    );

    let pack = disp
        .dispatch(
            "sticker.pack.create",
            &json!({
                "name": "pg-pack",
                "license": "cc0-1.0",
                "visibility": "public",
                "stickers": [{ "media_id": "m1", "name": "s1" }]
            }),
            &viewer,
        )
        .await
        .expect("sticker.pack.create");
    let pid = pack["id"].as_str().expect("pack id").to_string();

    let installed = disp
        .dispatch("sticker.install", &json!({ "pack_id": pid }), &viewer)
        .await
        .expect("sticker.install");
    assert_eq!(installed["added"], 1);

    let list = disp
        .dispatch("sticker.list", &json!({}), &viewer)
        .await
        .expect("sticker.list");
    let stickers = list["stickers"].as_array().expect("stickers array");
    assert!(stickers.iter().any(|s| s["sticker_id"].as_str().is_some()));
    let sid = stickers[0]["sticker_id"]
        .as_str()
        .expect("sticker id")
        .to_string();

    let sent = disp
        .dispatch("sticker.send", &json!({ "sticker_id": sid }), &viewer)
        .await
        .expect("sticker.send");
    assert_eq!(sent["sent"], true);

    let uninstalled = disp
        .dispatch("sticker.uninstall", &json!({ "pack_id": pid }), &viewer)
        .await
        .expect("sticker.uninstall");
    assert_eq!(uninstalled["uninstalled"], true);

    cleanup(&content, &tag).await;
}

/// 统计某视频的点赞行（测试直查，验证负向动作零写入）。
async fn count_video_likes(content: &PgContentStore, video_id: &str, user_id: &str) -> i64 {
    sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM content.video_likes WHERE video_id=$1 AND user_id=$2",
    )
    .bind(video_id)
    .bind(user_id)
    .fetch_one(content.pool())
    .await
    .unwrap_or(0)
}

/// 统计某视频的评论行总数。
async fn count_video_comments(content: &PgContentStore, video_id: &str) -> i64 {
    sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM content.video_comments WHERE video_id=$1")
        .bind(video_id)
        .fetch_one(content.pool())
        .await
        .unwrap_or(0)
}

/// B1+B3：channel.comments 读越权闸 + channel 写/播放侧可见性闸（真 PG 负向测试）。
///
/// 覆盖：陌生人/拉黑/作者本人对草稿视频的 comments 列表一律 404 且零评论行；
/// 被拉黑者对已发布视频的 play/like/unlike/comment/follow 一律 404，且无 like/comment
/// 行、计数不变；play 过闸后对齐 SQLite 诚实 501（绝不向无权者泄漏 play_url）。
#[tokio::test]
async fn postgres_channel_video_visibility_gate_negative() {
    let Some((content, _favorites, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 channel 可见性负向测试");
        return;
    };
    let owner = tag.clone();
    let stranger = format!("stranger-{tag}");
    let blocked = format!("blocked-{tag}");

    // 一条已发布视频（含敏感 play_url）+ 一条草稿视频（直接 SQL 造 state='draft'）。
    let pub_vid = content
        .publish_video(
            &owner,
            &format!("{tag}-m-pub"),
            "公开视频",
            "http://secret-play-url.example/never-leak",
            1234,
        )
        .await
        .expect("seed published video");
    let draft_id = format!("vid-draft-{tag}");
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    sqlx::query(
        "INSERT INTO content.video_posts \
         (id,author_id,media_id,caption,state,play_url,duration_ms,like_count,comment_count,created_at,published_at) \
         VALUES ($1,$2,$3,'草稿视频','draft','http://draft-play.example',0,0,0,$4,$4)",
    )
    .bind(&draft_id)
    .bind(&owner)
    .bind(format!("{tag}-m-draft"))
    .bind(now_ms)
    .execute(content.pool())
    .await
    .expect("seed draft video");

    let allow = content_dispatcher(&content, Arc::new(AllowRelations));
    let block = content_dispatcher(
        &content,
        Arc::new(BlockRelations {
            blocked_viewer: blocked.clone(),
            blocked_author: owner.clone(),
        }),
    );

    // ---- B1：comments 列表读越权 ----
    // 陌生人对草稿：404（草稿不公开，防探测）。
    let r = allow
        .dispatch(
            "channel.comments",
            &json!({ "video_id": draft_id }),
            &stranger,
        )
        .await
        .expect_err("陌生人不得列出草稿视频评论");
    assert_eq!(r.status(), 404);
    // 被拉黑者对已发布视频：404（关系闸）。
    let r = block
        .dispatch(
            "channel.comments",
            &json!({ "video_id": pub_vid.id }),
            &blocked,
        )
        .await
        .expect_err("被拉黑者不得列出评论");
    assert_eq!(r.status(), 404);
    // 作者本人对自己的草稿：同样 404（SQLite assert_video_visible 无 owner 草稿豁免）。
    let r = allow
        .dispatch("channel.comments", &json!({ "video_id": draft_id }), &owner)
        .await
        .expect_err("作者本人对草稿评论列表也必须 404");
    assert_eq!(r.status(), 404);
    assert_eq!(
        count_video_comments(&content, &draft_id).await,
        0,
        "草稿视频不得有任何评论行"
    );
    assert_eq!(
        count_video_comments(&content, &pub_vid.id).await,
        0,
        "被拉黑访问不得触发评论查询/写入"
    );

    // 正向对照：陌生人/作者对已发布视频 comments 正常返回空列表（闸不误伤公开内容）。
    let ok = allow
        .dispatch(
            "channel.comments",
            &json!({ "video_id": pub_vid.id, "limit": 20 }),
            &stranger,
        )
        .await
        .expect("公开视频评论列表应对陌生人开放");
    assert!(ok["items"].as_array().is_some());
    let ok_owner = allow
        .dispatch(
            "channel.comments",
            &json!({ "video_id": pub_vid.id }),
            &owner,
        )
        .await
        .expect("作者对已发布视频评论列表应开放");
    assert!(ok_owner["items"].as_array().is_some());

    // ---- B3：写/播放侧闸门（被拉黑者对已发布视频）----
    let play = block
        .dispatch("channel.play", &json!({ "video_id": pub_vid.id }), &blocked)
        .await
        .expect_err("被拉黑者播放必须 404");
    assert_eq!(play.status(), 404, "播放闸必须先于 501/200");
    let like = block
        .dispatch("channel.like", &json!({ "video_id": pub_vid.id }), &blocked)
        .await
        .expect_err("被拉黑者点赞必须 404");
    assert_eq!(like.status(), 404);
    let unlike = block
        .dispatch(
            "channel.unlike",
            &json!({ "video_id": pub_vid.id }),
            &blocked,
        )
        .await
        .expect_err("被拉黑者取消赞必须 404");
    assert_eq!(unlike.status(), 404);
    let comment = block
        .dispatch(
            "channel.comment",
            &json!({ "video_id": pub_vid.id, "text": "拉黑者评论" }),
            &blocked,
        )
        .await
        .expect_err("被拉黑者评论必须 404");
    assert_eq!(comment.status(), 404);
    let follow = block
        .dispatch("channel.follow", &json!({ "creator_id": owner }), &blocked)
        .await
        .expect_err("被拉黑者关注创作者必须 404");
    assert_eq!(follow.status(), 404);

    // 零写入 + 计数不变。
    assert_eq!(
        count_video_likes(&content, &pub_vid.id, &blocked).await,
        0,
        "被拉黑点赞不得落库"
    );
    assert_eq!(
        count_video_comments(&content, &pub_vid.id).await,
        0,
        "被拉黑评论不得落库"
    );
    let fresh = content
        .get_video(&pub_vid.id)
        .await
        .expect("get_video")
        .expect("video exists");
    assert_eq!(fresh.like_count, 0, "被拉黑点赞不得改变 like_count");
    assert_eq!(fresh.comment_count, 0, "被拉黑评论不得改变 comment_count");

    // ---- B3：草稿视频写/播放侧（陌生人）----
    for action in [
        "channel.play",
        "channel.like",
        "channel.unlike",
        "channel.comment",
    ] {
        let params = if action == "channel.comment" {
            json!({ "video_id": draft_id, "text": "草稿评论" })
        } else {
            json!({ "video_id": draft_id })
        };
        let err = allow
            .dispatch(action, &params, &stranger)
            .await
            .expect_err(&format!("{action} 对草稿必须拒绝"));
        assert_eq!(err.status(), 404, "{action} 对草稿必须 404");
    }
    assert_eq!(
        count_video_likes(&content, &draft_id, &stranger).await,
        0,
        "草稿点赞不得落库"
    );
    assert_eq!(
        count_video_comments(&content, &draft_id).await,
        0,
        "草稿评论不得落库"
    );

    // 正向对照：作者播放已发布视频过闸后对齐 SQLite 诚实 501（不返回 play_url）。
    let play_owner = allow
        .dispatch("channel.play", &json!({ "video_id": pub_vid.id }), &owner)
        .await
        .expect_err("播放器未接入应诚实 501");
    assert!(
        matches!(play_owner, ContentError::NotImplemented(_)),
        "过可见性闸后应为 501，实际 {play_owner:?}"
    );
    // 作者点赞已发布视频成功（闸门不误伤正常写）。
    let liked = allow
        .dispatch("channel.like", &json!({ "video_id": pub_vid.id }), &owner)
        .await
        .expect("作者点赞公开视频应成功");
    assert_eq!(liked["liked"], true);

    cleanup(&content, &tag).await;
}

/// B2：official.publisher.articles 草稿 IDOR 修复（真 PG 负向测试）。
///
/// 非属主传 `state=draft` 只能看到 published（他人草稿不泄漏）；属主可见自己的草稿；
/// 草稿文章对非作者 article.get/read/react 一律 404。
#[tokio::test]
async fn postgres_official_publisher_articles_draft_idor() {
    let Some((content, _favorites, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过公众号草稿 IDOR 测试");
        return;
    };
    let owner = tag.clone();
    let stranger = format!("stranger-{tag}");

    let publisher = content
        .create_publisher(&owner, &format!("{tag}-pub"), "")
        .await
        .expect("seed publisher");
    let draft = content
        .create_article(&publisher.id, &owner, "草稿标题", "{}", "<p>draft</p>")
        .await
        .expect("seed draft article");
    let published = content
        .create_article(&publisher.id, &owner, "已发标题", "{}", "<p>pub</p>")
        .await
        .expect("seed second article");
    content
        .publish_article(&published.id, &publisher.id)
        .await
        .expect("publish article");

    let disp = content_dispatcher(&content, Arc::new(AllowRelations));

    // 非属主显式 state=draft：只见 published，绝不见他人草稿。
    let r = disp
        .dispatch(
            "official.publisher.articles",
            &json!({ "publisher_id": publisher.id, "state": "draft" }),
            &stranger,
        )
        .await
        .expect("非属主查询不应报错");
    let ids: Vec<String> = r["items"]
        .as_array()
        .expect("items array")
        .iter()
        .map(|a| a["id"].as_str().expect("article id").to_string())
        .collect();
    assert!(
        ids.contains(&published.id),
        "非属主 state=draft 仍应看到已发布文章，实际 {ids:?}"
    );
    assert!(
        !ids.contains(&draft.id),
        "非属主不得看到他人草稿，实际 {ids:?}"
    );

    // 非属主不带 state：同样只有 published。
    let r = disp
        .dispatch(
            "official.publisher.articles",
            &json!({ "publisher_id": publisher.id }),
            &stranger,
        )
        .await
        .expect("非属主列表");
    let ids: Vec<String> = r["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|a| a["id"].as_str().unwrap().to_string())
        .collect();
    assert!(ids.contains(&published.id));
    assert!(!ids.contains(&draft.id));

    // 属主 state=draft：可见自己的草稿。
    let r = disp
        .dispatch(
            "official.publisher.articles",
            &json!({ "publisher_id": publisher.id, "state": "draft" }),
            &owner,
        )
        .await
        .expect("属主查草稿");
    let ids: Vec<String> = r["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|a| a["id"].as_str().unwrap().to_string())
        .collect();
    assert!(
        ids.contains(&draft.id),
        "属主必须可见自己的草稿，实际 {ids:?}"
    );

    // 属主不带 state：草稿与已发布都可见。
    let r = disp
        .dispatch(
            "official.publisher.articles",
            &json!({ "publisher_id": publisher.id }),
            &owner,
        )
        .await
        .expect("属主全量列表");
    let ids: Vec<String> = r["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|a| a["id"].as_str().unwrap().to_string())
        .collect();
    assert!(ids.contains(&draft.id) && ids.contains(&published.id));

    // 草稿文章对非作者的 get/read/react 均 404（NON-BLOCKING #6 可见性收口）。
    let get = disp
        .dispatch(
            "official.article.get",
            &json!({ "article_id": draft.id }),
            &stranger,
        )
        .await
        .expect_err("非作者读草稿必须 404");
    assert_eq!(get.status(), 404);
    let read = disp
        .dispatch(
            "official.article.read",
            &json!({ "article_id": draft.id }),
            &stranger,
        )
        .await
        .expect_err("非作者读草稿(mark read)必须 404");
    assert_eq!(read.status(), 404);
    let react = disp
        .dispatch(
            "official.article.react",
            &json!({ "article_id": draft.id, "kind": "wow" }),
            &stranger,
        )
        .await
        .expect_err("非作者对草稿反应必须 404");
    assert_eq!(react.status(), 404);

    cleanup(&content, &tag).await;
}

/// NON-BLOCKING #2：favorite.reorder PG 单事务 + 未知 id 404 整体回滚。
#[tokio::test]
async fn postgres_favorite_reorder_batch_atomic_rollback() {
    let Some((content, favorites, tag)) = connect().await else {
        eprintln!("WXLIKE_TEST_PG_URL 未设置，跳过 favorite.reorder 事务测试");
        return;
    };
    let owner = tag.clone();
    let cdisp = content_dispatcher(&content, Arc::new(AllowRelations));
    let fdisp = favorites_dispatcher(
        &favorites,
        Some(&content),
        Arc::new(AllowRelations),
        MsgMode::Visible,
    );

    let mut fav_ids = Vec::new();
    for i in 0..2 {
        let m = cdisp
            .dispatch(
                "moment.publish",
                &json!({ "text": format!("reorder-m{i}"), "visibility": "public" }),
                &owner,
            )
            .await
            .expect("publish moment");
        let mid = m["id"].as_str().expect("mid");
        let rec = fdisp
            .dispatch(
                "favorite.object.add",
                &json!({ "kind": "moment", "id": mid }),
                &owner,
            )
            .await
            .expect("favorite add");
        fav_ids.push(rec["id"].as_str().expect("fav id").to_string());
    }

    // 合法重排 [f2, f1]：f2→sort 0，f1→sort 1。
    let ok = fdisp
        .dispatch(
            "favorite.reorder",
            &json!({ "ids": [&fav_ids[1], &fav_ids[0]] }),
            &owner,
        )
        .await
        .expect("合法重排应成功");
    assert_eq!(ok["reordered"], 2);

    // 坏 id 批次：第一条先 UPDATE，第二条未知 → NotFound，事务整体回滚。
    let bad = fdisp
        .dispatch(
            "favorite.reorder",
            &json!({ "ids": [&fav_ids[0], "missing-id-xyz"] }),
            &owner,
        )
        .await
        .expect_err("未知 id 必须 404");
    assert_eq!(bad.status(), 404);

    let sort_of = |id: String| {
        let pool = favorites.pool().clone();
        let owner = owner.clone();
        async move {
            sqlx::query_scalar::<_, i64>(
                "SELECT sort_order FROM favorites.favorites WHERE id=$1 AND user_id=$2",
            )
            .bind(id)
            .bind(&owner)
            .fetch_one(&pool)
            .await
            .expect("sort_order")
        }
    };
    // 回滚后 f1 保持上一次已提交的 sort=1，f2 保持 0（坏批次的部分 UPDATE 被撤销）。
    assert_eq!(sort_of(fav_ids[0].clone()).await, 1);
    assert_eq!(sort_of(fav_ids[1].clone()).await, 0);

    cleanup(&content, &tag).await;
}
