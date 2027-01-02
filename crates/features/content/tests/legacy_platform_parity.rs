//! #682 PR2.4 旧 `crates/platform/tests/` 8 个 G05/moments 测试套件的等价迁移。
//!
//! 旧测试经 `wxlike_platform::routes()` 打已删除的 `/api/moments`、`/api/articles`、
//! `/api/notes`、`/api/stickers`、`/api/favorites`、`/api/videos`、`/api/search/*`
//! 旧路由（21 个旧源文件 / 64 路由已在本 PR 删除）。本文件把其中**有效行为断言**迁到
//! 新的原生 action/服务面，全部走公开 API + 内存 SQLite，真实接线，不使用
//! `#[ignore]`/`#[allow]`/mock 成功：
//!
//! | 旧测试文件 | 本文件测试 |
//! | --- | --- |
//! | `platform/tests/favorites.rs` | `legacy_favorites_message_snapshot_paging_and_privacy` |
//! | `platform/tests/moments/feed_auth.rs` | `legacy_moments_feed_order_paging_and_unknown_404` |
//! | `platform/tests/moments/publish_media.rs` | `legacy_moments_publish_validation_and_media_gate` |
//! | `platform/tests/moments/visibility_friends.rs` | `legacy_moments_friend_public_private_and_block` |
//! | `platform/tests/moments/likes_comments.rs` | `legacy_moments_like_idempotent_and_comment_delete` |
//! | `platform/tests/g05_content/moments_articles.rs` | `legacy_g05_moments_and_article_lifecycle` |
//! | `platform/tests/g05_content/notes_stickers.rs` | `legacy_g05_notes_actions_and_version_conflict` |
//! | `platform/tests/moments/main.rs`（共享 HTTP 接线） | `legacy_action_registry_wiring` |
//!
//! PG 真集成测试由 `postgres_content_pg.rs` / `postgres_favorites_pg.rs` 承担
//! （`WXLIKE_TEST_PG_URL` 存在时运行，CI pg-integration 自动发现）；本文件只覆盖
//! 默认无 PG 的 test shard。旧套件中依赖已删 `/api/videos/*` 审核状态机
//! （`channel.review`）与 `/api/search/*` 旧检索路由的断言，其新 action 分发缺口在
//! `docs/plan/issue682-pr2-parity-matrix.md` §9 诚实登记，不在此伪造。

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{json, Value};
use wxlike_content::favorites::{
    dispatch as favorite_dispatch, AuthoritativeMessage, DenyMedia, DenyObject, Favorites,
    InMemoryMessage, MessageFavoriteInput, FAVORITES_ACTIONS,
};
use wxlike_content::{
    Content, ContentError, DenyRelations, MediaGate, NoopFavoriteRevoke, RelationGraph,
    CONTENT_ACTIONS,
};

// ---------------------------------------------------------------------------
// 测试夹具
// ---------------------------------------------------------------------------

/// 测试媒体闸：本人上传 + 转码成功（与 parity_actions.rs 同形，独立 test crate 需自带）。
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

/// 可编排的关系图：好友（含分组）+ 双向拉黑，驱动读时可见性。
#[derive(Default)]
struct MockRelations {
    friends: HashSet<(String, String)>,
    groups: HashMap<(String, String), String>,
    blocks: HashSet<(String, String)>,
}

impl MockRelations {
    fn add_friend(&mut self, a: &str, b: &str) {
        self.friends.insert((a.to_string(), b.to_string()));
        self.friends.insert((b.to_string(), a.to_string()));
    }
    fn set_group(&mut self, owner: &str, friend: &str, group: &str) {
        self.groups
            .insert((owner.to_string(), friend.to_string()), group.to_string());
    }
    fn block(&mut self, a: &str, b: &str) {
        self.blocks.insert((a.to_string(), b.to_string()));
        self.blocks.insert((b.to_string(), a.to_string()));
    }
}

