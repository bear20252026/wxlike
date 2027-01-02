//! 把 media 域（`crates/features/media`）装进运行中的 server —— issue #295 / G00 / #683。
//!
//! 本模块是**组合根装配**，三条硬规矩：
//!
//! 1. **鉴权只有一条路：#680 的 `wxlike_api::UserSession` 提取器**。
//!    `Authorization: Bearer` → `PlatformSessions`（实现 `SessionResolver`，读平台
//!    `sessions` 表，token 存 `token_digest` 摘要，过期即删）。media crate 内部
//!    `Principal` 就是 `UserSession` 别名；本文件的 parts 适配 handler 也直接用
//!    `UserSession`。**不再有 mount 级 gate 中间件与 MediaApp 内部提取器的双重鉴权**
//!    （旧 `media_mount/gate.rs` 已在 #683 删除）。所有需登录路由默认拒绝（提取器
//!    缺/错凭据即 401）；唯一例外是 `GET /api/v1/objects/{id}` 的签名 URL / 分享
//!    token 下载——它是 capability 校验（`verify_signed`/`resolve_share`），匿名
//!    无有效能力凭据仍被拒绝，不放宽任何未认证路径。
//! 2. **成员事实只问平台**。`AudiencePort` 落到 `may_read_conv` / `is_member` /
//!    `groups_of_user`，media 域不自己从 id 猜归属。
//! 3. **签名密钥不另起一套**。下载短期链接的 HMAC 密钥就是
//!    `PlatformOptions::media_signing_key`（由 `WXLIKE_MEDIA_SECRET` 配置），
//!    传给 `MediaConfig`，全进程唯一一把。
//!
//! #683 同时把 platform 域的头像校验 / 账号导出产物经 `PlatformMediaAssets`
//! 端口接到同一个 `MediaService`（统一对象根与上限），旧 `/api/media` 三条路由与
//! platform 私有媒体四文件已删除。media 域自带的 `DefaultBodyLimit` 与对象大小
//! 上限都在 `MediaApp`/`MediaConfig` 内，挂载点不另设常量，避免新旧两套漂移。

