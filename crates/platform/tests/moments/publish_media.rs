//! publish_media：由 crates/platform/tests/moments.rs 机械拆分而来的测试子模块（只搬代码，未改断言）。
//! 分组主题：发布与媒体往返/输入校验。

use super::*;

#[tokio::test]
async fn publish_with_media_round_trips_through_detail() {
    let (st, app) = scene().await;
    let (_uid, at) = signup(&app, "alice").await;
    let media = seed_media(&st, 2).await;

    let (status, body) = publish(
        &app,
        &at,
        json!({"text": "shipped the hub", "media_ids": media, "visibility": "public"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let id = body["moment_id"].as_str().unwrap().to_string();

    let (status, d) = detail(&app, &at, &id).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(d["text"].as_str().unwrap(), "shipped the hub");
    assert_eq!(d["visibility"].as_str().unwrap(), "public");
    assert_eq!(d["media_ids"].as_array().unwrap().len(), 2);
    assert_eq!(d["moment_id"].as_str().unwrap(), id);
    assert_eq!(d["like_count"].as_i64(), Some(0));
    assert_eq!(d["likes"].as_array().unwrap().len(), 0);
    assert_eq!(d["comments"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn publish_input_validation() {
    let (st, app) = scene().await;
    let (_uid, at) = signup(&app, "alice").await;
    let _media = seed_media(&st, 1).await;

    // unknown media id
    let (status, _) = publish(
        &app,
        &at,
        json!({"text": "dangling", "media_ids": ["ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff"]}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "unknown media id");

    // more than the nine-grid cap
    let many: Vec<String> = seed_media(&st, 10).await;
    let (status, _) = publish(&app, &at, json!({"text": "too many", "media_ids": many})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "10 images");

    // A2: the contract allows refusing over-long text, which is what we do
    let (status, _) = publish(&app, &at, json!({"text": "x".repeat(5_001)})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "5001 chars");
    let (status, _) = publish(&app, &at, json!({"text": "x".repeat(5_000)})).await;
    assert_eq!(status, StatusCode::CREATED, "exactly at the limit is fine");

    // neither text nor media
    let (status, _) = publish(&app, &at, json!({"text": "   ", "media_ids": []})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "empty moment");

    // an unknown visibility value is a deserialization failure, not a silent default
    let (status, _) = publish(&app, &at, json!({"text": "hi", "visibility": "secret"})).await;
    assert!(status.is_client_error(), "{status}");
}
