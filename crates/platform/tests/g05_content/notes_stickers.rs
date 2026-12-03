//! notes_stickers：由 g05_content.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。

use super::*;

// ---------------------------------------------------------------------------
// G05-03 收藏、笔记、表情包
// ---------------------------------------------------------------------------

#[tokio::test]
async fn notes_conflict_autosave_and_favorites_order() {
    let (_st, app) = scene().await;
    let (_alice, at) = signup(&app, "alice").await;
    let note = ok(
        &app,
        req(
            "POST",
            "/api/notes",
            Some(json!({"note_id": "note0001", "title": "t", "body": "one"})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(note["version"], 1);
    // 重复创建同一 id 不覆盖
    let again = ok(
        &app,
        req(
            "POST",
            "/api/notes",
            Some(json!({"note_id": "note0001", "title": "t", "body": "overwrite"})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(again["body"], "one");

    let saved = ok(
        &app,
        req(
            "PUT",
            "/api/notes/note0001",
            Some(json!({"title": "t", "body": "two", "expected_version": 1})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(saved["version"], 2);
    let auto = ok(
        &app,
        req(
            "POST",
            "/api/notes/note0001/autosave",
            Some(json!({"title": "t", "body": "three", "expected_version": 2})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(auto["version"], 3);
    let stale = call(
        &app,
        req(
            "PUT",
            "/api/notes/note0001",
            Some(json!({"title": "t", "body": "stale", "expected_version": 1})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(stale.0, StatusCode::CONFLICT);
    // 刷新读取仍是最后保存的内容
    let got = ok(&app, req("GET", "/api/notes/note0001", None, Some(&at))).await;
    assert_eq!(got["body"], "three");
}

#[tokio::test]
async fn stickers_install_send_reinstall_and_license() {
    let (st, app) = scene().await;
    let (alice, at) = signup(&app, "alice").await;
    let (_bob, bt) = signup(&app, "bob").await;
    let good = media_id(1);
    let bad = media_id(2);
    seed_media(&st, &good, &alice, "image/png", 1_024);
    seed_media(&st, &bad, "somebody-else", "image/png", 1_024);

    let denied = call(
        &app,
        req(
            "POST",
            "/api/stickers/packs",
            Some(json!({"name": "p", "license": "proprietary", "stickers": [{"media_id": good}]})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(denied.0, StatusCode::UNPROCESSABLE_ENTITY);
    let foreign = call(
        &app,
        req(
            "POST",
            "/api/stickers/packs",
            Some(json!({"name": "p", "license": "cc0-1.0", "stickers": [{"media_id": bad}]})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(foreign.0, StatusCode::FORBIDDEN);

    let pack = ok(
        &app,
        req(
            "POST",
            "/api/stickers/packs",
            Some(json!({"name": "p", "license": "cc0-1.0", "stickers": [{"media_id": good, "name": "hi"}]})),
            Some(&at),
        ),
    )
    .await;
    let pid = pack["id"].as_str().unwrap();
    let sticker = pack["stickers"][0]["id"].as_str().unwrap().to_string();

    ok(
        &app,
        req(
            "POST",
            &format!("/api/stickers/packs/{pid}/install"),
            None,
            Some(&bt),
        ),
    )
    .await;
    let installed = ok(&app, req("GET", "/api/stickers", None, Some(&bt))).await;
    assert_eq!(
        installed["stickers"][0]["media_id"], good,
        "send payload carries media"
    );
    assert_eq!(
        call(
            &app,
            req(
                "DELETE",
                &format!("/api/stickers/packs/{pid}"),
                None,
                Some(&bt)
            )
        )
        .await
        .0,
        StatusCode::NOT_FOUND,
        "only the owner may delete the pack"
    );

    ok(
        &app,
        req(
            "DELETE",
            &format!("/api/stickers/{sticker}"),
            None,
            Some(&bt),
        ),
    )
    .await;
    assert!(
        ok(&app, req("GET", "/api/stickers", None, Some(&bt))).await["stickers"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    // 重新安装 = 可重下
    let re = ok(
        &app,
        req(
            "POST",
            &format!("/api/stickers/packs/{pid}/install"),
            None,
            Some(&bt),
        ),
    )
    .await;
    assert_eq!(re["added"], 1);
    ok(
        &app,
        req(
            "DELETE",
            &format!("/api/stickers/packs/{pid}"),
            None,
            Some(&at),
        ),
    )
    .await;
    assert!(
        ok(&app, req("GET", "/api/stickers", None, Some(&bt))).await["stickers"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}