// axum `Response` 本体超过 clippy `result_large_err` 的 128 字节阈值；本模块的
// 上传阻塞辅助函数/闭包以 `Result<_, Response>` 为既有错误形状，错误只在归属/坏输入
// 冷路径构造（与 `mount_common.rs` 装箱理由一致）。模块级定向豁免该 lint，不影响其它
// clippy 规则，也不改运行时类型/行为。
#![allow(clippy::result_large_err)]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::body::{Body, Bytes};
use axum::extract::{FromRef, Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::Digest as _;
use wxlike_api::{SessionResolver, UserSession};
use wxlike_media::http::MediaApp;
use wxlike_media::{AudiencePort, MediaConfig, MediaError, MediaService};
// #684 3B-2f：群成员事实经 Platform 关系事实端口（rel_* 助手）访问。
use wxlike_platform::{
    AvatarAsset, ConversationAccess, MediaAssetError, MediaAssetPort, PlatformState,
};

use crate::mount_common::{err_response, parse_json};
use crate::platform_sessions::PlatformSessions;

/// 签名密钥的最短字节数。短于此长度的"密钥"是给部署方的错觉，不是安全边界；
/// 平台自己随机生成时用的就是这个长度（`normalize_options`）。
pub const MIN_SECRET_BYTES: usize = 32;

/// 媒体签名密钥的环境变量名（生产必填）。
pub const SECRET_ENV: &str = "WXLIKE_MEDIA_SECRET";

/// 成员事实端口：全部问平台，media 域不持有第二份归属判断。
pub struct PlatformAudience(PlatformState);

impl PlatformAudience {
    pub fn new(platform: PlatformState) -> Self {
        Self(platform)
    }
}

#[async_trait]
impl AudiencePort for PlatformAudience {
    async fn may_read_conversation(&self, user_id: &str, conv_id: &str) -> bool {
        // 规则只有一份（审计第 5 轮的挂账就是"两处各写一遍迟早漂移"）。
        self.0.may_read_conv(user_id, conv_id).await
    }

    async fn may_read_group(&self, user_id: &str, group_id: &str) -> bool {
        self.0
            .rel_is_group_member(group_id, user_id)
            .await
            .unwrap_or(false)
    }

    async fn visible_groups(&self, user_id: &str) -> Vec<String> {
        self.0.rel_groups_of_user(user_id).await.unwrap_or_default()
    }
    // `visible_conversations` 故意留 trait 默认（空集）：直聊成员关系没有按用户
    // 索引，只能全表扫 `store.list_conversations()`（server 侧已有
    // `MAX_DIRECT_CONV_SCAN` 挂账）。空集的含义是"文件中心不投影别人的共享文件"
    // ——宁可少显示，不泄露。等 G03 给出按用户的会话查询再接上。
}

/// #683：把 platform 域的 [`MediaAssetPort`] 接到 wxlike-media 的 [`MediaService`]。
///
/// 旧 platform 私有媒体存储（`crates/platform/src/media.rs` 等四文件）删除后，
/// 头像校验、状态图片校验、账号导出产物存取都经此适配器复用统一对象根与元数据表：
/// * 头像：`verify_avatar` 校验属主/MIME 并在 media 库幂等登记 `Public` avatar ref，
///   好友经 `/api/v1/objects/{id}/access` 取签名 URL 读取（替代旧 `media.public=1`）；
/// * 状态背景/图片：`verify_object(..., require_image=true)` 只校验不写引用；
/// * 账号导出 zip：`put_artifact`/`get_artifact` 走同一对象存储，下载授权仍由
///   platform 单次能力 token 把关（media 侧不写 `media_object` 行）。
struct PlatformMediaAssets {
    media: Arc<MediaService>,
}

impl PlatformMediaAssets {
    fn new(media: Arc<MediaService>) -> Self {
        Self { media }
    }

    fn map_error(e: MediaError) -> MediaAssetError {
        match e {
            MediaError::NotFound => MediaAssetError::NotFound,
            MediaError::Forbidden => MediaAssetError::Forbidden,
            MediaError::BadInput(_) => MediaAssetError::BadInput,
            // 存储/配额/内部错误一律 fail-closed 为 Unavailable，不静默降级成"无媒体"。
            _ => MediaAssetError::Unavailable,
        }
    }
}

#[async_trait]
impl MediaAssetPort for PlatformMediaAssets {
    async fn verify_object(
        &self,
        owner: &str,
        object_id: &str,
        require_image: bool,
    ) -> Result<AvatarAsset, MediaAssetError> {
        self.media
            .verify_owned_object(owner, object_id, require_image)
            .await
            .map(|(object_id, mime, size)| AvatarAsset {
                object_id,
                mime,
                size,
            })
            .map_err(Self::map_error)
    }

    async fn verify_avatar(
        &self,
        owner: &str,
        object_id: &str,
    ) -> Result<AvatarAsset, MediaAssetError> {
        self.media
            .verify_avatar_object(owner, object_id)
            .await
            .map(|(object_id, mime, size)| AvatarAsset {
                object_id,
                mime,
                size,
            })
            .map_err(Self::map_error)
    }

    async fn put_artifact(&self, key: &str, bytes: &[u8]) -> Result<u64, MediaAssetError> {
        self.media
            .put_server_artifact(key, bytes)
            .await
            .map_err(Self::map_error)
    }

    async fn get_artifact(&self, key: &str) -> Result<Option<Vec<u8>>, MediaAssetError> {
        self.media
            .get_server_artifact(key)
            .await
            .map_err(Self::map_error)
    }
}

// #683：旧 `media_mount/gate.rs`（mount 级会话闸门 + 路由登记表）已删除。
// 鉴权统一由 #680 `wxlike_api::UserSession` 提取器承担：media crate 内部
// `Principal` 与本文件 parts handler 都用它，缺/错凭据默认 401；签名下载是
// media crate 内部的 capability 例外（见 `download` handler），不经过任何 mount 闸门。

/// 装配 media 域路由。返回值由 `build_app` 直接 `merge`。
///
/// 密钥不足长度是**装配失败**（`Err`），不是"降级继续跑"：一把弱密钥签出来的
/// 下载链接看上去一切正常，只有想伪造的人才会发现它其实谁都能算。
/// 装配 media 域。返回 `(路由, 服务句柄)`：路由进 `build_app`，
/// 服务句柄交给组合根去起作业循环
/// （`MediaService::spawn_job_worker`）——**间隔与批量属于部署决策，
/// 留在组合根**，与 `spawn_redpacket_sweeper` / `spawn_reconciler` 同一个口径
/// （见 `server/src/lib.rs`）。不把句柄交出去是为了避免这里偷偷常驻一条任务：
/// 本仓对"裸 `mem::forget` 起的常驻"是有记录的（M-11 补的就是停机钩子）。
pub async fn assemble(
    platform: &PlatformState,
    db_path: Option<&str>,
) -> anyhow::Result<(Router, Arc<MediaService>)> {
    let secret = platform.options().media_signing_key.clone();
    if secret.trim().is_empty() || secret.len() < MIN_SECRET_BYTES {
        anyhow::bail!(
            "{SECRET_ENV} 未配置到至少 {MIN_SECRET_BYTES} 字节：media 域拒绝装配。
             短期下载链接的 HMAC 密钥为空或过短等于没有签名；
             生产用 {SECRET_ENV} 配一个多实例一致的值，
             本地开发可显式设 WXLIKE_DEV_INSECURE=1（届时用本次启动的随机密钥，
             重启即失效、多实例互不认，只够跑单进程）。"
        );
    }
    let config = MediaConfig::new(object_root(db_path)).with_signing_key(secret.as_bytes());
    let audience: Arc<dyn AudiencePort> = Arc::new(PlatformAudience::new(platform.clone()));
    // media 域只走原生 PostgreSQL；不再提供 SQLite 回退后端。
    let Some(pool) = platform.postgres_pool() else {
        anyhow::bail!("media 域需要 PostgreSQL 连接池（postgres pool 未配置）");
    };
    let service = Arc::new(MediaService::open_pg(config, pool.pool().clone(), audience).await?);
    let resolver: Arc<dyn SessionResolver> = Arc::new(PlatformSessions::new(platform.clone()));
    // #683：platform 域的头像校验 / 账号导出产物经端口接到同一个 MediaService
    // （统一对象根、统一上限与失败语义）；未装配时 platform 侧 fail-closed。
    platform.set_media_asset_port(Arc::new(PlatformMediaAssets::new(service.clone())));
    // G05/手机端分片上传：media crate 自带顺序流式 `/api/v1/uploads/{id}/chunks`
    // （PUT + offset）；手机 FFI `media.upload.part` 目标是 part_no 语义的
    // `POST /api/v1/uploads/{id}/parts`。这里在同一 MediaService 上挂薄适配路由，
    // 真实字节仍走 `upload_chunk`（同一暂存目录、同一 complete 清单与发布逻辑）。
    // 鉴权直接用 `UserSession` 提取器（与 media crate 内部一致），不再有 mount gate。
    let parts_state = PartsState {
        media: service.clone(),
        parts: Arc::new(Mutex::new(HashMap::new())),
        resolver: resolver.clone(),
    };
    let parts_router = Router::new()
        .route("/api/v1/uploads/{upload_id}/parts", post(upload_part))
        .route(
            "/api/v1/uploads/{upload_id}/parts/complete",
            post(complete_parts),
        )
        .with_state(parts_state);
    let router = MediaApp::new(Arc::clone(&service), resolver)
        .router()
        .merge(parts_router);
    Ok((router, service))
}

/// 对象根目录（#683 后全进程唯一来源）：优先 `WXLIKE_MEDIA_DIR`，
/// 没配则与库同级 `media/`（`sidecar_dir`）；内存库走唯一临时目录 —— 与
/// video/search 的 sidecar 惯例一致，测试不会写进工作目录。旧 platform 私有
/// `media` 目录与 `temp_media_dir` 已删除，不再有第二套根目录常量。
fn object_root(db_path: Option<&str>) -> std::path::PathBuf {
    match crate::non_empty_env("WXLIKE_MEDIA_DIR") {
        Some(dir) => std::path::PathBuf::from(dir),
        None => crate::sidecar_dir(db_path, "media"),
    }
}

// ---------------------------------------------------------------------------
// G05/手机端分片上传适配：POST /api/v1/uploads/{id}/parts
//
// media crate 原生提供顺序流式 `PUT /api/v1/uploads/{id}/chunks?offset=N` 与
// `POST /api/v1/uploads/{id}/complete`（同一暂存文件、同一 content-addressed
// 发布）。手机 FFI `media.upload.part` 的目标契约是 part_no/total 语义的
// `POST .../parts`，这里在**不修改领域 crate** 的前提下做薄适配：
// * 鉴权只用平台会话（`actor_or_response`），不引入 media crate 自带的 StaticBearer；
// * 归属校验走 `MediaService::upload_status`（按 owner 过滤），文件模式下再用
//   只读 `media_upload` 查询把"他人会话"显式映射成 403（缺失为 404）；
// * part_no/total 越界 → 400 `PART_OUT_OF_RANGE`；原始字节超 chunk 上限 →
//   413 `PART_TOO_LARGE`；
// * 同 part 重传：首次接受的偏移记在进程内表，重传走同一 offset，media 服务的
//   digest 回放保证幂等（相同字节 no-op，不追加；不同字节冲突 409）；
// * 字节仍由 `upload_chunk` 落盘到 media 服务的暂存目录，complete 复用
//   `upload_complete` 的分片齐全/总大小/摘要校验。
// ---------------------------------------------------------------------------

/// parts 进程内缓存的会话 TTL（毫秒）：与 media 域上传会话过期对齐，直接引用领域
/// 默认常量 `wxlike_media::DEFAULT_SESSION_TTL_MS`（默认 24h）。parts 表只服务于
/// 同 part 重传的偏移回放；领域上传会话过期后 `upload_status` 即 NotFound/Gone，
/// 缓存没有理由比它活得更久，故不在这里另拍魔法数。
const PARTS_SESSION_TTL_MS: i64 = wxlike_media::DEFAULT_SESSION_TTL_MS;

/// 外层 parts 会话数硬上限（防御性背压，不是调优目标）。
///
/// 每个 `upload_id` 对应一个 `PartSession`，内部只存该上传已收分片的
/// `part_no → offset`（每片一个 `u64`）；单会话分片数受 `max_chunk_bytes` 与对象
/// 大小约束（默认 8 MiB/片、1 GiB 对象约 128 片）。4096 远超单进程现实并发上传数
/// （移动端分片上传通常数十到数百并发），正常流量不会触发驱逐；它只在客户端 begin
/// 后长期中断、会话只增不减的泄漏/滥用场景兜底，把最坏内存压在数 MB 量级。
/// 超限时优先淘汰 `last_touched_ms` 最旧的会话（见 `evict_oldest_sessions`）。
const MAX_PARTS_SESSIONS: usize = 4096;

#[derive(Clone)]
struct PartsState {
    media: Arc<MediaService>,
    /// upload_id → 分片上传会话（最后活动时间 + part_no → 首次接受的偏移），
    /// 仅用于同 part 重传定位；TTL/容量淘汰见模块常量与纯函数。
    parts: Arc<Mutex<HashMap<String, PartSession>>>,
    /// #683：`UserSession` 提取器所需的会话解析器（与 media crate 内部同一实现）。
    resolver: Arc<dyn SessionResolver>,
}

/// 让 `UserSession` 提取器能从 parts 路由状态里取出 `Arc<dyn SessionResolver>`。
impl FromRef<PartsState> for Arc<dyn SessionResolver> {
    fn from_ref(state: &PartsState) -> Self {
        state.resolver.clone()
    }
}

/// 一个进行中的分片上传会话：`last_touched_ms` 驱动 TTL 与容量淘汰，
/// `parts` 仅用于同 part 重传时回到首次接受的偏移。
struct PartSession {
    last_touched_ms: i64,
    parts: HashMap<u64, PartRecord>,
}

impl PartSession {
    fn new(now_ms: i64) -> Self {
        Self {
            last_touched_ms: now_ms,
            parts: HashMap::new(),
        }
    }
}

/// part_no → 首次接受的字节偏移；同 part 重传据此回到原始 offset，幂等回放由
/// media 服务的 digest/长度校验保证（相同字节 no-op，不追加；不同字节冲突 409）。
struct PartRecord {
    offset: u64,
}

/// 删除超过 TTL 未活动的会话，返回被移除的 upload_id（纯逻辑，时间可注入以便单测）。
fn evict_expired_sessions(
    sessions: &mut HashMap<String, PartSession>,
    now_ms: i64,
    ttl_ms: i64,
) -> Vec<String> {
    let expired: Vec<String> = sessions
        .iter()
        .filter(|(_, session)| now_ms - session.last_touched_ms > ttl_ms)
        .map(|(upload_id, _)| upload_id.clone())
        .collect();
    for upload_id in &expired {
        sessions.remove(upload_id);
    }
    expired
}

/// 会话数超过 `max_sessions` 时，按 `last_touched_ms` 最旧优先驱逐直到不超限；
/// `protected`（当前正在写入的 upload_id）绝不被驱逐，避免丢掉同 part 重传偏移。
fn evict_oldest_sessions(
    sessions: &mut HashMap<String, PartSession>,
    max_sessions: usize,
    protected: &str,
) -> Vec<String> {
    let mut removed = Vec::new();
    while sessions.len() > max_sessions {
        let oldest = sessions
            .iter()
            .filter(|(upload_id, _)| upload_id.as_str() != protected)
            .min_by_key(|(_, session)| session.last_touched_ms)
            .map(|(upload_id, _)| upload_id.clone());
        let Some(upload_id) = oldest else {
            break; // 只剩受保护会话（max_sessions >= 1），不应发生
        };
        sessions.remove(&upload_id);
        removed.push(upload_id);
    }
    removed
}

/// complete 成功后移除该 upload_id 的整个 parts 会话；失败（409 未齐/404/403 等）
/// 保留，客户端可补片后重试 complete。锁 poison 沿用本模块既有的 into_inner 处理。
fn remove_completed_session(parts: &Mutex<HashMap<String, PartSession>>, upload_id: &str) {
    let mut map = parts
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    map.remove(upload_id);
}

#[derive(Deserialize)]
struct PartQuery {
    /// 1-based 分片号（优先）。
    part_no: Option<u64>,
    /// 0-based 分片索引（兼容 FFI `part_index`；存在时 +1）。
    part_index: Option<i64>,
    /// 总分片数。
    total: Option<u64>,
    /// 可选分片摘要（hex sha256），透传给 media 服务校验。
    sha256: Option<String>,
}

/// `POST /api/v1/uploads/{upload_id}/parts`（`UserSession` 会话鉴权，默认拒绝）。
///
/// #683 起 actor 由 `wxlike_api::UserSession` 提取器直接解析（缺/错凭据 401），
/// 不再经 mount gate 的 `Extension<String>` 注入。
async fn upload_part(
    State(state): State<PartsState>,
    auth: UserSession,
    Path(upload_id): Path<String>,
    Query(q): Query<PartQuery>,
    body: Body,
) -> Response {
    let actor = auth.0;
    let part_no = match q.part_no {
        Some(n) if n >= 1 => n,
        _ => match q.part_index {
            Some(i) if i >= 0 => (i as u64) + 1,
            _ => return err_response(StatusCode::BAD_REQUEST, "PART_OUT_OF_RANGE"),
        },
    };
    let Some(total) = q.total.filter(|t| *t >= 1) else {
        return err_response(StatusCode::BAD_REQUEST, "PART_OUT_OF_RANGE");
    };
    if part_no > total {
        return err_response(StatusCode::BAD_REQUEST, "PART_OUT_OF_RANGE");
    }
    // 原始字节 body 限长：以 media 服务声明的单 chunk 上限为准（默认 8 MiB）。
    let cap = state.media.capabilities().max_chunk_bytes.max(1) as usize;
    let bytes = match axum::body::to_bytes(body, cap).await {
        Ok(b) => b,
        Err(_) => return err_response(StatusCode::PAYLOAD_TOO_LARGE, "PART_TOO_LARGE"),
    };
    if bytes.is_empty() {
        return err_response(StatusCode::BAD_REQUEST, "PART_EMPTY");
    }
    let sha256 = q.sha256.filter(|s| !s.is_empty());

    let media = state.media.clone();
    let parts_map = state.parts.clone();
    let id = upload_id.clone();
    let ran = upload_part_inner(UploadPartInput {
        media: &media,
        parts: &parts_map,
        upload_id: &id,
        actor: &actor,
        part_no,
        total,
        bytes: &bytes,
        sha256: sha256.as_deref(),
    })
    .await;
    match ran {
        Ok(v) => (StatusCode::OK, Json(v)).into_response(),
        Err(r) => r,
    }
}

/// [`upload_part_blocking`] 的入参袋：把分片上传阻塞辅助函数的 8 个参数收敛为一个
/// 结构体（clippy `too_many_arguments` 阈值为 8），字段类型与原签名一一对应。
struct UploadPartInput<'a> {
    media: &'a Arc<MediaService>,
    parts: &'a Arc<Mutex<HashMap<String, PartSession>>>,
    upload_id: &'a str,
    actor: &'a str,
    part_no: u64,
    total: u64,
    bytes: &'a [u8],
    sha256: Option<&'a str>,
}