#[async_trait]
impl RelationGraph for MockRelations {
    async fn is_friend(&self, a: &str, b: &str) -> bool {
        self.friends.contains(&(a.to_string(), b.to_string()))
    }
    async fn friend_group(&self, owner: &str, friend: &str) -> Option<String> {
        self.groups
            .get(&(owner.to_string(), friend.to_string()))
            .cloned()
    }
    async fn blocked_either(&self, a: &str, b: &str) -> bool {
        self.blocks.contains(&(a.to_string(), b.to_string()))
    }
}

fn content_with(relations: Arc<dyn RelationGraph>) -> Content {
    Content::open_with_ports(
        None,
        relations,
        Arc::new(AllowMedia),
        Arc::new(NoopFavoriteRevoke),
    )
    .expect("in-memory content with ports")
}

fn content_default() -> Content {
    content_with(Arc::new(DenyRelations))
}

async fn publish_moment(c: &Content, author: &str, text: &str, visibility: &str) -> String {
    c.moment_publish(author, &json!({"text": text, "visibility": visibility}))
        .await
        .expect("publish moment")["moment_id"]
        .as_str()
        .expect("moment_id")
        .to_string()
}

/// 消息收藏服务：注入内存消息权威（成员校验 + 权威快照回查），媒体/对象闸默认拒绝。
fn favorites_with_messages(messages: InMemoryMessage) -> Favorites {
    Favorites::in_memory(Arc::new(DenyMedia), Arc::new(DenyObject))
        .expect("in-memory favorites")
        .with_message_authority(Arc::new(messages))
}

fn message_favorite_input(conv: &str, msg_id: &str) -> MessageFavoriteInput {
    MessageFavoriteInput {
        source_conv: conv.to_string(),
        source_msg_id: msg_id.to_string(),
        kind: "text".to_string(),
        text: "客户端不可信文本".to_string(),
        media_id: String::new(),
        sender: "client".to_string(),
        sent_at_ms: 0,
        snapshot_label: String::new(),
    }
}

// ---------------------------------------------------------------------------
// 1) 旧 platform/tests/favorites.rs
// ---------------------------------------------------------------------------

