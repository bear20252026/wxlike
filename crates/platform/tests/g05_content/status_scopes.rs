//! status_scopes：由 g05_content.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。

use super::*;

// ---------------------------------------------------------------------------
// G05-06 状态
// ---------------------------------------------------------------------------

#[tokio::test]
async fn statuses_audience_background_expiry_and_reactions() {
    let (st, app) = scene().await;
    let (alice, at) = signup(&app, "alice").await;
    let (bob, bt) = signup(&app, "bob").await;
    let (_carol, ct) = signup(&app, "carol").await;
    befriend(&app, &at, &bob, &bt).await;

    let bg = media_id(11);
    let foreign_bg = media_id(12);
    seed_media(&st, &bg, &alice, "image/png", 1_024);
    seed_media(&st, &foreign_bg, "somebody-else", "image/png", 1_024);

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
        .lock()
        .expect("db lock")
        .execute(
            "UPDATE statuses SET expires_at = 0 WHERE id = ?1",
            params![sid],
        )
        .unwrap();
    assert_eq!(st.sweep_expired_statuses().unwrap(), 1);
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
        .lock()
        .expect("db lock")
        .query_row(
            "SELECT COUNT(*) FROM audit_log WHERE action = 'status_expire' AND target = ?1",
            params![sid],
            |r| r.get(0),
        )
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
// G05 本轮新增端点：/api/search/scopes、/api/moments/album、
// /api/videos/{id}/review（鉴权、可见性同形、状态机）
// ---------------------------------------------------------------------------

#[tokio::test]
async fn scopes_album_and_admin_review_endpoints() {
    let opts = PlatformOptions {
        session_ttl_ms: 60_000,
        pbkdf2_rounds: 1_000,
        video_callback_token: Some("video-token".into()),
        admin_token: Some("s3cret".into()),
        ..Default::default()
    };
    let st = Platform::in_memory_with(opts).unwrap().shared();
    let app = Platform::router(st.clone());
    let (alice, at) = signup(&app, "alice").await;
    let (bob, bt) = signup(&app, "bob").await;
    let (_carol, ct) = signup(&app, "carol").await;
    befriend(&app, &at, &bob, &bt).await;
    st.db()
        .lock()
        .expect("db lock")
        .execute(
            "UPDATE friends SET friend_group = 'close' WHERE user_id = ?1 AND friend_id = ?2",
            params![alice, bob],
        )
        .unwrap();

    // ---- GET /api/search/scopes：Authed 先行，未登录 401 ----
    assert_eq!(
        call(&app, req("GET", "/api/search/scopes", None, None))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let scopes = ok(&app, req("GET", "/api/search/scopes", None, Some(&at))).await;
    let kinds: Vec<&str> = scopes["scopes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| k.as_str().unwrap())
        .collect();
    assert_eq!(kinds, vec!["moment", "article", "video", "status"]);
    assert!(scopes["max_page"].is_number());

    // ---- GET /api/moments/album：可见性判定全在服务端 SQL ----
    assert_eq!(
        call(
            &app,
            req("GET", "/api/moments/album?user_id=alice", None, None)
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    let pub_m = ok(
        &app,
        req(
            "POST",
            "/api/moments",
            Some(json!({"text": "album public note", "visibility": "public"})),
            Some(&at),
        ),
    )
    .await;
    let pub_id = pub_m["moment_id"].as_str().unwrap().to_string();
    ok(
        &app,
        req(
            "POST",
            "/api/moments",
            Some(json!({"text": "album private note", "visibility": "private"})),
            Some(&at),
        ),
    )
    .await;
    let grp_m = ok(
        &app,
        req(
            "POST",
            "/api/moments",
            Some(json!({
                "text": "album group note",
                "visibility": "groups",
                "audience_group": "close"
            })),
            Some(&at),
        ),
    )
    .await;
    let grp_id = grp_m["moment_id"].as_str().unwrap().to_string();

    let album_url = format!("/api/moments/album?user_id={alice}");
    // 分组好友看得到 groups+public、看不到 private；非好友整页为空（同"无内容"）
    let bob_album = ok(&app, req("GET", &album_url, None, Some(&bt))).await;
    let bob_ids: Vec<&str> = bob_album["moments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["moment_id"].as_str().unwrap())
        .collect();
    assert!(bob_ids.contains(&grp_id.as_str()) && bob_ids.contains(&pub_id.as_str()));
    assert_eq!(bob_ids.len(), 2, "{bob_ids:?}");
    let carol_album = ok(&app, req("GET", &album_url, None, Some(&ct))).await;
    assert!(
        carol_album["moments"].as_array().unwrap().is_empty(),
        "非好友不应看到任何相册项"
    );
    // 作者本人：三连全量 + 游标分页（seq 降序，grp 最新）
    let own = ok(&app, req("GET", &album_url, None, Some(&at))).await;
    assert_eq!(own["moments"].as_array().unwrap().len(), 3);
    let page = ok(
        &app,
        req("GET", &format!("{album_url}&limit=1"), None, Some(&at)),
    )
    .await;
    assert_eq!(page["moments"].as_array().unwrap().len(), 1);
    assert_eq!(page["moments"][0]["moment_id"], grp_m["moment_id"]);
    assert_eq!(page["has_more"], true);
    let next_cursor = page["next_cursor"].as_i64().unwrap();
    let older = ok(
        &app,
        req(
            "GET",
            &format!("{album_url}&limit=1&since={next_cursor}"),
            None,
            Some(&at),
        ),
    )
    .await;
    assert_ne!(
        older["moments"][0]["moment_id"],
        page["moments"][0]["moment_id"]
    );

    // 拉黑与"不存在的用户"同形：都是空页，响应体逐字段一致（防枚举）
    ok(
        &app,
        req("PUT", &format!("/api/blocks/{alice}"), None, Some(&bt)),
    )
    .await;
    let blocked = ok(&app, req("GET", &album_url, None, Some(&bt))).await;
    let ghost = ok(
        &app,
        req(
            "GET",
            "/api/moments/album?user_id=ghostuser000000",
            None,
            Some(&bt),
        ),
    )
    .await;
    assert!(blocked["moments"].as_array().unwrap().is_empty());
    assert_eq!(blocked, ghost);
    ok(
        &app,
        req("DELETE", &format!("/api/blocks/{alice}"), None, Some(&bt)),
    )
    .await;

    // ---- POST /api/videos/{id}/review：AdminAuth 先行，pending 才可审 ----
    let vid = media_id(77);
    seed_media(&st, &vid, &bob, "application/octet-stream", 1_024);
    let mut cb = req(
        "POST",
        "/api/video/callback",
        Some(json!({
            "job_id": vid,
            "state": "succeeded",
            "attempts": 1,
            "result": {
                "video_id": vid,
                "playlist_url": format!("/api/video/{vid}/playlist.m3u8"),
                "play_url": format!("/api/video/{vid}/play.mp4"),
                "thumb_url": format!("/api/video/{vid}/thumb.png"),
                "duration_ms": 1_200,
                "width": 640,
                "height": 360,
                "renditions": []
            }
        })),
        None,
    );
    cb.headers_mut()
        .insert("x-wxlike-video-token", "video-token".parse().unwrap());
    assert_eq!(call(&app, cb).await.0, StatusCode::OK);

    // 软违规词 + 默认先审后发 → pending：不进 feed、不进检索
    let pending = ok(
        &app,
        req(
            "POST",
            "/api/videos",
            Some(json!({"media_id": vid, "caption": "加我微信 g05revterm"})),
            Some(&bt),
        ),
    )
    .await;
    let v_id = pending["id"].as_str().unwrap().to_string();
    assert_eq!(pending["state"], "pending");
    let feed = ok(
        &app,
        req("GET", "/api/videos/feed?mode=hot", None, Some(&ct)),
    )
    .await;
    assert!(feed["items"].as_array().unwrap().is_empty());
    let hits = ok(
        &app,
        req("GET", "/api/search/content?q=g05revterm", None, Some(&ct)),
    )
    .await;
    assert!(hits["items"].as_array().unwrap().is_empty());

    let review_url = format!("/api/videos/{v_id}/review");
    let admin_review = |action: serde_json::Value, token: Option<&str>, want_actor: bool| {
        let mut r = req(
            "POST",
            &review_url,
            Some(json!({"action": action})),
            Some(&ct), // 用户令牌不替代管理令牌：两路都要过 AdminAuth
        );
        if let Some(t) = token {
            r.headers_mut().insert("x-admin-token", t.parse().unwrap());
        }
        if want_actor {
            r.headers_mut()
                .insert("x-admin-actor", "ops-1".parse().unwrap());
        }
        call(&app, r)
    };
    // 缺令牌 / 错令牌：403，且先于 body 校验（不会 422）
    assert_eq!(
        admin_review(json!("publish"), None, false).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        admin_review(json!("publish"), Some("wrong"), false).await.0,
        StatusCode::FORBIDDEN
    );

    // 放行后进入 feed 与检索
    let done = admin_review(json!("publish"), Some("s3cret"), true).await;
    assert_eq!(done.0, StatusCode::OK, "{:?}", done.1);
    assert_eq!(done.1["state"], "published");
    assert_eq!(done.1["id"], v_id.clone());
    assert_eq!(done.1["author"], bob);
    let feed = ok(
        &app,
        req("GET", "/api/videos/feed?mode=hot", None, Some(&ct)),
    )
    .await;
    assert_eq!(feed["items"].as_array().unwrap().len(), 1);
    let hits = ok(
        &app,
        req("GET", "/api/search/content?q=g05revterm", None, Some(&ct)),
    )
    .await;
    assert_eq!(hits["items"].as_array().unwrap().len(), 1);

    // 再审一次（此时是 published）与不存在的 id 同形：都是 404
    let again = admin_review(json!("publish"), Some("s3cret"), false).await;
    let ghost_vid = {
        let mut r = req(
            "POST",
            "/api/videos/ghostvideo000000/review",
            Some(json!({"action": "publish"})),
            Some(&ct),
        );
        r.headers_mut()
            .insert("x-admin-token", "s3cret".parse().unwrap());
        call(&app, r).await
    };
    assert_eq!(again.0, StatusCode::NOT_FOUND);
    assert_eq!(ghost_vid.0, StatusCode::NOT_FOUND);
    assert_eq!(again.1, ghost_vid.1);

    // 驳回路径：reject 后内容对外不存在，且不可再审
    let vid2 = media_id(78);
    seed_media(&st, &vid2, &bob, "application/octet-stream", 1_024);
    let mut cb2 = req(
        "POST",
        "/api/video/callback",
        Some(json!({
            "job_id": vid2,
            "state": "succeeded",
            "attempts": 1,
            "result": {
                "video_id": vid2,
                "playlist_url": format!("/api/video/{vid2}/playlist.m3u8"),
                "play_url": format!("/api/video/{vid2}/play.mp4"),
                "thumb_url": format!("/api/video/{vid2}/thumb.png"),
                "duration_ms": 1_200,
                "width": 640,
                "height": 360,
                "renditions": []
            }
        })),
        None,
    );
    cb2.headers_mut()
        .insert("x-wxlike-video-token", "video-token".parse().unwrap());
    assert_eq!(call(&app, cb2).await.0, StatusCode::OK);
    let pending2 = ok(
        &app,
        req(
            "POST",
            "/api/videos",
            Some(json!({"media_id": vid2, "caption": "加我微信 g05rejterm"})),
            Some(&bt),
        ),
    )
    .await;
    assert_eq!(pending2["state"], "pending");
    let v2 = pending2["id"].as_str().unwrap().to_string();
    let rej = call(&app, {
        let mut r = req(
            "POST",
            &format!("/api/videos/{v2}/review"),
            Some(json!({"action": "reject"})),
            None,
        );
        r.headers_mut()
            .insert("x-admin-token", "s3cret".parse().unwrap());
        r
    })
    .await;
    assert_eq!(rej.0, StatusCode::OK, "{:?}", rej.1);
    assert_eq!(rej.1["state"], "rejected");
    assert_eq!(
        call(
            &app,
            req("GET", &format!("/api/videos/{v2}"), None, Some(&ct))
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let hits = ok(
        &app,
        req("GET", "/api/search/content?q=g05rejterm", None, Some(&ct)),
    )
    .await;
    assert!(hits["items"].as_array().unwrap().is_empty());
    let bad_action = call(&app, {
        let mut r = req(
            "POST",
            &format!("/api/videos/{v2}/review"),
            Some(json!({"action": "approve"})),
            None,
        );
        r.headers_mut()
            .insert("x-admin-token", "s3cret".parse().unwrap());
        r
    })
    .await;
    // 未知动作是输入错误（422），且发生在读取行之前——不给"哪些 id 存在"留探测面
    assert_eq!(
        bad_action.0,
        StatusCode::UNPROCESSABLE_ENTITY,
        "{:?}",
        bad_action.1
    );
}

// ---------------------------------------------------------------------------
// #636 P2：`GET /api/statuses` 改为单条聚合查询后的等价性回归。
// 直接落库造数以精确控制 rowid 顺序 / 时间戳 / 清除位；HTTP 只负责注册与好友。
// ---------------------------------------------------------------------------

fn seed_status(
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
        .lock()
        .expect("db lock")
        .execute(
            "INSERT INTO statuses(id, owner, kind, text, media_id, background_media_id,
                                  audience, version, created_at, updated_at, expires_at, cleared_at)
             VALUES(?1, ?2, 'text', ?3, '', '', ?4, 1, ?5, ?6, ?7, ?8)",
            params![id, owner, text, audience, updated_at, updated_at, expires_at, cleared_at],
        )
        .unwrap();
}

fn seed_status_reaction(st: &PlatformState, status_id: &str, user_id: &str, now: i64) {
    st.db()
        .lock()
        .expect("db lock")
        .execute(
            "INSERT INTO status_reactions(status_id, user_id, created_at) VALUES(?1, ?2, ?3)",
            params![status_id, user_id, now],
        )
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
    let (st, app) = scene().await;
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
    );
    seed_status(
        &st,
        "a000000000000002",
        &alice,
        "friends",
        "alice-new",
        now - 1_000,
        future,
        None,
    );
    seed_status(
        &st,
        "b000000000000001",
        &bob,
        "friends",
        "bob-own",
        now - 4_000,
        future,
        None,
    );
    seed_status_reaction(&st, "a000000000000002", &bob, now);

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
    let (st, app) = scene().await;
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
    );
    seed_status(
        &st,
        "s-dave",
        &dave,
        "public",
        "dave-pub",
        now - 2_000,
        future,
        None,
    );
    seed_status(
        &st,
        "s-erin",
        &erin,
        "private",
        "erin-priv",
        now - 3_000,
        future,
        None,
    );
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
    );
    seed_status(
        &st,
        "s-dave-cleared",
        &dave,
        "friends",
        "dave-cleared",
        now - 5_000,
        future,
        Some(now - 100),
    );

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
