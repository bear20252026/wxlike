//! P3 支柱 C（合同 §3.4）：社区 / 频道四类型 / 话题 + Zone C（C1–C4）。
//!
//! Schema 形状借用 TangSengDaoDaoServer（Apache-2.0）的群/成员表；频道时间线
//! 直接压在 P3-1 读扩散信箱上（owner=Channel），**话题回复绝不占频道主时间
//! 线**（不变式 3 的推论，专测钉住）。
//!
//! Zone C 的四个验收点各有专测：迁移幂等（C1）、角色 × 消息类型闸门与代撤
//! （C2）、静音只影响推送不影响读（C3）、社区级话题汇总与角色端点（C4）。

// 根文件位于 tests/communities/main.rs；由 crates/platform/tests/communities.rs 机械拆分（只搬代码，未改断言）。
// 共享 use 与夹具保留在本入口，子模块经 `use super::*;` 引用；外部共享模块用 #[path] 指回。

#[path = "../common/mod.rs"]
mod common;

use axum::http::StatusCode;

use common::{app, call, platform, req, signup, Recorder};

use serde_json::json;

use std::sync::Arc;

use wxlike_core::MsgBody;

use wxlike_platform::CommunityOps;

use wxlike_platform::{AuditTrail, Platform, PlatformState};

/// 建社区并让 owner 拉一个成员；返回内层 app/platform —— tokens 只对它们有效。
#[allow(clippy::type_complexity)]
async fn community_with_member() -> (String, String, String, String, PlatformState, axum::Router) {
    let p = platform();
    let app = app(p.clone());
    let (_owner, owner_tok) = signup(&app, "owner").await;
    let (member, member_tok) = signup(&app, "member").await;
    let (st, body) = call(
        &app,
        req(
            "POST",
            "/api/communities",
            Some(json!({"name": "万人社区"})),
            Some(&owner_tok),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{body}");
    let community = body["community_id"].as_str().unwrap().to_string();
    let (st, body) = call(
        &app,
        req(
            "POST",
            &format!("/api/communities/{community}/join"),
            None,
            Some(&member_tok),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(body["state"], "joined");
    (community, owner_tok, member_tok, member, p, app)
}

/// alice 群主 + bob/carol 普通成员 + 一个 text 频道 + 一个 announce 频道。
struct Ctx {
    p: PlatformState,
    app: axum::Router,
    community: String,
    text: String,
    announce: String,
    alice: (String, String),
    bob: (String, String),
    carol: (String, String),
    /// 不在社区里的外人
    stranger: (String, String),
}

async fn ctx() -> Ctx {
    let p = platform();
    let app = app(p.clone());
    let alice = signup(&app, "alice").await;
    let bob = signup(&app, "bob").await;
    let carol = signup(&app, "carol").await;
    let stranger = signup(&app, "stranger").await;
    let community = p
        .create_community(&alice.0, "Zone C 社区", 100)
        .await
        .unwrap();
    p.join_community(&community, &bob.0).await.unwrap();
    p.join_community(&community, &carol.0).await.unwrap();
    let text = p
        .create_channel(&community, &alice.0, "综合", "text")
        .await
        .unwrap();
    let announce = p
        .create_channel(&community, &alice.0, "公告", "announce")
        .await
        .unwrap();
    Ctx {
        p,
        app,
        community,
        text,
        announce,
        alice,
        bob,
        carol,
        stranger,
    }
}

/// 频道发一条消息，返回 `(状态, msg_id, seq)`。
async fn post(
    c: &Ctx,
    channel: &str,
    who: &str,
    text: &str,
    kind: Option<&str>,
) -> (StatusCode, String, u64) {
    let body = match kind {
        Some(k) => json!({"text": text, "kind": k}),
        None => json!({"text": text}),
    };
    let (st, resp) = call(
        &c.app,
        req(
            "POST",
            &format!("/api/channels/{channel}/messages"),
            Some(body),
            Some(who),
        ),
    )
    .await;
    let msg_id = resp["msg_id"].as_str().unwrap_or_default().to_string();
    let seq = resp["seq"].as_u64().unwrap_or_default();
    (st, msg_id, seq)
}

async fn recall(c: &Ctx, channel: &str, who: &str, msg_id: &str) -> StatusCode {
    let (st, _) = call(
        &c.app,
        req(
            "POST",
            &format!("/api/channels/{channel}/messages/recall"),
            Some(json!({"msg_id": msg_id})),
            Some(who),
        ),
    )
    .await;
    st
}

mod audit;
mod channels_threads;
mod create_membership;
mod zone_c_roles;
