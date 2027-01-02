//! 移动端真实化四项的服务端集成验收（HTTP 层，真实 axum router + 内存平台）。
//!
//! 覆盖：
//! 1. profile 扩展 gender/region/phone：本人 PUT/GET 往返、非法手机号 422；
//! 2. 公开 profile 可见性矩阵：好友见 gender/region 不见 phone/signature，
//!    陌生人仅最小公开集，本人见 phone；
//! 3. `GET /api/friends` 一次 JOIN 富化 nickname/avatar/signature/gender/region，
//!    且响应里**没有 phone**（消除 N+1 + 手机号隐私）；
//! 4. 加好友支持 handle/phone 解析与稳定错误码（REQUIRED/INVALID/NOT_FOUND）；
//! 5. 头像上传闭环 `POST /api/profile/avatar`：成功、非属主 403、非 image 400、
//!    不存在 404。
//!
//! 限流 429 的领域层单测放在 `domain/friends.rs`（避免 HTTP 中间件桶干扰）。

mod common;

use axum::http::StatusCode;
use common::{app, call, platform, req, signup};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use wxlike_platform::{AvatarAsset, MediaAssetError, MediaAssetPort};

/// 注册并返回 `(user_id, token)`。
async fn signup_named(app: &axum::Router, name: &str) -> (String, String) {
    signup(app, name).await
}

