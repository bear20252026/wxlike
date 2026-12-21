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
        "DELETE FROM content.video_follows WHERE video_id IN (SELECT id FROM content.video_posts WHERE author_id LIKE $1)",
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
impl RelationGraph for AllowRelations {
    fn is_friend(&self, _a: &str, _b: &str) -> bool {
        true
    }
    fn friend_group(&self, _owner: &str, _friend: &str) -> Option<String> {
        None
    }
    fn blocked_either(&self, _a: &str, _b: &str) -> bool {
        false
    }
}

/// 非好友关系图（用于私密内容对陌生人拒绝；未拉黑）。
struct DenyRelations;
impl RelationGraph for DenyRelations {
    fn is_friend(&self, _a: &str, _b: &str) -> bool {
        false
    }
    fn friend_group(&self, _owner: &str, _friend: &str) -> Option<String> {
        None
    }
    fn blocked_either(&self, _a: &str, _b: &str) -> bool {
        false
    }
}

struct AllowMedia;
impl MediaGate for AllowMedia {
    fn owns_uploaded(&self, _user: &str, _media_id: &str) -> bool {
        true
    }
    fn transcode_succeeded(&self, _media_id: &str) -> bool {
        true
    }
    fn image_owned(&self, _user: &str, _media_id: &str) -> bool {
        true
    }
}

struct NoopReports;
impl ContentReportPort for NoopReports {
    fn create_report(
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
impl MessageAuthority for StubMessages {
    fn authoritative_message(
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
impl MediaAuthority for AllowFavMedia {
    fn owns_image(&self, _user: &str, _media_id: &str) -> bool {
        true
    }
    fn image_size_bytes(&self, _media_id: &str) -> Option<u64> {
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
    for action in wxlike_content::CONTENT_ACTIONS {
        match cdisp.dispatch(action, &json!({}), &viewer).await {
            Ok(_) => {}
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
    assert!(stickers.iter().any(|s| s["id"].as_str().is_some()));
    let sid = stickers[0]["id"].as_str().expect("sticker id").to_string();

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
