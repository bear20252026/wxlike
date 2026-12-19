//! videos_search：由 g05_content.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。

use super::*;

// ---------------------------------------------------------------------------
// G05-04 视频号
// ---------------------------------------------------------------------------

#[tokio::test]
async fn videos_require_transcode_and_filter_deleted_from_feeds() {
    let (st, app) = scene_with_video_token().await;
    let (alice, at) = signup(&app, "alice").await;
    let (_bob, bt) = signup(&app, "bob").await;
    let vid = media_id(9);
    seed_media(&st, &vid, &alice, "application/octet-stream", 1_024);

    let early = call(
        &app,
        req(
            "POST",
            "/api/videos",
            Some(json!({"media_id": vid, "caption": "sunset"})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(
        early.0,
        StatusCode::UNPROCESSABLE_ENTITY,
        "no transcode, no publish"
    );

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

    let video = ok(
        &app,
        req(
            "POST",
            "/api/videos",
            Some(json!({"media_id": vid, "caption": "sunset"})),
            Some(&at),
        ),
    )
    .await;
    let id = video["id"].as_str().unwrap();
    assert_eq!(video["playable"], true);
    // 重复发布幂等
    let again = ok(
        &app,
        req(
            "POST",
            "/api/videos",
            Some(json!({"media_id": vid, "caption": "sunset"})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(again["id"], id);

    // 未关注时 hot 可见、recommend 不推已关注作者；关注后 follow 可见
    let hot = ok(
        &app,
        req("GET", "/api/videos/feed?mode=hot", None, Some(&bt)),
    )
    .await;
    assert_eq!(hot["items"].as_array().unwrap().len(), 1);
    let rec = ok(
        &app,
        req("GET", "/api/videos/feed?mode=recommend", None, Some(&bt)),
    )
    .await;
    assert!(rec["items"].as_array().unwrap().is_empty());
    ok(
        &app,
        req(
            "POST",
            &format!("/api/video-creators/{alice}/follow"),
            None,
            Some(&bt),
        ),
    )
    .await;
    let follow = ok(
        &app,
        req("GET", "/api/videos/feed?mode=follow", None, Some(&bt)),
    )
    .await;
    assert_eq!(follow["items"].as_array().unwrap().len(), 1);

    // 点赞幂等 + 评论
    let l1 = ok(
        &app,
        req("POST", &format!("/api/videos/{id}/like"), None, Some(&bt)),
    )
    .await;
    let l2 = ok(
        &app,
        req("POST", &format!("/api/videos/{id}/like"), None, Some(&bt)),
    )
    .await;
    assert_eq!(l1["added"], true);
    assert_eq!(l2["added"], false);
    assert_eq!(l2["count"], 1);
    ok(
        &app,
        req(
            "POST",
            &format!("/api/videos/{id}/comments"),
            Some(json!({"text": "nice"})),
            Some(&bt),
        ),
    )
    .await;

    // 直播标记随停播消失
    st.db()
        .lock()
        .expect("db lock")
        .execute(
            "INSERT INTO live_sessions(id, channel_id, host, stream_key, state, recording,
                                       started_at, viewers, peak_viewers)
             VALUES('ls1', 'ch1', ?1, 'sk1', 'live', 0, 0, 0, 0)",
            params![alice],
        )
        .unwrap();
    let live = ok(
        &app,
        req("GET", &format!("/api/videos/{id}"), None, Some(&bt)),
    )
    .await;
    assert_eq!(live["live"], true);
    st.db()
        .lock()
        .expect("db lock")
        .execute(
            "UPDATE live_sessions SET state = 'ended' WHERE id = 'ls1'",
            [],
        )
        .unwrap();
    let ended = ok(
        &app,
        req("GET", &format!("/api/videos/{id}"), None, Some(&bt)),
    )
    .await;
    assert_eq!(ended["live"], false);

    // 删除后所有 feed 立即过滤
    ok(
        &app,
        req("DELETE", &format!("/api/videos/{id}"), None, Some(&at)),
    )
    .await;
    for mode in ["follow", "hot", "recommend"] {
        let feed = ok(
            &app,
            req(
                "GET",
                &format!("/api/videos/feed?mode={mode}"),
                None,
                Some(&bt),
            ),
        )
        .await;
        assert!(feed["items"].as_array().unwrap().is_empty(), "{mode}");
    }
}

// ---------------------------------------------------------------------------
// G05-05 检索 / 热搜 / 通知
// ---------------------------------------------------------------------------

#[tokio::test]
async fn search_authorization_trends_and_cross_device_read() {
    let (st, app) = scene().await;
    let (alice, at) = signup(&app, "alice").await;
    let (_bob, bt) = signup(&app, "bob").await;
    let public = ok(
        &app,
        req(
            "POST",
            "/api/moments",
            Some(json!({"text": "rustlang alpha", "visibility": "public"})),
            Some(&at),
        ),
    )
    .await;
    let public_id = public["moment_id"].as_str().unwrap();
    let private = ok(
        &app,
        req(
            "POST",
            "/api/moments",
            Some(json!({"text": "secretterm private", "visibility": "private"})),
            Some(&at),
        ),
    )
    .await;
    let private_id = private["moment_id"].as_str().unwrap();

    let hits = ok(
        &app,
        req("GET", "/api/search/content?q=rustlang", None, Some(&bt)),
    )
    .await;
    assert_eq!(hits["items"][0]["doc_id"], public_id);
    assert_eq!(
        call(
            &app,
            req("GET", "/api/search/content?q=secretterm", None, Some(&bt))
        )
        .await
        .0,
        StatusCode::OK
    );
    let private_hits = ok(
        &app,
        req("GET", "/api/search/content?q=secretterm", None, Some(&bt)),
    )
    .await;
    assert!(private_hits["items"].as_array().unwrap().is_empty());

    let trends = ok(&app, req("GET", "/api/search/trends", None, Some(&bt))).await;
    let terms: Vec<&str> = trends["terms"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["term"].as_str().unwrap())
        .collect();
    assert!(terms.contains(&"rustlang"), "{terms:?}");
    assert!(!terms.contains(&"secretterm"), "{terms:?}");

    // 拉黑即过滤
    ok(
        &app,
        req("PUT", &format!("/api/blocks/{alice}"), None, Some(&bt)),
    )
    .await;
    let blocked = ok(
        &app,
        req("GET", "/api/search/content?q=rustlang", None, Some(&bt)),
    )
    .await;
    assert!(blocked["items"].as_array().unwrap().is_empty());
    ok(
        &app,
        req("DELETE", &format!("/api/blocks/{alice}"), None, Some(&bt)),
    )
    .await;

    // 通知：点赞产生一条；第二台设备读到已读后两端一致
    ok(
        &app,
        req(
            "POST",
            &format!("/api/moments/{public_id}/likes"),
            None,
            Some(&bt),
        ),
    )
    .await;
    let inbox = ok(&app, req("GET", "/api/notifications", None, Some(&at))).await;
    assert_eq!(inbox["unread_count"], 1);
    let seq = inbox["items"][0]["seq"].as_i64().unwrap();
    let token2 = st.create_session(&alice, 60_000).unwrap();
    ok(
        &app,
        req(
            "POST",
            "/api/notifications/read",
            Some(json!({"up_to_seq": seq})),
            Some(&token2),
        ),
    )
    .await;
    let other = ok(&app, req("GET", "/api/notifications", None, Some(&at))).await;
    assert_eq!(other["unread_count"], 0);
    let _ = private_id;
}

// ---------------------------------------------------------------------------
// 方向 3：视频流三个 feed 的双向拉黑过滤由 relations visibility 片段统一驱动。
// 真实 HTTP + SQLite 锁定 follow/hot/recommend 在单向/反向拉黑下都为空、解除后恢复；
// recommend 额外需要“好友赞过”的社交痕迹。
// ---------------------------------------------------------------------------

async fn video_feed_count(app: &axum::Router, token: &str, mode: &str) -> usize {
    let body = ok(
        app,
        req(
            "GET",
            &format!("/api/videos/feed?mode={mode}"),
            None,
            Some(token),
        ),
    )
    .await;
    body["items"].as_array().unwrap().len()
}

#[tokio::test]
async fn video_feeds_filter_bidirectional_blocks_in_all_modes() {
    let (st, app) = scene_with_video_token().await;
    let (alice, at) = signup(&app, "alice").await;
    let (bob, bt) = signup(&app, "bob").await;
    let (carol, ct) = signup(&app, "carol").await;
    // bob 与 carol 互为好友：recommend 模式需要“好友赞过”的社交痕迹。
    befriend(&app, &bt, &carol, &ct).await;

    let vid = media_id(31);
    seed_media(&st, &vid, &alice, "application/octet-stream", 1_024);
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

    let video = ok(
        &app,
        req(
            "POST",
            "/api/videos",
            Some(json!({"media_id": vid, "caption": "sunset feed clip"})),
            Some(&at),
        ),
    )
    .await;
    let vid_id = video["id"].as_str().unwrap().to_string();

    // carol（bob 的好友）点赞 alice 的视频，给 recommend 提供朋友赞痕迹。
    ok(
        &app,
        req(
            "POST",
            &format!("/api/videos/{vid_id}/like"),
            None,
            Some(&ct),
        ),
    )
    .await;

    // 未关注时：hot/recommend 可见，follow 为空（follow 只含本人 + 关注创作者）。
    assert_eq!(video_feed_count(&app, &bt, "hot").await, 1);
    assert_eq!(video_feed_count(&app, &bt, "recommend").await, 1);
    assert_eq!(video_feed_count(&app, &bt, "follow").await, 0);

    // bob 单向拉黑 alice：hot/recommend 立即为空（follow 本就为空，关注后再验）。
    ok(
        &app,
        req("PUT", &format!("/api/blocks/{alice}"), None, Some(&bt)),
    )
    .await;
    assert_eq!(video_feed_count(&app, &bt, "hot").await, 0);
    assert_eq!(video_feed_count(&app, &bt, "recommend").await, 0);
    ok(
        &app,
        req("DELETE", &format!("/api/blocks/{alice}"), None, Some(&bt)),
    )
    .await;
    assert_eq!(video_feed_count(&app, &bt, "hot").await, 1);
    assert_eq!(video_feed_count(&app, &bt, "recommend").await, 1);

    // alice 反向拉黑 bob：hot/recommend 同样为空（双向 NOT EXISTS 都要拦）。
    ok(
        &app,
        req("PUT", &format!("/api/blocks/{bob}"), None, Some(&at)),
    )
    .await;
    assert_eq!(video_feed_count(&app, &bt, "hot").await, 0);
    assert_eq!(video_feed_count(&app, &bt, "recommend").await, 0);
    ok(
        &app,
        req("DELETE", &format!("/api/blocks/{bob}"), None, Some(&at)),
    )
    .await;
    assert_eq!(video_feed_count(&app, &bt, "hot").await, 1);
    assert_eq!(video_feed_count(&app, &bt, "recommend").await, 1);

    // bob 关注 alice 后 follow 可见；recommend 因已关注该作者而排除。
    ok(
        &app,
        req(
            "POST",
            &format!("/api/video-creators/{alice}/follow"),
            None,
            Some(&bt),
        ),
    )
    .await;
    assert_eq!(video_feed_count(&app, &bt, "follow").await, 1);
    assert_eq!(video_feed_count(&app, &bt, "hot").await, 1);
    assert_eq!(video_feed_count(&app, &bt, "recommend").await, 0);

    // 关注状态下单向/反向拉黑都让 follow 与 hot 消失，解除后恢复。
    ok(
        &app,
        req("PUT", &format!("/api/blocks/{alice}"), None, Some(&bt)),
    )
    .await;
    assert_eq!(video_feed_count(&app, &bt, "follow").await, 0);
    assert_eq!(video_feed_count(&app, &bt, "hot").await, 0);
    ok(
        &app,
        req("DELETE", &format!("/api/blocks/{alice}"), None, Some(&bt)),
    )
    .await;
    assert_eq!(video_feed_count(&app, &bt, "follow").await, 1);
    assert_eq!(video_feed_count(&app, &bt, "hot").await, 1);

    ok(
        &app,
        req("PUT", &format!("/api/blocks/{bob}"), None, Some(&at)),
    )
    .await;
    assert_eq!(video_feed_count(&app, &bt, "follow").await, 0);
    assert_eq!(video_feed_count(&app, &bt, "hot").await, 0);
    ok(
        &app,
        req("DELETE", &format!("/api/blocks/{bob}"), None, Some(&at)),
    )
    .await;
    assert_eq!(video_feed_count(&app, &bt, "follow").await, 1);
    assert_eq!(video_feed_count(&app, &bt, "hot").await, 1);
}