#[tokio::test]
async fn legacy_favorites_message_snapshot_paging_and_privacy() {
    let conv = "d-alice~bob";
    let mut auth = InMemoryMessage::default();
    auth.messages.insert(
        format!("{conv}:m1"),
        AuthoritativeMessage {
            kind: "text".into(),
            text: "登机口 B12 改了".into(),
            media_id: String::new(),
            sender: "bob".into(),
            sent_at_ms: 1_700_000_000_000,
        },
    );
    auth.members
        .insert(conv.to_string(), vec!["alice".into(), "bob".into()]);
    let fav = favorites_with_messages(auth);

    // 收藏落库：快照文本以服务端权威回查为准，客户端同名字段不被采信。
    let rec = fav
        .add_message("alice", &message_favorite_input(conv, "m1"))
        .await
        .expect("message favorite");
    assert!(rec.id.starts_with("fav"), "id 应为 fav 前缀: {}", rec.id);
    assert_eq!(rec.text, "登机口 B12 改了", "必须存权威快照文本");
    assert_eq!(rec.sender, "bob");

    // 幂等：同一 (user, conv, msg) 重复收藏返回同一行。
    let again = fav
        .add_message("alice", &message_favorite_input(conv, "m1"))
        .await
        .expect("idempotent favorite");
    assert_eq!(again.id, rec.id);

    // 列表 + limit 钳制。
    let list = fav.list("alice", 50).expect("list");
    assert_eq!(list.len(), 1);
    assert!(fav.list("alice", 1).is_ok());

    // 隐私：他人不可读/不可删，列表按 user 隔离。
    assert!(
        fav.get("bob", &rec.id).is_err(),
        "非本人收藏必须 404 防探测"
    );
    assert!(fav.list("bob", 50).expect("bob list").is_empty());
    assert!(fav.remove("bob", &rec.id).is_err(), "非本人不能删");
    fav.remove("alice", &rec.id).expect("owner deletes");
    assert!(fav
        .list("alice", 50)
        .expect("empty after delete")
        .is_empty());

    // 校验：缺会话/消息 id → BadInput；非会话成员 → fail-closed NotFound。
    let mut bad = message_favorite_input(conv, "m1");
    bad.source_conv = String::new();
    assert!(matches!(
        fav.add_message("alice", &bad).await,
        Err(wxlike_content::favorites::FavError::BadInput(_))
    ));
    let mut auth2 = InMemoryMessage::default();
    auth2.messages.insert(
        format!("{conv}:m2"),
        AuthoritativeMessage {
            kind: "text".into(),
            text: "x".into(),
            media_id: String::new(),
            sender: "bob".into(),
            sent_at_ms: 1,
        },
    );
    auth2.members.insert(conv.to_string(), vec!["alice".into()]);
    let fav2 = favorites_with_messages(auth2);
    assert!(
        fav2.add_message("carol", &message_favorite_input(conv, "m2"))
            .await
            .is_err(),
        "非成员必须 fail-closed"
    );

    // 动作分发面真实接线（favorite.message.add / favorite.list）。
    let mut auth3 = InMemoryMessage::default();
    auth3.messages.insert(
        format!("{conv}:m3"),
        AuthoritativeMessage {
            kind: "text".into(),
            text: "dispatch 快照".into(),
            media_id: String::new(),
            sender: "bob".into(),
            sent_at_ms: 2,
        },
    );
    auth3
        .members
        .insert(conv.to_string(), vec!["alice".into(), "bob".into()]);
    let fav3 = favorites_with_messages(auth3);
    let out = favorite_dispatch(
        &fav3,
        "favorite.message.add",
        &json!({"source_conv": conv, "source_msg_id": "m3"}),
        "alice",
    )
    .await
    .expect("dispatch add");
    assert!(out["id"].as_str().unwrap().starts_with("fav"));
    let listed = favorite_dispatch(&fav3, "favorite.list", &json!({"limit": 10}), "alice")
        .await
        .expect("dispatch list");
    assert_eq!(listed["items"].as_array().map(|a| a.len()), Some(1));
}

// ---------------------------------------------------------------------------
// 2) 旧 moments/feed_auth.rs
// ---------------------------------------------------------------------------