async fn upload_part_inner(input: UploadPartInput<'_>) -> Result<Value, Response> {
    let UploadPartInput {
        media,
        parts,
        upload_id,
        actor,
        part_no,
        total,
        bytes,
        sha256,
    } = input;
    // 权威归属校验：media 服务按 owner 过滤；foreign/missing 均报 NotFound。
    let status = match media.upload_status(actor, upload_id).await {
        Ok(s) => s,
        Err(MediaError::NotFound) => {
            // MediaService::upload_status 已按 owner 过滤：他人/不存在的上传会话统一
            // NotFound（反枚举，不区分"存在但属于他人"）。旧的 platform.db media_upload
            // 回退查询已移除：media_upload 由 wxlike-media 自有 sidecar 库拥有，platform
            // 迁移不建该表，旧查询在现网恒为空且 .ok()? 吞掉存储错误；权威归属走 media 服务。
            return Err(err_response(StatusCode::NOT_FOUND, "UPLOAD_NOT_FOUND"));
        }
        Err(e) => return Err(media_part_error(e)),
    };

    // 同 part 重传 → 首次记录的原始偏移；新 part → 服务端当前顺序偏移。
    // 写新分片前先做惰性 TTL 淘汰（纯函数，时间可注入），避免死会话参与偏移回放。
    let now_ms = wxlike_media::db::now_ms();
    let offset = {
        let mut map = parts.lock().unwrap_or_else(|p| p.into_inner());
        evict_expired_sessions(&mut map, now_ms, PARTS_SESSION_TTL_MS);
        let offset = map
            .get(upload_id)
            .and_then(|session| session.parts.get(&part_no))
            .map(|record| record.offset)
            .unwrap_or(status.offset);
        // 访问即续期：仅刷新仍存活的既有会话；新会话在分片成功写入后创建。
        if let Some(session) = map.get_mut(upload_id) {
            session.last_touched_ms = now_ms;
        }
        offset
    };

    let progress = match media
        .upload_chunk(actor, upload_id, offset, bytes, sha256)
        .await
    {
        Ok(p) => p,
        Err(e) => return Err(media_part_error(e)),
    };

    let digest = hex::encode(sha2::Sha256::digest(bytes));
    {
        let mut map = parts.lock().unwrap_or_else(|p| p.into_inner());
        let session = map
            .entry(upload_id.to_string())
            .or_insert_with(|| PartSession::new(now_ms));
        session.last_touched_ms = now_ms;
        session.parts.insert(part_no, PartRecord { offset });
        // 写入同一临界区后兜底容量硬上限：保护当前会话，淘汰其余最旧会话。
        evict_oldest_sessions(&mut map, MAX_PARTS_SESSIONS, upload_id);
    }

    let complete = progress.offset >= status.declared_size;
    Ok(json!({
        "upload_id": upload_id,
        "part_no": part_no,
        "total": total,
        "offset": progress.offset,
        "size": bytes.len() as u64,
        "etag": digest,
        "received": true,
        "complete": complete,
        "declared_size": status.declared_size,
    }))
}

