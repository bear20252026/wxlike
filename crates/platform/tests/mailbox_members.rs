//! P3 步骤 5：**成员名单归信箱**。
//!
//! 扇出要回答"这条消息发给谁"。以前这个答案来自平台的 `group_members` 表，
//! 现在来自信箱的 `member_snapshot`——平台在每次成员变更时全量重置快照。
//!
//! 这些测试盯的是"变更点有没有漏同步"。漏一处，那个人就永远收不到消息，
//! 而且没有任何报错——只能靠用户投诉发现。

mod common;

use axum::http::StatusCode;
use common::{app, call, req, signup, PlatformRelExt};
use serde_json::json;
use wxlike_message::OwnerType;
use wxlike_platform::{CommunityOps, Platform};

/// 平台 + 两个用户，返回 (platform, alice, bob)。
async fn setup() -> (std::sync::Arc<Platform>, String, String) {
    let p = common::platform();
    let router = app(p.clone());
    let (alice, _) = signup(&router, "alice").await;
    let (bob, _) = signup(&router, "bob").await;
    (p, alice, bob)
}

async fn members(p: &Platform, group: &str) -> Vec<String> {
    p.message_port()
        .expect("mailbox")
        .members((OwnerType::Group, group))
        .await
        .expect("members")
}

#[tokio::test]
async fn create_group_seeds_the_mailbox_snapshot() {
    let (p, alice, bob) = setup().await;
    let g = p
        .create_group(&alice, "team", std::slice::from_ref(&bob))
        .await
        .expect("group");
    let mut got = members(&p, &g).await;
    got.sort();
    let mut want = vec![alice.clone(), bob.clone()];
    want.sort();
    assert_eq!(got, want, "建群后信箱里应有全部成员");
}

#[tokio::test]
async fn add_and_remove_keep_the_snapshot_in_sync() {
    let (p, alice, bob) = setup().await;
    let g = p.create_group(&alice, "team", &[]).await.expect("group");
    assert_eq!(members(&p, &g).await, vec![alice.clone()], "只有群主");

    p.add_members(&g, &alice, std::slice::from_ref(&bob))
        .await
        .expect("add");
    let after_add = members(&p, &g).await;
    assert!(
        after_add.contains(&bob),
        "拉人后必须出现在快照里：{after_add:?}"
    );

    p.remove_member(&g, &alice, &bob).await.expect("remove");
    let after_remove = members(&p, &g).await;
    assert!(
        !after_remove.contains(&bob),
        "踢人后必须从快照里消失：{after_remove:?}"
    );
}

#[tokio::test]
async fn leaving_removes_the_member_from_the_snapshot() {
    let (p, alice, bob) = setup().await;
    let g = p
        .create_group(&alice, "team", std::slice::from_ref(&bob))
        .await
        .expect("group");
    assert!(members(&p, &g).await.contains(&bob));

    p.leave_group(&g, &bob).await.expect("leave");
    let after_leave = members(&p, &g).await;
    assert!(
        !after_leave.contains(&bob),
        "退群后必须从快照里消失：{after_leave:?}"
    );
}

