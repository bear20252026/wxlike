//! status_scopes：由 g05_content.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。

use super::*;

// ---------------------------------------------------------------------------
// G05-06 状态
// ---------------------------------------------------------------------------

#[tokio::test]
async fn statuses_audience_background_expiry_and_reactions() {
    let (st, app, media) = scene().await;
    let (alice, at) = signup(&app, "alice").await;
    let (bob, bt) = signup(&app, "bob").await;
    let (_carol, ct) = signup(&app, "carol").await;
    befriend(&app, &at, &bob, &bt).await;

    let bg = media_id(11);
    let foreign_bg = media_id(12);
    media.register_id(&bg, &alice, "image/png");
    media.register_id(&foreign_bg, "somebody-else", "image/png");

    // 背景草稿：坏媒体被拒，已有草稿保留
    ok(
        &app,
        req(
            "POST",
            "/api/statuses/background",
            Some(json!({"media_id": bg})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(
        call(
            &app,
            req(
                "POST",
                "/api/statuses/background",
                Some(json!({"media_id": foreign_bg})),
                Some(&at)
            )
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let draft = ok(
        &app,
        req("GET", "/api/statuses/background", None, Some(&at)),
    )
    .await;
    assert_eq!(draft["background"]["media_id"], bg);

    let status = ok(
        &app,
        req(
            "POST",
            "/api/statuses",
            Some(json!({
                "kind": "text", "text": "out for coffee",
                "background_media_id": bg, "audience": "friends"
            })),
            Some(&at),
        ),
    )
    .await;
    let sid = status["id"].as_str().unwrap();
    assert_eq!(status["background_media_id"], bg);
    // 用了草稿就清掉草稿
    let draft = ok(
        &app,
        req("GET", "/api/statuses/background", None, Some(&at)),
    )
    .await;
    assert!(draft["background"].is_null());

    let bob_view = ok(&app, req("GET", "/api/statuses", None, Some(&bt))).await;
    assert_eq!(bob_view["items"].as_array().unwrap().len(), 1);
    assert_eq!(
        call(
            &app,
            req("GET", &format!("/api/statuses/{sid}"), None, Some(&ct))
        )
        .await
        .0,
        StatusCode::NOT_FOUND,
        "non-friend cannot see"
    );

    // 心形唯一
    let r1 = ok(
        &app,
        req(
            "POST",
            &format!("/api/statuses/{sid}/react"),
            None,
            Some(&bt),
        ),
    )
    .await;
    let r2 = ok(
        &app,
        req(
            "POST",
            &format!("/api/statuses/{sid}/react"),
            None,
            Some(&bt),
        ),
    )
    .await;
    assert_eq!(r1["count"], 1);
    assert_eq!(r2["active"], false);
    assert_eq!(r2["count"], 0);

    // 拉黑后立即不可见
    ok(
        &app,
        req("PUT", &format!("/api/blocks/{alice}"), None, Some(&bt)),
    )
    .await;
    let blocked = ok(&app, req("GET", "/api/statuses", None, Some(&bt))).await;
    assert!(blocked["items"].as_array().unwrap().is_empty());
    ok(
        &app,
        req("DELETE", &format!("/api/blocks/{alice}"), None, Some(&bt)),
    )
    .await;

    // 服务端到期：把 expires_at 拨到过去，sweep 清可见性并留审计
    st.db()
        .acquire()
        .execute(
            "UPDATE statuses SET expires_at = 0 WHERE id = ?1",
            params![sid],
        )
        .await
        .unwrap();
    assert_eq!(st.sweep_expired_statuses().await.unwrap(), 1);
    let gone = ok(&app, req("GET", "/api/statuses", None, Some(&bt))).await;
    assert!(gone["items"].as_array().unwrap().is_empty());
    assert_eq!(
        call(
            &app,
            req("GET", &format!("/api/statuses/{sid}"), None, Some(&at))
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let audited: i64 = st
        .db()
        .acquire()
        .query_row(
            "SELECT COUNT(*) FROM audit_log WHERE action = 'status_expire' AND target = ?1",
            params![sid],
            |r| r.get(0),
        )
        .await
        .unwrap();
    assert_eq!(audited, 1);

    // 清除也是原子的
    let second = ok(
        &app,
        req(
            "POST",
            "/api/statuses",
            Some(json!({"kind": "text", "text": "second"})),
            Some(&at),
        ),
    )
    .await;
    let sid2 = second["id"].as_str().unwrap();
    ok(
        &app,
        req("DELETE", &format!("/api/statuses/{sid2}"), None, Some(&at)),
    )
    .await;
    assert_eq!(
        call(
            &app,
            req("GET", &format!("/api/statuses/{sid2}"), None, Some(&bt))
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
}

// ---------------------------------------------------------------------------
// #636 P2：`GET /api/statuses` 改为单条聚合查询后的等价性回归。
// 直接落库造数以精确控制 rowid 顺序 / 时间戳 / 清除位；HTTP 只负责注册与好友。
// ---------------------------------------------------------------------------

async fn seed_status(
    st: &PlatformState,
    id: &str,
    owner: &str,
    audience: &str,
    text: &str,
    updated_at: i64,
    expires_at: i64,
    cleared_at: Option<i64>,
) {
    st.db()
        .acquire()
        .execute(
            "INSERT INTO statuses(id, owner, kind, text, media_id, background_media_id,
                                  audience, version, created_at, updated_at, expires_at, cleared_at)
             VALUES(?1, ?2, 'text', ?3, '', '', ?4, 1, ?5, ?6, ?7, ?8)",
            params![id, owner, text, audience, updated_at, updated_at, expires_at, cleared_at],
        )
        .await
        .unwrap();
}

async fn seed_status_reaction(st: &PlatformState, status_id: &str, user_id: &str, now: i64) {
    st.db()
        .acquire()
        .execute(
            "INSERT INTO status_reactions(status_id, user_id, created_at) VALUES(?1, ?2, ?3)",
            params![status_id, user_id, now],
        )
        .await
        .unwrap();
}

fn feed_ids(body: &serde_json::Value) -> Vec<String> {
    body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn statuses_feed_batch_keeps_latest_per_owner_reactions_and_order() {
    let (st, app, _media) = scene().await;
    let (alice, at) = signup(&app, "alice").await;
    let (bob, bt) = signup(&app, "bob").await;
    befriend(&app, &at, &bob, &bt).await;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let future = now + 86_400_000;

    // alice 两条活跃状态：旧 rowid 先插、新 rowid 后插；feed 每人只留最新一条。
    seed_status(
        &st,
        "a000000000000001",
        &alice,
        "friends",
        "alice-old",
        now - 7_000,
        future,
        None,
    )
    .await;
    seed_status(
        &st,
        "a000000000000002",
        &alice,
        "friends",
        "alice-new",
        now - 1_000,
        future,
        None,
    )
    .await;
    seed_status(
        &st,
        "b000000000000001",
        &bob,
        "friends",
        "bob-own",
        now - 4_000,
        future,
        None,
    )
    .await;
    seed_status_reaction(&st, "a000000000000002", &bob, now).await;

    let alice_feed = ok(&app, req("GET", "/api/statuses", None, Some(&at))).await;
    assert_eq!(
        feed_ids(&alice_feed),
        vec![
            "a000000000000002".to_string(),
            "b000000000000001".to_string()
        ],
        "alice sees own latest + friend bob, updated_at DESC"
    );
    let a_new = &alice_feed["items"][0];
    assert_eq!(a_new["owner"], alice);
    assert_eq!(a_new["owner_name"], "alice");
    assert_eq!(a_new["audience"], "friends");
    assert_eq!(a_new["reactions"], 1);
    assert_eq!(a_new["my_reaction"], false, "alice did not react");
    assert!(a_new["seconds_left"].as_i64().unwrap() > 0);

    let bob_feed = ok(&app, req("GET", "/api/statuses", None, Some(&bt))).await;
    assert_eq!(
        feed_ids(&bob_feed),
        vec![
            "a000000000000002".to_string(),
            "b000000000000001".to_string()
        ]
    );
    let a_new_bob = bob_feed["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == "a000000000000002")
        .unwrap();
    assert_eq!(a_new_bob["reactions"], 1);
    assert_eq!(a_new_bob["my_reaction"], true, "bob reacted");
    let b_own = bob_feed["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == "b000000000000001")
        .unwrap();
    assert_eq!(b_own["my_reaction"], false);

    // 批量投影与单条详情（status_row 口径）逐字段一致，证明聚合查询没有改投影。
    for item in bob_feed["items"].as_array().unwrap() {
        let id = item["id"].as_str().unwrap();
        let detail = ok(
            &app,
            req("GET", &format!("/api/statuses/{id}"), None, Some(&bt)),
        )
        .await;
        for key in [
            "id",
            "owner",
            "owner_name",
            "kind",
            "text",
            "audience",
            "version",
            "reactions",
            "my_reaction",
            "expires_at",
        ] {
            assert_eq!(item[key], detail[key], "field {key} mismatch for {id}");
        }
    }
}

#[tokio::test]
async fn statuses_feed_batch_preserves_visibility_block_audience_expiry_clear() {
    let (st, app, _media) = scene().await;
    let (alice, at) = signup(&app, "alice").await;
    let (bob, bt) = signup(&app, "bob").await;
    let (_carol, ct) = signup(&app, "carol").await;
    let (dave, dt) = signup(&app, "dave").await;
    let (erin, et) = signup(&app, "erin").await;
    befriend(&app, &at, &bob, &bt).await;
    befriend(&app, &bt, &dave, &dt).await;
    befriend(&app, &bt, &erin, &et).await;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let future = now + 86_400_000;

    // bob 的好友：alice(friends)、dave(public)、erin(private)。
    seed_status(
        &st,
        "s-alice",
        &alice,
        "friends",
        "alice-f",
        now - 1_000,
        future,
        None,
    )
    .await;
    seed_status(
        &st,
        "s-dave",
        &dave,
        "public",
        "dave-pub",
        now - 2_000,
        future,
        None,
    )
    .await;
    seed_status(
        &st,
        "s-erin",
        &erin,
        "private",
        "erin-priv",
        now - 3_000,
        future,
        None,
    )
    .await;
    // dave 的过期 / 已清除行是 inactive，不参与"每人最新一条"，也不得出现在 feed。
    seed_status(
        &st,
        "s-dave-exp",
        &dave,
        "friends",
        "dave-exp",
        now - 4_000,
        now - 1,
        None,
    )
    .await;
    seed_status(
        &st,
        "s-dave-cleared",
        &dave,
        "friends",
        "dave-cleared",
        now - 5_000,
        future,
        Some(now - 100),
    )
    .await;

    // bob：好友的 friends/public 可见，private 与过期/清除不可见。
    let bob_feed = ok(&app, req("GET", "/api/statuses", None, Some(&bt))).await;
    assert_eq!(
        feed_ids(&bob_feed),
        vec!["s-alice".to_string(), "s-dave".to_string()],
        "friends + public friend only; private/expired/cleared excluded"
    );

    // 非好友 carol 的列表为空：feed 是"好友 + 自己"，public 非好友也不进列表
    // （单条详情的 public 可见性是另一条路径，不在本 feed 口径内）。
    let carol_feed = ok(&app, req("GET", "/api/statuses", None, Some(&ct))).await;
    assert!(feed_ids(&carol_feed).is_empty());

    // 作者本人无视 audience：erin 能看到自己的 private。
    let erin_feed = ok(&app, req("GET", "/api/statuses", None, Some(&et))).await;
    assert_eq!(feed_ids(&erin_feed), vec!["s-erin".to_string()]);

    // alice 与 dave/erin 非好友，只看到自己。
    let alice_feed = ok(&app, req("GET", "/api/statuses", None, Some(&at))).await;
    assert_eq!(feed_ids(&alice_feed), vec!["s-alice".to_string()]);

    // bob 单向拉黑 alice：alice 立即从 bob feed 消失，dave 仍在。
    ok(
        &app,
        req("PUT", &format!("/api/blocks/{alice}"), None, Some(&bt)),
    )
    .await;
    let bob_blocked = ok(&app, req("GET", "/api/statuses", None, Some(&bt))).await;
    assert_eq!(feed_ids(&bob_blocked), vec!["s-dave".to_string()]);
    ok(
        &app,
        req("DELETE", &format!("/api/blocks/{alice}"), None, Some(&bt)),
    )
    .await;

    // 反向拉黑：dave 拉黑 bob，bob feed 中 dave 消失（双向 NOT EXISTS 都要拦）。
    ok(
        &app,
        req("PUT", &format!("/api/blocks/{bob}"), None, Some(&dt)),
    )
    .await;
    let bob_reverse = ok(&app, req("GET", "/api/statuses", None, Some(&bt))).await;
    assert_eq!(feed_ids(&bob_reverse), vec!["s-alice".to_string()]);
    ok(
        &app,
        req("DELETE", &format!("/api/blocks/{bob}"), None, Some(&dt)),
    )
    .await;

    // 解除后恢复。
    let bob_restored = ok(&app, req("GET", "/api/statuses", None, Some(&bt))).await;
    assert_eq!(
        feed_ids(&bob_restored),
        vec!["s-alice".to_string(), "s-dave".to_string()]
    );
}