/// `POST /api/v1/uploads/{upload_id}/parts/complete`（`UserSession` 会话鉴权）：
/// part 协议的完成端点，复用 media 服务的 `upload_complete`（分片齐全 + 总大小 +
/// 摘要校验）。不齐时 media 服务返回 Conflict，这里映射为稳定码 `UPLOAD_INCOMPLETE`
/// （409）。缺/错会话由 `UserSession` 提取器在进入 handler 前 401。
async fn complete_parts(
    State(state): State<PartsState>,
    auth: UserSession,
    Path(upload_id): Path<String>,
    body: Bytes,
) -> Response {
    let actor = auth.0;
    let digest = parse_json(&body)
        .and_then(|v| v.get("digest").and_then(|d| d.as_str()).map(str::to_string));
    let media = state.media.clone();
    let parts = state.parts.clone();
    let id = upload_id.clone();
    let ran = async {
        match media.upload_complete(&actor, &id, digest.as_deref()).await {
            Ok(done) => {
                // 完成即释放该 upload_id 的整个进程内 parts 会话（外层条目连同 parts）。
                remove_completed_session(&parts, &id);
                Ok(json!({
                    "upload_id": id,
                    "media_id": done.object_id,
                    "object_id": done.object_id,
                    "file_id": done.file_id,
                    "size": done.size,
                    "digest": done.digest,
                    "mime": done.mime,
                    "newly_stored": done.newly_stored,
                }))
            }
            Err(MediaError::Conflict(_)) => {
                Err(err_response(StatusCode::CONFLICT, "UPLOAD_INCOMPLETE"))
            }
            Err(MediaError::NotFound) => {
                Err(err_response(StatusCode::NOT_FOUND, "UPLOAD_NOT_FOUND"))
            }
            Err(MediaError::Forbidden) => {
                Err(err_response(StatusCode::FORBIDDEN, "UPLOAD_FORBIDDEN"))
            }
            Err(MediaError::Gone(_)) => Err(err_response(StatusCode::GONE, "UPLOAD_GONE")),
            Err(MediaError::Tampered(_)) => Err(err_response(
                StatusCode::BAD_REQUEST,
                "UPLOAD_DIGEST_MISMATCH",
            )),
            Err(_) => Err(err_response(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL")),
        }
    }
    .await;
    match ran {
        Ok(v) => (StatusCode::OK, Json(v)).into_response(),
        Err(r) => r,
    }
}

/// media 分片写入错误 → 稳定 HTTP 状态码 + 错误码。
fn media_part_error(e: MediaError) -> Response {
    let (status, code) = match &e {
        MediaError::NotFound => (StatusCode::NOT_FOUND, "UPLOAD_NOT_FOUND"),
        MediaError::Forbidden => (StatusCode::FORBIDDEN, "UPLOAD_FORBIDDEN"),
        MediaError::Unauthorized => (StatusCode::UNAUTHORIZED, "UNAUTHORIZED"),
        MediaError::Conflict(_) => (StatusCode::CONFLICT, "PART_CONFLICT"),
        MediaError::Gone(_) => (StatusCode::GONE, "UPLOAD_GONE"),
        MediaError::PayloadTooLarge => (StatusCode::PAYLOAD_TOO_LARGE, "PART_TOO_LARGE"),
        MediaError::QuotaExceeded => (StatusCode::TOO_MANY_REQUESTS, "UPLOAD_QUOTA_EXCEEDED"),
        MediaError::Tampered(_) | MediaError::BadInput(_) => {
            (StatusCode::BAD_REQUEST, "PART_INVALID")
        }
        _ => (StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL"),
    };
    err_response(status, code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{header, Request, StatusCode};
    use http_body_util::BodyExt as _;
    use tower::ServiceExt as _;
    use wxlike_platform::{AccountSessions as _, Platform, PlatformOptions};

    /// PBKDF2 轮数与平台测试一致：单测不该为此跑 10 万轮。
    const TEST_ROUNDS: u32 = 1_000;
    /// 会话 TTL：够一个测试跑完。
    const TEST_TTL_MS: u64 = 60_000;

    fn platform() -> PlatformState {
        Platform::in_memory_with(PlatformOptions {
            session_ttl_ms: TEST_TTL_MS,
            pbkdf2_rounds: TEST_ROUNDS,
            ..Default::default()
        })
        .unwrap()
        .shared()
    }

    static PG_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// 接入真实 PG 隔离环境（`WXLIKE_TEST_PG_URL`）打开平台；DSN 缺失返回 `None`
    /// 以便本地无 PG 时跳过。返回的 guard 串行化进程内 `WXLIKE_*` 环境变量改写，
    /// 必须存活到测试结束。
    fn pg_platform_with(
        options: PlatformOptions,
    ) -> Option<(PlatformState, std::sync::MutexGuard<'static, ()>)> {
        let guard = PG_ENV_LOCK.lock().unwrap();
        let url = std::env::var("WXLIKE_TEST_PG_URL").ok()?;
        if url.trim().is_empty() {
            eprintln!("skip: WXLIKE_TEST_PG_URL not set (env-gated PG integration test)");
            return None;
        }
        std::env::set_var("WXLIKE_STORAGE", "postgres");
        std::env::set_var("WXLIKE_PG_URL", &url);
        let platform =
            Platform::open_with(None, options).expect("open PG platform for media mount");
        Some((platform.shared(), guard))
    }

    fn pg_default_platform() -> Option<(PlatformState, std::sync::MutexGuard<'static, ()>)> {
        pg_platform_with(PlatformOptions {
            session_ttl_ms: TEST_TTL_MS,
            pbkdf2_rounds: TEST_ROUNDS,
            ..Default::default()
        })
    }

    /// 解析器认的就是平台 `sessions` 表：issued → 通过、吊销 → 立刻不通过。
    /// 这条是“没有第二套鉴权、也没有放行分支”的直接证据。
    #[tokio::test]
    async fn resolver_follows_the_platform_session_table() {
        let platform = platform();
        let user_id = platform.register("resolver", "pw").await.unwrap();
        let resolver = PlatformSessions::new(platform.clone());

        // 查无此 token → Ok(None)（匿名），不是 Err。
        assert_eq!(resolver.resolve("not-a-token").await.unwrap(), None);

        let token = platform
            .create_session(&user_id, TEST_TTL_MS)
            .await
            .unwrap();
        let info = resolver
            .resolve(&token)
            .await
            .unwrap()
            .expect("有效会话应解析出主体");
        assert_eq!(info.user_id, user_id);
        assert_eq!(info.audience, wxlike_api::Audience::User);

        platform.revoke_session(&token).await.unwrap();
        assert_eq!(
            resolver.resolve(&token).await.unwrap(),
            None,
            "退出登录后同一 token 必须立刻失效"
        );
    }

    /// P2-4：media 分片写入的存储类错误必须映射成 5xx（fail-closed），
    /// 不能像旧的 platform.db 回退那样把查询错误 `.ok()` 吞成 None 再落 404。
    #[tokio::test]
    async fn media_part_error_maps_storage_failure_to_5xx() {
        assert_eq!(
            media_part_error(MediaError::Internal("storage down".into())).status(),
            StatusCode::INTERNAL_SERVER_ERROR
        );
        assert_eq!(
            media_part_error(MediaError::NotFound).status(),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            media_part_error(MediaError::Forbidden).status(),
            StatusCode::FORBIDDEN
        );
    }

    /// complete 成功后必须移除整个 upload_id 会话（含其 parts 映射），且不影响其它
    /// 会话；重复 complete / 未知 id 的清理幂等不报错。
    #[tokio::test]
    async fn complete_removes_the_whole_parts_session() {
        let parts = Mutex::new(HashMap::new());
        {
            let mut map = parts.lock().unwrap();
            let mut done = PartSession::new(1_000);
            done.parts.insert(1, PartRecord { offset: 0 });
            done.parts.insert(
                2,
                PartRecord {
                    offset: 8 * 1024 * 1024,
                },
            );
            map.insert("up-done".to_string(), done);
            map.insert("up-other".to_string(), PartSession::new(1_000));
        }

        remove_completed_session(&parts, "up-done");

        let map = parts.lock().unwrap();
        assert!(
            !map.contains_key("up-done"),
            "complete 成功必须移除整个会话（含 parts）"
        );
        assert!(map.contains_key("up-other"), "其它上传会话不得被连带删除");
        drop(map);

        // 重复 complete / 未知 id 幂等：不 panic、不报错。
        remove_completed_session(&parts, "up-done");
        remove_completed_session(&parts, "missing");
        assert_eq!(parts.lock().unwrap().len(), 1);
    }

    /// 未完成上传超过 TTL 后惰性淘汰必须删掉整个会话（含已收分片记录）；恰好等于
    /// TTL 的边界不算过期（`>` 语义），未超时会话不得误删。
    #[tokio::test]
    async fn stale_incomplete_sessions_are_evicted_by_ttl() {
        let ttl_ms = 1_000i64;
        let mut sessions = HashMap::new();
        let mut stale = PartSession::new(1_000);
        stale.parts.insert(1, PartRecord { offset: 0 });
        sessions.insert("stale".to_string(), stale);
        sessions.insert("fresh".to_string(), PartSession::new(5_000));

        // now=6_000：stale 年龄 5_000 > ttl → 淘汰；fresh 年龄恰为 ttl → 保留。
        let removed = evict_expired_sessions(&mut sessions, 6_000, ttl_ms);
        assert_eq!(removed, vec!["stale".to_string()]);
        assert!(!sessions.contains_key("stale"), "死会话连同 parts 一起删除");
        assert!(sessions.contains_key("fresh"), "未超时会话不得误删");

        // 再推进 1ms，fresh 也超过 TTL。
        let removed = evict_expired_sessions(&mut sessions, 6_001, ttl_ms);
        assert_eq!(removed, vec!["fresh".to_string()]);
        assert!(sessions.is_empty());
    }

    /// 外层会话数超上限时按最旧 last_touched 驱逐；受保护的当前会话与未超限会话不得
    /// 被误删；未超限时不驱逐。
    #[tokio::test]
    async fn over_capacity_evicts_oldest_and_keeps_protected_and_fresh() {
        let max_sessions = 3usize;

        // 未超限：一个都不删。
        let mut within = HashMap::new();
        within.insert("a".to_string(), PartSession::new(1_000));
        within.insert("b".to_string(), PartSession::new(2_000));
        assert!(evict_oldest_sessions(&mut within, max_sessions, "a").is_empty());
        assert_eq!(within.len(), 2);

        // 4 个会话、上限 3：先淘汰最旧的 old-a；old-b/fresh/current 保留。
        let mut sessions = HashMap::new();
        sessions.insert("old-a".to_string(), PartSession::new(1_000));
        sessions.insert("old-b".to_string(), PartSession::new(2_000));
        sessions.insert("fresh".to_string(), PartSession::new(9_000));
        sessions.insert("current".to_string(), PartSession::new(9_500));
        let removed = evict_oldest_sessions(&mut sessions, max_sessions, "current");
        assert_eq!(removed, vec!["old-a".to_string()]);
        assert!(!sessions.contains_key("old-a"));
        assert!(
            sessions.contains_key("old-b"),
            "淘汰后仍在上限内的次旧会话保留"
        );
        assert!(sessions.contains_key("fresh"));
        assert!(
            sessions.contains_key("current"),
            "受保护的当前写入会话绝不驱逐"
        );

        // 再插入一个并超限：淘汰 current 之外最旧的 old-b；current/fresh/new 保留。
        sessions.insert("new".to_string(), PartSession::new(9_600));
        let removed = evict_oldest_sessions(&mut sessions, max_sessions, "current");
        assert_eq!(removed, vec!["old-b".to_string()]);
        assert!(sessions.contains_key("current"));
        assert!(sessions.contains_key("fresh"));
        assert!(sessions.contains_key("new"));

        // 极端：只剩受保护会话且 max=0，也不能删它（保护优先于容量）。
        let mut only_protected = HashMap::new();
        only_protected.insert("current".to_string(), PartSession::new(1));
        let removed = evict_oldest_sessions(&mut only_protected, 0, "current");
        assert!(removed.is_empty());
        assert!(only_protected.contains_key("current"));
    }

    /// 挂载后的路由真的会拒绝匿名、真的会落到 handler（oneshot，不起端口）。
    #[tokio::test]
    async fn mounted_router_gates_anonymous_and_serves_the_session_owner() {
        let Some((platform, _guard)) = pg_default_platform() else {
            return;
        };
        let (app, _service) = assemble(&platform, None).await.unwrap();
        let user_id = platform.register("mounted", "pw").await.unwrap();
        let token = platform
            .create_session(&user_id, TEST_TTL_MS)
            .await
            .unwrap();

        let anonymous = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/media/capabilities")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);

        // 错 token（查无此会话）同样 401，不得被当成匿名放行或 500。
        let wrong = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/media/capabilities")
                    .header(header::AUTHORIZATION, "Bearer not-a-real-token")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);

        let authed = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/api/v1/media/capabilities")
                    .header(header::AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(authed.status(), StatusCode::OK);
        let bytes = authed.into_body().collect().await.unwrap().to_bytes();
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        // 1 GiB 是统一上传上限承诺，落到挂载后的 app 上仍然是它。
        assert_eq!(value["max_object_bytes"], wxlike_media::GIB);
    }

    /// #683 负向回归：server 薄适配的 parts 路由（`UserSession` 提取器）必须
    /// 默认拒绝——无凭据 / 错 token 在进入 handler 前即 401，不依赖已删除的
    /// mount gate；有效用户会话才会进入业务校验（此处用不存在的 upload_id，
    /// 期望业务层 404 而非鉴权 401，证明鉴权已通过）。
    #[tokio::test]
    async fn parts_routes_default_deny_without_valid_session() {
        let Some((platform, _guard)) = pg_default_platform() else {
            return;
        };
        let (app, _service) = assemble(&platform, None).await.unwrap();
        let user_id = platform.register("parts", "pw").await.unwrap();
        let token = platform
            .create_session(&user_id, TEST_TTL_MS)
            .await
            .unwrap();

        for uri in [
            "/api/v1/uploads/up-missing/parts?part_no=1&total=1",
            "/api/v1/uploads/up-missing/parts/complete",
        ] {
            // 无凭据 → 401。
            let no_cred = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(uri)
                        .header(header::CONTENT_TYPE, "application/octet-stream")
                        .body(Body::from("x"))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                no_cred.status(),
                StatusCode::UNAUTHORIZED,
                "无凭据 {uri} 必须 401"
            );

            // 错 token → 401。
            let bad = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(uri)
                        .header(header::AUTHORIZATION, "Bearer garbage")
                        .header(header::CONTENT_TYPE, "application/octet-stream")
                        .body(Body::from("x"))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                bad.status(),
                StatusCode::UNAUTHORIZED,
                "错 token {uri} 必须 401"
            );
        }

        // 有效会话通过鉴权：parts 上传不存在的 upload_id → 业务 404（不是 401）。
        let authed = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/v1/uploads/up-missing/parts?part_no=1&total=1")
                    .header(header::AUTHORIZATION, format!("Bearer {token}"))
                    .header(header::CONTENT_TYPE, "application/octet-stream")
                    .body(Body::from("x"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            authed.status(),
            StatusCode::NOT_FOUND,
            "有效会话应进入业务层并对缺失 upload 报 404，实际 {}",
            authed.status()
        );
    }

    /// 密钥太短 = 装配失败，不降级继续跑。`normalize_options` 只把**空**密钥
    /// 换成随机值，"abc" 这种 3 字符密钥会原样留下——正是部署方手滑的样子。
    #[tokio::test]
    async fn weak_or_absent_secret_refuses_to_assemble() {
        let Some((weak, _guard)) = pg_platform_with(PlatformOptions {
            media_signing_key: "abc".into(),
            ..Default::default()
        }) else {
            return;
        };
        assert_eq!(weak.options().media_signing_key, "abc", "非空即原样保留");
        let err = assemble(&weak, None)
            .await
            .map(|(router, _service)| router)
            .expect_err("3 字节密钥不该装出 media 域");
        assert!(
            err.to_string()
                .contains(&format!("{SECRET_ENV} 未配置到至少")),
            "报错要点名 env，实际：{err}"
        );

        let Some((empty, _guard2)) = pg_platform_with(PlatformOptions {
            media_signing_key: "   ".into(),
            ..Default::default()
        }) else {
            return;
        };
        // 空白密钥由平台归一化成 32 字节随机值：装配成功，但那是"本次启动的
        // 随机密钥"，二进制入口在没配 env 时已经先拒绝启动了。
        assert_eq!(
            empty.options().media_signing_key.len(),
            MIN_SECRET_BYTES * 2
        );
        assert!(assemble(&empty, None).await.is_ok());
    }
}