/// HTTP 请求路径（async handler）也必须刷新信箱成员快照：群建/拉人/踢人/退群
/// 与社区入群/建频道/踢人都不再在阻塞池里经 `block_on_message_port` 同步等待，
/// 而是在 handler 里直接 `.await` 快照任务；漏掉任何一步都会让扇出名单失真。
#[tokio::test]
async fn http_membership_mutations_refresh_mailbox_snapshot() {
    let p = common::platform();
    let router = app(p.clone());
    let (alice, alice_tok) = signup(&router, "alice").await;
    let (bob, bob_tok) = signup(&router, "bob").await;
    let (carol, carol_tok) = signup(&router, "carol").await;

    // ---- 群：HTTP 建群 → 拉人 → 踢人 → 退群 ----
    let (status, body) = call(
        &router,
        req(
            "POST",
            "/api/groups",
            Some(json!({"name": "team", "member_ids": [bob.clone()]})),
            Some(&alice_tok),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "create group: {body}");
    let group = body["group_id"].as_str().expect("group_id").to_string();
    let mut got = members(&p, &group).await;
    got.sort();
    let mut want = vec![alice.clone(), bob.clone()];
    want.sort();
    assert_eq!(got, want, "HTTP 建群后快照应包含群主和初始成员");

    let (status, body) = call(
        &router,
        req(
            "POST",
            &format!("/api/groups/{group}/members"),
            Some(json!({"user_ids": [carol.clone()]})),
            Some(&alice_tok),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "add members: {body}");
    assert!(
        members(&p, &group).await.contains(&carol),
        "HTTP 拉人后快照应含新成员"
    );

    let (status, body) = call(
        &router,
        req(
            "DELETE",
            &format!("/api/groups/{group}/members/{bob}"),
            None,
            Some(&alice_tok),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "remove member: {body}");
    assert!(
        !members(&p, &group).await.contains(&bob),
        "HTTP 踢人后快照应移除成员"
    );

    let (status, body) = call(
        &router,
        req(
            "POST",
            &format!("/api/groups/{group}/leave"),
            None,
            Some(&carol_tok),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "leave group: {body}");
    assert!(
        !members(&p, &group).await.contains(&carol),
        "HTTP 退群后快照应移除成员"
    );

    // ---- 社区/频道：HTTP 建社区 → 入社区 → 建频道 → 踢人 ----
    let (status, body) = call(
        &router,
        req(
            "POST",
            "/api/communities",
            Some(json!({"name": "圈", "member_limit": 5})),
            Some(&alice_tok),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create community: {body}");
    let community = body["community_id"]
        .as_str()
        .expect("community_id")
        .to_string();

    let (status, body) = call(
        &router,
        req(
            "POST",
            &format!("/api/communities/{community}/join"),
            None,
            Some(&bob_tok),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "join community: {body}");
    assert_eq!(body["state"], "joined");

    let (status, body) = call(
        &router,
        req(
            "POST",
            &format!("/api/communities/{community}/channels"),
            Some(json!({"name": "综合", "kind": "text"})),
            Some(&alice_tok),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create channel: {body}");
    let channel = body["channel_id"].as_str().expect("channel_id").to_string();
    let mut got = p
        .message_port()
        .expect("mailbox")
        .members((OwnerType::Channel, &channel))
        .await
        .expect("members");
    got.sort();
    let mut want = vec![alice.clone(), bob.clone()];
    want.sort();
    assert_eq!(got, want, "HTTP 建频道后快照应含社区成员");

    let (status, body) = call(
        &router,
        req(
            "DELETE",
            &format!("/api/communities/{community}/members/{bob}"),
            None,
            Some(&alice_tok),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::NO_CONTENT,
        "kick community member: {body}"
    );
    let got = p
        .message_port()
        .expect("mailbox")
        .members((OwnerType::Channel, &channel))
        .await
        .expect("members");
    assert_eq!(got, vec![alice], "HTTP 踢人后频道快照只保留剩余成员");

    // ---- 邀请 token 直入群 / 审批通过：两条入群路径也要刷新群快照 ----
    let (dave, dave_tok) = signup(&router, "dave").await;
    let (status, body) = call(
        &router,
        req(
            "POST",
            &format!("/api/groups/{group}/invites"),
            Some(json!({"ttl_ms": 60_000})),
            Some(&alice_tok),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "create invite: {body}");
    let invite = body["token"].as_str().expect("invite token").to_string();
    let (status, body) = call(
        &router,
        req(
            "POST",
            &format!("/api/groups/join/{invite}"),
            None,
            Some(&dave_tok),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "join by invite: {body}");
    assert_eq!(body["state"], "joined");
    assert!(
        members(&p, &group).await.contains(&dave),
        "token 直入群后快照应含新成员"
    );

    let (status, body) = call(
        &router,
        req(
            "PUT",
            &format!("/api/groups/{group}/approval"),
            Some(json!({"on": true})),
            Some(&alice_tok),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "enable approval: {body}");
    let (erin, erin_tok) = signup(&router, "erin").await;
    let (status, body) = call(
        &router,
        req(
            "POST",
            &format!("/api/groups/{group}/invites"),
            Some(json!({"ttl_ms": 60_000})),
            Some(&alice_tok),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "create invite 2: {body}");
    let invite = body["token"].as_str().expect("invite token").to_string();
    let (status, body) = call(
        &router,
        req(
            "POST",
            &format!("/api/groups/join/{invite}"),
            None,
            Some(&erin_tok),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "join request pending: {body}");
    assert_eq!(body["state"], "pending");
    assert!(
        !members(&p, &group).await.contains(&erin),
        "待审批成员不应进快照"
    );

    let (status, body) = call(
        &router,
        req(
            "POST",
            &format!("/api/groups/{group}/join-requests/{erin}/approve"),
            None,
            Some(&alice_tok),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::NO_CONTENT,
        "approve join request: {body}"
    );
    assert!(
        members(&p, &group).await.contains(&erin),
        "审批通过后快照应含新成员"
    );
}

/// 注销清理不仅删成员表行，还要把群/频道信箱的扇出成员快照一起重置：
/// 否则注销用户仍留在 `member_snapshot`，后续消息扇出/成员计数继续带着他。
#[tokio::test]
async fn account_deletion_resets_group_and_channel_mailbox_snapshots() {
    let p = common::platform();
    let router = app(p.clone());
    let (alice, alice_tok) = signup(&router, "alice").await;
    let (bob, bob_tok) = signup(&router, "bob").await;

    let (status, body) = call(
        &router,
        req(
            "POST",
            "/api/groups",
            Some(json!({"name": "team", "member_ids": [bob.clone()]})),
            Some(&alice_tok),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "create group: {body}");
    let group = body["group_id"].as_str().expect("group_id").to_string();

    let (status, body) = call(
        &router,
        req(
            "POST",
            "/api/communities",
            Some(json!({"name": "圈", "member_limit": 5})),
            Some(&alice_tok),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create community: {body}");
    let community = body["community_id"]
        .as_str()
        .expect("community_id")
        .to_string();
    let (status, body) = call(
        &router,
        req(
            "POST",
            &format!("/api/communities/{community}/join"),
            None,
            Some(&bob_tok),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "join community: {body}");
    let (status, body) = call(
        &router,
        req(
            "POST",
            &format!("/api/communities/{community}/channels"),
            Some(json!({"name": "综合", "kind": "text"})),
            Some(&alice_tok),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create channel: {body}");
    let channel = body["channel_id"].as_str().expect("channel_id").to_string();

    assert!(members(&p, &group).await.contains(&bob));
    let channel_members = p
        .message_port()
        .expect("mailbox")
        .members((OwnerType::Channel, &channel))
        .await
        .expect("channel members");
    assert!(channel_members.contains(&bob));

    common::inject_zero_funds_gate(&p);
    p.schedule_deletion(&bob).await.expect("schedule deletion");
    assert_eq!(p.run_account_jobs().await.expect("run deletion"), 1);

    assert_eq!(members(&p, &group).await, vec![alice.clone()]);
    let channel_members = p
        .message_port()
        .expect("mailbox")
        .members((OwnerType::Channel, &channel))
        .await
        .expect("channel members");
    assert_eq!(channel_members, vec![alice]);
}

/// 删除频道后，信箱里该频道的成员快照必须清空，不能保留删除前的成员名单。
#[tokio::test]
async fn deleting_channel_clears_its_mailbox_snapshot() {
    let p = common::platform();
    let router = app(p.clone());
    let (alice, alice_tok) = signup(&router, "alice").await;
    let (bob, _) = signup(&router, "bob").await;
    let community = p
        .create_community(&alice, "圈", 10)
        .await
        .expect("community");
    p.join_community(&community, &bob)
        .await
        .expect("join community");
    let channel = p
        .create_channel(&community, &alice, "综合", "text")
        .await
        .expect("channel");
    let mut before = p
        .message_port()
        .expect("mailbox")
        .members((OwnerType::Channel, &channel))
        .await
        .expect("channel members");
    before.sort();
    let mut want = vec![alice.clone(), bob.clone()];
    want.sort();
    assert_eq!(before, want);

    let (status, body) = call(
        &router,
        req(
            "DELETE",
            &format!("/api/channels/{channel}"),
            None,
            Some(&alice_tok),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "delete channel: {body}");
    let after = p
        .message_port()
        .expect("mailbox")
        .members((OwnerType::Channel, &channel))
        .await
        .expect("channel members");
    assert!(after.is_empty(), "删除频道后快照应清空：{after:?}");
}
