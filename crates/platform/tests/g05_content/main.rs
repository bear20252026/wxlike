//! G05 验收：朋友圈 / 文章订阅 / 收藏笔记表情 / 视频号 / 检索与通知 / 状态。
//!
//! 全部用真实 SQLite 域与真实 HTTP 路由；媒体归属/类型经 #683 的
//! `MediaAssetPort` 测试桩（`StubMediaAssets`，等价于 v1 上传完成后的对象）校验，
//! 视频转码回调走真实 `/api/video/callback`。

// 根文件位于 tests/g05_content/main.rs，共享夹具仍在 tests/common/mod.rs。
#[path = "../common/mod.rs"]
mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::http::StatusCode;

use common::{app, call, req, signup};

use wxlike_platform::params;

use serde_json::json;

use wxlike_platform::{AvatarAsset, MediaAssetError, MediaAssetPort, PlatformState, StatusOps};

async fn scene() -> (PlatformState, axum::Router, Arc<StubMediaAssets>) {
    let state = common::platform();
    // #683：状态背景/图片经 MediaAssetPort 校验（旧 platform `media` 表已删）。
    // 测试桩登记显式对象的属主/MIME；未登记 id 宽松放行，避免无关状态用例被桩卡住。
    let media = Arc::new(StubMediaAssets::default());
    state.set_media_asset_port(media.clone());
    let router = app(state.clone());
    (state, router, media)
}

fn media_id(n: u64) -> String {
    format!("{:064x}", n)
}

/// #683 platform 状态测试的媒体资产端口桩：显式 `register_id` 的对象做属主/图片
/// 校验（覆盖背景非属主 403）；未登记对象视为合法，供不关心媒体归属的状态用例使用。
#[derive(Default)]
struct StubMediaAssets {
    objects: Mutex<HashMap<String, (String, String)>>,
}

impl StubMediaAssets {
    fn register_id(&self, id: &str, owner: &str, mime: &str) {
        self.objects
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(id.to_string(), (owner.to_string(), mime.to_string()));
    }
}

#[async_trait::async_trait]
impl MediaAssetPort for StubMediaAssets {
    async fn verify_object(
        &self,
        owner: &str,
        object_id: &str,
        require_image: bool,
    ) -> Result<AvatarAsset, MediaAssetError> {
        let objects = self.objects.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((obj_owner, mime)) = objects.get(object_id) {
            if obj_owner != owner {
                return Err(MediaAssetError::Forbidden);
            }
            if require_image && !mime.starts_with("image/") {
                return Err(MediaAssetError::BadInput);
            }
            return Ok(AvatarAsset {
                object_id: object_id.to_string(),
                mime: mime.clone(),
                size: 0,
            });
        }
        // 未显式登记：测试桩宽松放行（真实实现由 server 适配 wxlike-media 裁决）。
        Ok(AvatarAsset {
            object_id: object_id.to_string(),
            mime: "image/png".to_string(),
            size: 0,
        })
    }

    async fn verify_avatar(
        &self,
        owner: &str,
        object_id: &str,
    ) -> Result<AvatarAsset, MediaAssetError> {
        self.verify_object(owner, object_id, true).await
    }

    async fn put_artifact(&self, _key: &str, _bytes: &[u8]) -> Result<u64, MediaAssetError> {
        Err(MediaAssetError::Unavailable)
    }

    async fn get_artifact(&self, _key: &str) -> Result<Option<Vec<u8>>, MediaAssetError> {
        Ok(None)
    }
}

async fn befriend(app: &axum::Router, at: &str, target: &str, target_token: &str) {
    let (status, body) = call(
        app,
        req(
            "POST",
            "/api/friends/requests",
            Some(json!({"to_user_id": target})),
            Some(at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let id = body["id"].as_str().unwrap();
    let (status, body) = call(
        app,
        req(
            "POST",
            &format!("/api/friends/requests/{id}/accept"),
            None,
            Some(target_token),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

async fn ok(app: &axum::Router, r: axum::http::Request<axum::body::Body>) -> serde_json::Value {
    let (status, body) = call(app, r).await;
    assert!(status.is_success(), "{status}: {body}");
    body
}

// #682 PR2.4：moments_articles / notes_stickers / videos_search 三个子模块随旧
// /api/moments、/api/articles、/api/notes、/api/stickers、/api/videos、/api/search/*
// 路由一并删除；有效断言已等价迁入 crates/features/content/tests/legacy_platform_parity.rs
// （SQLite action 真实接线）与既有 postgres_* 真 PG 测试。status_scopes 保留
// （旧 /api/statuses 路由仍在 platform status 模块，仅解耦已删 repo）。
mod status_scopes;