/// alice 向 bob 发申请并由 bob 接受，建立双向好友关系。
async fn be_friends(app: &axum::Router, alice: &str, at: &str, bob: &str, bt: &str) {
    let (status, created) = call(
        app,
        req(
            "POST",
            "/api/friends/requests",
            Some(json!({"to_user_id": bob})),
            Some(at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "friend request: {created}");
    let rid = created["id"].as_str().unwrap().to_string();
    let (status, _) = call(
        app,
        req(
            "POST",
            &format!("/api/friends/requests/{rid}/accept"),
            None,
            Some(bt),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let _ = alice;
}

async fn put_profile(app: &axum::Router, token: &str, patch: Value) -> (StatusCode, Value) {
    call(app, req("PUT", "/api/profile", Some(patch), Some(token))).await
}

// ---------------------------------------------------------------- 1. profile 扩展

#[tokio::test]
async fn profile_ext_fields_roundtrip_on_me() {
    let state = platform();
    let app = app(state);
    let (_uid, at) = signup_named(&app, "alice").await;

    let (status, body) = put_profile(
        &app,
        &at,
        json!({
            "gender": "female",
            "region": "湖北十堰",
            "phone": "138 0000 0000"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "update: {body}");
    assert_eq!(body["gender"], "female");
    assert_eq!(body["region"], "湖北十堰");
    // 归一化：去空格，保留数字。
    assert_eq!(body["phone"], "13800000000");

    let (status, me) = call(&app, req("GET", "/api/me", None, Some(&at))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(me["gender"], "female");
    assert_eq!(me["region"], "湖北十堰");
    assert_eq!(me["phone"], "13800000000", "本人 /api/me 必须返回手机号");

    // 清空 phone 合法（空串 = 清空）。
    let (status, cleared) = put_profile(&app, &at, json!({"phone": ""})).await;
    assert_eq!(status, StatusCode::OK, "clear phone: {cleared}");
    assert_eq!(cleared["phone"], "");
}

#[tokio::test]
async fn invalid_phone_is_rejected_with_422() {
    let state = platform();
    let app = app(state);
    let (_uid, at) = signup_named(&app, "alice").await;

    let (status, body) = put_profile(&app, &at, json!({"phone": "12345"})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    // 非法格式不落库：再读仍是空。
    let (_, me) = call(&app, req("GET", "/api/me", None, Some(&at))).await;
    assert_eq!(me["phone"], "");
}

// ---------------------------------------------------------------- 2. 公开 profile 矩阵

#[tokio::test]
async fn public_profile_visibility_matrix() {
    let state = platform();
    let app = app(state);
    let (alice, at) = signup_named(&app, "alice").await;
    let (bob, bt) = signup_named(&app, "bob").await;
    let (_carol, ct) = signup_named(&app, "carol").await;

    put_profile(
        &app,
        &at,
        json!({
            "signature": "alice 的签名",
            "gender": "female",
            "region": "湖北",
            "phone": "13800000000"
        }),
    )
    .await;
    be_friends(&app, &alice, &at, &bob, &bt).await;

    // 好友 bob：见 gender/region，不见 signature/phone。
    let (status, friend_view) = call(
        &app,
        req("GET", &format!("/api/profile/{alice}"), None, Some(&bt)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(friend_view["gender"], "female");
    assert_eq!(friend_view["region"], "湖北");
    assert!(friend_view.get("phone").is_none(), "好友不得看到手机号");
    assert!(friend_view.get("signature").is_none(), "签名仅本人可见");
    assert_eq!(friend_view["name"], "alice");

    // 陌生人 carol：仅最小公开集 user_id/name/avatar。
    let (status, stranger_view) = call(
        &app,
        req("GET", &format!("/api/profile/{alice}"), None, Some(&ct)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(stranger_view["name"], "alice");
    assert!(stranger_view.get("gender").is_none());
    assert!(stranger_view.get("region").is_none());
    assert!(stranger_view.get("phone").is_none());
    assert!(stranger_view.get("signature").is_none());

    // 本人：phone 可见。
    let (status, self_view) = call(
        &app,
        req("GET", &format!("/api/profile/{alice}"), None, Some(&at)),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(self_view["phone"], "13800000000");
    assert_eq!(self_view["gender"], "female");
}

// ---------------------------------------------------------------- 3. 好友列表富化

#[tokio::test]
async fn friends_list_is_enriched_and_never_includes_phone() {
    let state = platform();
    let media = Arc::new(StubMediaAssets::default());
    state.set_media_asset_port(media.clone());
    let app = app(state);
    let (alice, at) = signup_named(&app, "alice").await;
    let (bob, bt) = signup_named(&app, "bob").await;

    // bob 先设置签名/性别/地区，并用头像闭环上传一张 PNG 作为头像。
    put_profile(
        &app,
        &bt,
        json!({"signature": "bob-sig", "gender": "male", "region": "广东深圳"}),
    )
    .await;
    let png = png_bytes(64, 48);
    let media_id = upload_png(&media, &bob, &png);
    let (status, avatar_reply) = call(
        &app,
        req(
            "POST",
            "/api/profile/avatar",
            Some(json!({"media_id": media_id})),
            Some(&bt),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "bob avatar: {avatar_reply}");

    be_friends(&app, &alice, &at, &bob, &bt).await;

    let (status, rows) = call(&app, req("GET", "/api/friends", None, Some(&at))).await;
    assert_eq!(status, StatusCode::OK);
    let list = rows.as_array().unwrap();
    assert_eq!(list.len(), 1);
    let row = &list[0];
    assert_eq!(row["friend_id"], bob);
    assert_eq!(row["nickname"], "bob", "昵称来自 users.name JOIN");
    assert_eq!(row["signature"], "bob-sig");
    assert_eq!(row["gender"], "male");
    assert_eq!(row["region"], "广东深圳");
    assert_eq!(row["avatar"], media_id);
    assert!(row.get("phone").is_none(), "好友列表绝不投影手机号");
}

// ---------------------------------------------------------------- 4. handle/phone 加好友

#[tokio::test]
async fn add_friend_by_handle_and_phone() {
    let state = platform();
    let app = app(state);
    let (_alice, at) = signup_named(&app, "alice").await;
    let (bob, bt) = signup_named(&app, "bob").await;
    let (carol, ct) = signup_named(&app, "carol").await;

    // bob 绑定手机号。
    let (status, _) = put_profile(&app, &bt, json!({"phone": "13800138000"})).await;
    assert_eq!(status, StatusCode::OK);
    // carol 绑定手机号。
    let (status, _) = put_profile(&app, &ct, json!({"phone": "13900139000"})).await;
    assert_eq!(status, StatusCode::OK);

    // handle = 登录名。
    let (status, by_handle) = call(
        &app,
        req(
            "POST",
            "/api/friends/requests",
            Some(json!({"to_handle": "bob", "message": "hi"})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "handle add: {by_handle}");
    assert_eq!(by_handle["to_uid"], bob);

    // phone 解析。
    let (status, by_phone) = call(
        &app,
        req(
            "POST",
            "/api/friends/requests",
            Some(json!({"to_phone": "139 0013 9000"})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "phone add: {by_phone}");
    assert_eq!(by_phone["to_uid"], carol);
}

#[tokio::test]
async fn add_friend_target_error_codes_are_stable() {
    let state = platform();
    let app = app(state);
    let (_alice, at) = signup_named(&app, "alice").await;
    let (bob, _bt) = signup_named(&app, "bob").await;

    // 一个目标都没给。
    let (status, body) = call(
        &app,
        req("POST", "/api/friends/requests", Some(json!({})), Some(&at)),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], "FRIEND_TARGET_REQUIRED");

    // 给了多个目标。
    let (status, body) = call(
        &app,
        req(
            "POST",
            "/api/friends/requests",
            Some(json!({"to_user_id": bob, "to_handle": "bob"})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], "FRIEND_TARGET_REQUIRED");

    // 非法手机号格式。
    let (status, body) = call(
        &app,
        req(
            "POST",
            "/api/friends/requests",
            Some(json!({"to_phone": "123"})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], "FRIEND_TARGET_INVALID");

    // 非法 user_id。
    let (status, body) = call(
        &app,
        req(
            "POST",
            "/api/friends/requests",
            Some(json!({"to_user_id": "zz!"})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], "FRIEND_TARGET_INVALID");

    // 不存在的 handle（与 phone 未命中统一 404，防枚举）。
    let (status, body) = call(
        &app,
        req(
            "POST",
            "/api/friends/requests",
            Some(json!({"to_handle": "nobody"})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["code"], "FRIEND_TARGET_NOT_FOUND");

    // 格式合法但未注册的手机号：同样 404 统一码。
    let (status, body) = call(
        &app,
        req(
            "POST",
            "/api/friends/requests",
            Some(json!({"to_phone": "13900000000"})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["code"], "FRIEND_TARGET_NOT_FOUND");
}

// ---------------------------------------------------------------- 5. 头像闭环

#[tokio::test]
async fn avatar_closure_success_owner_type_and_missing() {
    let state = platform();
    let media = Arc::new(StubMediaAssets::default());
    state.set_media_asset_port(media.clone());
    let app = app(state);
    let (alice, at) = signup_named(&app, "alice").await;
    let (_bob, bt) = signup_named(&app, "bob").await;

    // 成功：alice 上传 PNG 并设为头像（platform 测试用 stub 端口模拟 v1 上传产物）。
    let png = png_bytes(64, 48);
    let media_id = upload_png(&media, &alice, &png);
    let (status, profile) = call(
        &app,
        req(
            "POST",
            "/api/profile/avatar",
            Some(json!({"media_id": media_id})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "set avatar: {profile}");
    assert_eq!(profile["avatar"], media_id);
    let (_, me) = call(&app, req("GET", "/api/me", None, Some(&at))).await;
    assert_eq!(me["avatar"], media_id);

    // 非属主：bob 不能拿 alice 的媒体当头像。
    let (status, body) = call(
        &app,
        req(
            "POST",
            "/api/profile/avatar",
            Some(json!({"media_id": media_id})),
            Some(&bt),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["code"], "MEDIA_NOT_OWNER");

    // 非 image 类型：alice 上传一段普通字节（stub 登记为 octet-stream，端口拒绝）。
    let opaque = b"not an image at all".to_vec();
    let opaque_id = upload_raw(&media, &alice, &opaque, "application/octet-stream");
    let (status, body) = call(
        &app,
        req(
            "POST",
            "/api/profile/avatar",
            Some(json!({"media_id": opaque_id})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["code"], "MEDIA_TYPE_NOT_ALLOWED");

    // 媒体不存在。
    let missing = "a".repeat(64);
    let (status, body) = call(
        &app,
        req(
            "POST",
            "/api/profile/avatar",
            Some(json!({"media_id": missing})),
            Some(&at),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["code"], "MEDIA_NOT_FOUND");

    let _ = alice;
}

// ---------------------------------------------------------------- 媒体上传辅助

fn png_bytes(w: u32, h: u32) -> Vec<u8> {
    let img = image::DynamicImage::new_rgb8(w, h).into_rgba8();
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .unwrap();
    out
}

fn sha_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    hex::encode(h.finalize())
}

/// #683 platform 级测试的媒体资产端口 stub：模拟 `/api/v1/uploads` 完成后的对象，
/// 记录 `object_id -> (owner, mime)`，让头像端点的属主/类型/存在性校验在不依赖
/// wxlike-media 与 server 组合根的情况下被覆盖。真实上传→签名下载闭环由
/// `server/tests/media_mount.rs` 与 media crate 测试承担。
#[derive(Default)]
struct StubMediaAssets {
    objects: Mutex<HashMap<String, (String, String)>>,
}

impl StubMediaAssets {
    fn register(&self, owner: &str, mime: &str, bytes: &[u8]) -> String {
        let id = sha_hex(bytes);
        self.objects
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(id.clone(), (owner.to_string(), mime.to_string()));
        id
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
        let Some((obj_owner, mime)) = objects.get(object_id) else {
            return Err(MediaAssetError::NotFound);
        };
        if obj_owner != owner {
            return Err(MediaAssetError::Forbidden);
        }
        if require_image && !mime.starts_with("image/") {
            return Err(MediaAssetError::BadInput);
        }
        Ok(AvatarAsset {
            object_id: object_id.to_string(),
            mime: mime.clone(),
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

/// 模拟 v1 上传完成：返回内容寻址对象 id（stub 内登记属主/MIME）。
fn upload_png(media: &StubMediaAssets, owner: &str, png: &[u8]) -> String {
    media.register(owner, "image/png", png)
}

fn upload_raw(media: &StubMediaAssets, owner: &str, bytes: &[u8], ctype: &str) -> String {
    media.register(owner, ctype, bytes)
}
