//! feed_auth：由 crates/platform/tests/moments.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。
//! 分组主题：时间线排序分页/鉴权/404/计数投影。

use super::*;

#[tokio::test]
async fn feed_orders_newest_first_and_pages_without_gaps() {
    let (_st, app) = scene().await;
    let (_alice, at) = signup(&app, "alice").await;
    let (bob, bt) = signup(&app, "bob").await;
    let req_id = befriend(&app, &at, &bob).await;
    call(
        &app,
        req(
            "POST",
            &format!("/api/friends/requests/{req_id}/accept"),
            None,
            Some(&bt),
        ),
    )
    .await;

    let mut ids = Vec::new();
    for i in 0..7 {
        let author = if i % 2 == 0 { &at } else { &bt };
        let (_, body) = publish(&app, author, json!({"text": format!("post {i}")})).await;
        ids.push(body["moment_id"].as_str().unwrap().to_string());
    }

    let page = feed(&app, &at, "?since=0&limit=3").await;
    let rows = page["moments"].as_array().unwrap();
    assert_eq!(rows.len(), 3, "limit respected");
    assert_eq!(page["has_more"].as_bool(), Some(true));
    // newest first: post 6, then 5, then 4
    assert_eq!(rows[0]["text"].as_str().unwrap(), "post 6");
    assert_eq!(rows[1]["text"].as_str().unwrap(), "post 5");
    assert_eq!(rows[2]["text"].as_str().unwrap(), "post 4");

    // walk every page with the returned cursor: no row twice, none missed
    let mut seen: Vec<String> = Vec::new();
    let mut cursor: Option<i64> = None;
    for _ in 0..10 {
        let query = match cursor {
            Some(c) => format!("?since={c}&limit=2"),
            None => "?limit=2".to_string(),
        };
        let page = feed(&app, &at, &query).await;
        let rows = page["moments"].as_array().unwrap();
        if rows.is_empty() {
            break;
        }
        for r in rows {
            seen.push(r["moment_id"].as_str().unwrap().to_string());
        }
        cursor = Some(page["next_cursor"].as_i64().unwrap());
    }
    let uniq: std::collections::HashSet<&String> = seen.iter().collect();
    assert_eq!(uniq.len(), seen.len(), "no moment delivered twice");
    assert_eq!(
        seen.len(),
        7,
        "and none missed (alice sees her 4 + bob's 3)"
    );
    let mut expected = ids.clone();
    expected.sort();
    let mut got = seen.clone();
    got.sort();
    assert_eq!(got, expected, "the walk covers exactly the published set");

    // the page cap is honoured (contract: <= 50)
    let page = feed(&app, &at, "?limit=500").await;
    assert_eq!(
        page["moments"].as_array().unwrap().len(),
        7,
        "capped at 50, only 7 exist"
    );
}

#[tokio::test]
async fn feed_shows_own_posts_even_without_friends() {
    let (_st, app) = scene().await;
    let (_alice, at) = signup(&app, "alice").await;
    publish(&app, &at, json!({"text": "solitary"})).await;
    let page = feed(&app, &at, "?since=0").await;
    assert_eq!(page["moments"].as_array().unwrap().len(), 1);
    assert_eq!(page["has_more"].as_bool(), Some(false));
}

#[tokio::test]
async fn moments_endpoints_require_auth_and_validate_ids() {
    let (_st, app) = scene().await;
    for (method, path) in [
        ("POST", "/api/moments"),
        ("GET", "/api/moments/feed"),
        ("GET", "/api/moments/deadbeef00000000"),
        ("DELETE", "/api/moments/deadbeef00000000"),
        ("POST", "/api/moments/deadbeef00000000/likes"),
        ("DELETE", "/api/moments/deadbeef00000000/likes"),
        ("POST", "/api/moments/deadbeef00000000/comments"),
    ] {
        let body = match method {
            "POST" if path.ends_with("moments") => Some(json!({"text": "x"})),
            "POST" if path.ends_with("comments") => Some(json!({"text": "x"})),
            _ => None,
        };
        let (status, _) = call(&app, req(method, path, body, None)).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {path}");
    }

    // traversal-shaped ids are refused, not resolved against the filesystem
    let (_uid, at) = signup(&app, "alice").await;
    for evil in ["../../etc/passwd", "..%2f..%2f", "not-hex-id", ""] {
        let (status, _) = call(
            &app,
            req("GET", &format!("/api/moments/{evil}"), None, Some(&at)),
        )
        .await;
        assert!(status.is_client_error(), "{evil:?} -> {status}");
    }
}

#[tokio::test]
async fn unknown_moment_is_404_everywhere() {
    let (_st, app) = scene().await;
    let (_uid, at) = signup(&app, "alice").await;
    let ghost = "a".repeat(16);
    assert_eq!(detail(&app, &at, &ghost).await.0, StatusCode::NOT_FOUND);
    let (status, _) = call(
        &app,
        req(
            "POST",
            &format!("/api/moments/{ghost}/likes"),
            None,
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = call(
        &app,
        req("DELETE", &format!("/api/moments/{ghost}"), None, Some(&at)),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn like_counts_and_names_are_projected_in_detail() {
    let (_st, app) = scene().await;
    let (alice, at) = signup(&app, "alice").await;
    let (bob, bt) = signup(&app, "bob").await;
    let (_, body) = publish(
        &app,
        &at,
        json!({"text": "public post", "visibility": "public"}),
    )
    .await;
    let id = body["moment_id"].as_str().unwrap().to_string();

    call(
        &app,
        req("POST", &format!("/api/moments/{id}/likes"), None, Some(&bt)),
    )
    .await;
    let (_, d) = detail(&app, &at, &id).await;
    assert_eq!(d["likes"].as_array().unwrap().as_slice(), &[json!(bob)]);
    assert_eq!(d["author"].as_str().unwrap(), alice);
    assert_eq!(d["author_name"].as_str().unwrap(), "alice");
    assert_eq!(d["like_count"].as_i64(), Some(1));
}