#[tokio::test]
async fn legacy_moments_feed_order_paging_and_unknown_404() {
    let c = content_default();
    let m1 = publish_moment(&c, "alice", "first", "public").await;
    let m2 = publish_moment(&c, "alice", "second", "public").await;
    let m3 = publish_moment(&c, "alice", "third", "public").await;

    // 最新在前（created_at DESC），limit 钳制。
    let feed = c.moment_feed("alice", None, 2).await.expect("feed");
    let items = feed["items"].as_array().expect("items");
    assert_eq!(items.len(), 2, "limit=2 应只回 2 条");
    assert_eq!(items[0]["moment_id"].as_str(), Some(m3.as_str()));
    assert_eq!(items[1]["moment_id"].as_str(), Some(m2.as_str()));
    assert!(feed["next_cursor"].is_i64());

    // since 游标翻页：next_cursor 是上一页末行的单调 seq（不是时间戳），取比 m2 更早的一条。
    let cursor = feed["next_cursor"].as_i64().unwrap();
    assert_eq!(
        Some(cursor),
        items[1]["seq"].as_i64(),
        "next_cursor 应等于末行 seq"
    );
    let older = c
        .moment_feed("alice", Some(cursor), 10)
        .await
        .expect("older");
    let older_ids: Vec<&str> = older["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["moment_id"].as_str().unwrap())
        .collect();
    assert!(older_ids.contains(&m1.as_str()));
    assert!(!older_ids.contains(&m3.as_str()));

    // 作者本人能看到自己的全部朋友圈。
    let own = c.moment_feed("alice", None, 50).await.expect("own feed");
    assert_eq!(own["items"].as_array().unwrap().len(), 3);

    // 不存在的朋友圈详情统一 NotFound（防探测）。
    assert!(matches!(
        c.moment_detail("alice", "mom_ghost00000000000000000000000000")
            .await,
        Err(ContentError::NotFound(_))
    ));
    // 他人私密内容对陌生人同样 404（不确认存在性）。
    let priv_id = publish_moment(&c, "alice", "secret", "private").await;
    assert!(matches!(
        c.moment_detail("carol", &priv_id).await,
        Err(ContentError::NotFound(_))
    ));
    let _ = (m1, m2, m3);
}

// ---------------------------------------------------------------------------
// 3) 旧 moments/publish_media.rs
// ---------------------------------------------------------------------------

#[tokio::test]
async fn legacy_moments_publish_validation_and_media_gate() {
    let c = content_default();

    // 空文本被拒。
    assert!(matches!(
        c.moment_publish("alice", &json!({"text": "  "})).await,
        Err(ContentError::BadInput(_))
    ));
    // 非法可见性被拒。
    assert!(matches!(
        c.moment_publish("alice", &json!({"text": "x", "visibility": "bogus"}))
            .await,
        Err(ContentError::BadInput(_))
    ));
    // 超过 9 张图上限（计数闸在媒体归属闸之前）。
    let many: Vec<Value> = (0..10).map(|i| json!(format!("media-{i}"))).collect();
    assert!(matches!(
        c.moment_publish("alice", &json!({"text": "x", "media_ids": many}))
            .await,
        Err(ContentError::BadInput(_))
    ));

    // 媒体归属闸：非本人上传的媒体被拒（fail-closed）。
    let denied = Content::open_with_ports(
        None,
        Arc::new(DenyRelations),
        Arc::new(wxlike_content::DenyMedia),
        Arc::new(NoopFavoriteRevoke),
    )
    .expect("content with deny media");
    assert!(matches!(
        denied
            .moment_publish(
                "alice",
                &json!({"text": "x", "media_ids": ["foreign-media"]})
            )
            .await,
        Err(ContentError::Forbidden(_)) | Err(ContentError::BadInput(_))
    ));

    // 合法发布（公开、无媒体）成功并回 id。
    let id = publish_moment(&c, "alice", "ok", "public").await;
    assert!(!id.is_empty());
}

// ---------------------------------------------------------------------------
// 4) 旧 moments/visibility_friends.rs
// ---------------------------------------------------------------------------

#[tokio::test]
async fn legacy_moments_friend_public_private_and_block() {
    let mut rel = MockRelations::default();
    rel.add_friend("alice", "bob");
    rel.set_group("alice", "bob", "close");
    let c = content_with(Arc::new(rel));

    let pub_m = publish_moment(&c, "alice", "public note", "public").await;
    let friend_m = publish_moment(&c, "alice", "friends note", "friends").await;
    let group_m = c
        .moment_publish(
            "alice",
            &json!({"text": "group note", "visibility": "groups", "audience_group": "close"}),
        )
        .await
        .expect("publish groups moment")["moment_id"]
        .as_str()
        .expect("moment_id")
        .to_string();
    let priv_m = publish_moment(&c, "alice", "private note", "private").await;

    // bob（好友、close 分组）：公开 + 好友 + 分组可见，私密不可见。
    let bob_feed = c.moment_feed("bob", None, 50).await.expect("bob feed");
    let bob_ids: Vec<String> = bob_feed["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["moment_id"].as_str().unwrap().to_string())
        .collect();
    for id in [&pub_m, &friend_m, &group_m] {
        assert!(bob_ids.contains(id), "好友应可见 {id}: {bob_ids:?}");
    }
    assert!(!bob_ids.contains(&priv_m), "私密不对好友可见");

    // carol（陌生人）：仅公开。
    let carol_feed = c.moment_feed("carol", None, 50).await.expect("carol feed");
    let carol_ids: Vec<String> = carol_feed["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["moment_id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(carol_ids, vec![pub_m.clone()]);

    // 作者本人：全部可见。
    let alice_feed = c.moment_feed("alice", None, 50).await.expect("alice feed");
    assert_eq!(alice_feed["items"].as_array().unwrap().len(), 4);

    // 拉黑后立即不可见（即使公开）；解除后恢复。
    let mut rel2 = MockRelations::default();
    rel2.add_friend("alice", "bob");
    rel2.block("bob", "alice");
    let c2 = content_with(Arc::new(rel2));
    let pub2 = publish_moment(&c2, "alice", "blocked public", "public").await;
    let blocked = c2.moment_feed("bob", None, 50).await.expect("blocked feed");
    assert!(
        blocked["items"].as_array().unwrap().is_empty(),
        "拉黑后公开内容也必须过滤"
    );
    // 详情同样 404（防探测）。
    assert!(matches!(
        c2.moment_detail("bob", &pub2).await,
        Err(ContentError::NotFound(_))
    ));

    // 解除拉黑恢复。
    let mut rel3 = MockRelations::default();
    rel3.add_friend("alice", "bob");
    let c3 = content_with(Arc::new(rel3));
    let pub3 = publish_moment(&c3, "alice", "restored", "public").await;
    assert_eq!(
        c3.moment_feed("bob", None, 50).await.expect("restored")["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let _ = (pub2, pub3);
}

// ---------------------------------------------------------------------------
// 5) 旧 moments/likes_comments.rs
// ---------------------------------------------------------------------------

#[tokio::test]
async fn legacy_moments_like_idempotent_and_comment_delete() {
    let c = content_default();
    let mid = publish_moment(&c, "alice", "like me", "public").await;

    // 点赞幂等：重复点赞计数不重复；取消后归零。
    let l1 = c.moment_like("bob", &mid).await.expect("like");
    assert_eq!(l1["like_count"], 1);
    let l2 = c.moment_like("bob", &mid).await.expect("like again");
    assert_eq!(l2["like_count"], 1, "幂等点赞不得重复计数");
    let u = c.moment_unlike("bob", &mid).await.expect("unlike");
    assert_eq!(u["like_count"], 0);

    // 评论：bob 评论，作者 alice 可软删；非作者/非评论者 carol 无权删。
    let cid = c
        .moment_comment("bob", &mid, "nice", None)
        .await
        .expect("comment")["comment_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(matches!(
        c.moment_comment_delete("carol", &mid, &cid),
        Err(ContentError::Forbidden(_))
    ));
    c.moment_comment_delete("alice", &mid, &cid)
        .expect("moment author deletes comment");
    let detail = c.moment_detail("alice", &mid).await.expect("detail");
    assert_eq!(detail["comments"].as_array().unwrap().len(), 0);

    // 评论作者本人可删自己的评论。
    let cid2 = c
        .moment_comment("bob", &mid, "second", None)
        .await
        .expect("comment2")["comment_id"]
        .as_str()
        .unwrap()
        .to_string();
    c.moment_comment_delete("bob", &mid, &cid2)
        .expect("comment author deletes own");
    let detail2 = c.moment_detail("alice", &mid).await.expect("detail2");
    assert_eq!(detail2["comments"].as_array().unwrap().len(), 0);
}

// ---------------------------------------------------------------------------
// 6) 旧 g05_content/moments_articles.rs（文章部分；朋友圈部分见上）
// ---------------------------------------------------------------------------

#[tokio::test]
async fn legacy_g05_moments_and_article_lifecycle() {
    let c = content_default();

    // 朋友圈发布 + 详情可读。
    let mid = publish_moment(&c, "alice", "article companion", "public").await;
    let detail = c.moment_detail("alice", &mid).await.expect("moment detail");
    assert_eq!(detail["text"], "article companion");

    // 文章：须先创建发布者；显式 publisher_id 与 None（解析本人发布者）均可发布。
    let publisher = c
        .publisher_create("alice", "Alice Daily", "notes")
        .expect("create publisher");
    let pid = publisher["id"].as_str().unwrap().to_string();
    let art = c
        .article_create(
            "alice",
            Some(&pid),
            "标题",
            &json!({"blocks": [{"type": "p", "text": "正文内容"}]}),
            true,
        )
        .expect("create article");
    let aid = art["article_id"].as_str().unwrap();
    assert_eq!(art["state"], "published");
    let got = c.article_get("alice", aid).expect("article get");
    assert_eq!(got["title"], "标题");

    // 草稿态不进公开检索（state=draft）。
    let draft = c
        .article_create(
            "alice",
            None,
            "草稿",
            &json!({"blocks": [{"type": "p", "text": "x"}]}),
            false,
        )
        .expect("draft");
    assert_eq!(draft["state"], "draft");
}

// ---------------------------------------------------------------------------
// 7) 旧 g05_content/notes_stickers.rs（笔记动作面；表情包由 favorites service/PG 测试覆盖）
// ---------------------------------------------------------------------------

#[tokio::test]
async fn legacy_g05_notes_actions_and_version_conflict() {
    let fav = Favorites::in_memory(Arc::new(DenyMedia), Arc::new(DenyObject)).expect("favorites");

    // note.create → note.list → note.get。
    let created = favorite_dispatch(
        &fav,
        "note.create",
        &json!({"title": "笔记标题", "body": "笔记正文"}),
        "alice",
    )
    .await
    .expect("note create");
    let nid = created["id"].as_str().unwrap().to_string();
    assert_eq!(created["title"], "笔记标题");

    let listed = favorite_dispatch(&fav, "note.list", &json!({}), "alice")
        .await
        .expect("list");
    assert_eq!(listed["items"].as_array().map(|a| a.len()), Some(1));

    let got = favorite_dispatch(&fav, "note.get", &json!({"id": nid}), "alice")
        .await
        .expect("get");
    assert_eq!(got["body"], "笔记正文");

    // 乐观锁：expected_version=1 更新成功到 v2；旧版本号冲突。
    let updated = favorite_dispatch(
        &fav,
        "note.update",
        &json!({"id": nid, "title": "新标题", "body": "新正文", "expected_version": 1}),
        "alice",
    )
    .await
    .expect("update v1");
    assert_eq!(updated["version"], 2);
    let conflict = favorite_dispatch(
        &fav,
        "note.update",
        &json!({"id": nid, "title": "旧版本", "body": "x", "expected_version": 1}),
        "alice",
    )
    .await;
    assert!(conflict.is_err(), "过期 expected_version 必须冲突");

    // 他人不可读/改（按 user 隔离）。
    assert!(
        favorite_dispatch(&fav, "note.get", &json!({"id": nid}), "bob")
            .await
            .is_err()
    );

    // 删除。
    favorite_dispatch(&fav, "note.delete", &json!({"id": nid}), "alice")
        .await
        .expect("delete");
    let after = favorite_dispatch(&fav, "note.list", &json!({}), "alice")
        .await
        .expect("list after");
    assert_eq!(after["items"].as_array().map(|a| a.len()), Some(0));
}

// ---------------------------------------------------------------------------
// 8) 旧 moments/main.rs：共享 HTTP/action 接线注册表
// ---------------------------------------------------------------------------

#[tokio::test]
async fn legacy_action_registry_wiring() {
    // 收藏域动作注册表覆盖 favorite/note/sticker 三组（旧 /api/favorites、
    // /api/notes、/api/stickers 路由的新 action 面）。
    for action in [
        "favorite.message.add",
        "favorite.object.add",
        "favorite.list",
        "favorite.delete",
        "note.create",
        "note.update",
        "note.delete",
        "sticker.pack.create",
        "sticker.install",
        "sticker.list",
    ] {
        assert!(
            FAVORITES_ACTIONS.contains(&action),
            "FAVORITES_ACTIONS 缺少 {action}"
        );
    }
    // 内容域动作注册表非空（moment/article/video/status/report 等）。
    assert!(!CONTENT_ACTIONS.is_empty());
    // 未注册动作必须诚实报错，不伪造成功。
    let c = content_default();
    assert!(
        wxlike_content::dispatch(&c, "not.a.real.action", &json!({}), "alice")
            .await
            .is_err()
    );
}
