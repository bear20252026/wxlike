//! 把 media 域（`crates/features/media`）装进运行中的 server —— issue #295 / G00。
//!
//! 这个 crate 之前是"孤儿特性域"：路由与 29 条 `/api/v1` 接口都在
//! `MediaApp::router`（`crates/features/media/src/http.rs:101`），但工作区里
//! 没有任何 crate 依赖它，所以线上打不到。本模块是**组合根装配**，三条硬规矩：
//!
//! 1. **鉴权只有一条路**。`Authorization: Bearer` → `Platform::lookup_token`，
//!    读的就是 `Platform::router` 里 `Authed` 提取器读的同一张 `sessions` 表
//!    （token 存的是 `token_digest` 摘要，过期即删）。
//!    media crate 自带的 `StaticBearer` / `fixture_verifier` 在这里一次都不出现。
//! 2. **成员事实只问平台**。`AudiencePort` 落到 `may_read_conv` / `is_member` /
//!    `groups_of_user`，media 域不自己从 id 猜归属。
//! 3. **签名密钥不另起一套**。下载短期链接的 HMAC 密钥就是
//!    `PlatformOptions::media_signing_key`（由 `WXLIKE_MEDIA_SECRET` 配置），
//!    与已挂载的 `/api/media/{id}/url` 共用一把 —— 两处各配一把，早晚会有一处
//!    拿着旧 key 签新链接。
//!
//! 中间件口径与另外两个挂载域一致：平台域把 risk/audit 闸装在自己 router 内
//! （`crates/platform/src/lib.rs:505-511`，`risk_mw`/`audit_mw` 两个 mod 都是
//! 私有的，server 拿不到），视频域同理；server 顶层不套 layer。media 域自带的
//! `DefaultBodyLimit`（16 MiB = `http.rs:40 MAX_BODY_BYTES`）在
//! `MediaApp::router` 内部，挂载点不改它 —— 它与已挂载 `/api/media` 的
//! 100 MiB 是两份互不相干的上限。

// axum `Response` 本体超过 clippy `result_large_err` 的 128 字节阈值；本模块的
// 上传阻塞辅助函数/闭包以 `Result<_, Response>` 为既有错误形状，错误只在归属/坏输入
// 冷路径构造（与 `mount_common.rs` 装箱理由一致）。模块级定向豁免该 lint，不影响其它
// clippy 规则，也不改运行时类型/行为。
#![allow(clippy::result_large_err)]

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::body::{Body, Bytes};
use axum::extract::{Extension, Path, Query, State};
use axum::http::StatusCode;
use axum::middleware::from_fn_with_state;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::Digest as _;
use wxlike_media::http::MediaApp;
use wxlike_media::{AudiencePort, MediaConfig, MediaError, MediaService};
use wxlike_platform::{ConversationAccess, GroupMembership, PlatformState};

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

impl AudiencePort for PlatformAudience {
    fn may_read_conversation(&self, user_id: &str, conv_id: &str) -> bool {
        // 规则只有一份（审计第 5 轮的挂账就是"两处各写一遍迟早漂移"）。
        self.0.may_read_conv(user_id, conv_id)
    }

    fn may_read_group(&self, user_id: &str, group_id: &str) -> bool {
        self.0.is_member(group_id, user_id).unwrap_or(false)
    }

    fn visible_groups(&self, user_id: &str) -> Vec<String> {
        self.0.groups_of_user(user_id).unwrap_or_default()
    }
    // `visible_conversations` 故意留 trait 默认（空集）：直聊成员关系没有按用户
    // 索引，只能全表扫 `store.list_conversations()`（server 侧已有
    // `MAX_DIRECT_CONV_SCAN` 挂账）。空集的含义是"文件中心不投影别人的共享文件"
    // ——宁可少显示，不泄露。等 G03 给出按用户的会话查询再接上。
}

// Q-24 / IR-074：media mount 鉴权闸门（登记表 + 运行时判定 + 路径匹配）抽到
// `media_mount/gate.rs`，保持「鉴权单一实现点」；本模块只做路由装配与 parts 适配。
mod gate;
// 生产装配只用到闸门函数；登记表 / 枚举 / 匹配器仅本文件 `mod tests` 引用，
// 故在测试模块内显式 `use super::gate::{...}`，避免 lib 构建出现未用导入。
use gate::media_session_gate;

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
pub fn assemble(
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
    if crate::non_empty_env(SECRET_ENV).is_none() {
        // 到这里的只有测试与 WXLIKE_DEV_INSECURE=1 的开发进程：
        // 二进制的 `check_secrets` 会在缺 env 时先拒绝启动（server/src/main.rs）。
        tracing::warn!(
            "{SECRET_ENV} 未设置：media 下载链接用本次启动的随机密钥签名，\
             重启即失效、多实例互不认（只允许开发/CI 走到这里）"
        );
    }
    let config = MediaConfig::new(object_root(db_path)).with_signing_key(secret.as_bytes());
    let service = Arc::new(MediaService::open(
        config,
        db_path,
        Arc::new(PlatformAudience::new(platform.clone())),
    )?);
    // G05/手机端分片上传：media crate 自带顺序流式 `/api/v1/uploads/{id}/chunks`
    // （PUT + offset）；手机 FFI `media.upload.part` 目标是 part_no 语义的
    // `POST /api/v1/uploads/{id}/parts`。这里在同一 MediaService 上挂薄适配路由，
    // 真实字节仍走 `upload_chunk`（同一暂存目录、同一 complete 清单与发布逻辑）。
    let parts_state = PartsState {
        media: service.clone(),
        parts: Arc::new(Mutex::new(HashMap::new())),
    };
    let parts_router = Router::new()
        .route("/api/v1/uploads/{upload_id}/parts", post(upload_part))
        .route(
            "/api/v1/uploads/{upload_id}/parts/complete",
            post(complete_parts),
        )
        .with_state(parts_state);
    let router = MediaApp::new(
        Arc::clone(&service),
        Arc::new(PlatformSessions::new(platform.clone())),
    )
    .router()
    .merge(parts_router)
    // Q-24：mount 级统一鉴权闸门（默认拒绝 + 显式等价白名单），包住 media crate
    // 路由与本文件 parts 适配路由；匿名会话请求在进入任何 handler 前被 401。
    .layer(from_fn_with_state(platform.clone(), media_session_gate));
    Ok((router, service))
}

/// 对象根目录：优先 `WXLIKE_MEDIA_DIR`（与已挂载的 `/api/media` 同一份配置，
/// 见 `crates/platform/src/media.rs:756`），没配则与库同级 `media/`；
/// 内存库走唯一临时目录 —— 与 video/search 的 sidecar 惯例一致，测试不会
/// 写进工作目录。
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

/// `POST /api/v1/uploads/{upload_id}/parts`（会话鉴权）。
///
/// actor 由 [`media_session_gate`] 校验会话后通过 `Extension<String>` 注入；
/// 匿名请求在闸门即被 401，到不了本 handler（Q-24 单一鉴权实现点）。
async fn upload_part(
    State(state): State<PartsState>,
    Extension(actor): Extension<String>,
    Path(upload_id): Path<String>,
    Query(q): Query<PartQuery>,
    body: Body,
) -> Response {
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
    let ran = tokio::task::spawn_blocking(move || {
        upload_part_blocking(UploadPartInput {
            media: &media,
            parts: &parts_map,
            upload_id: &id,
            actor: &actor,
            part_no,
            total,
            bytes: &bytes,
            sha256: sha256.as_deref(),
        })
    })
    .await;
    match ran {
        Ok(Ok(v)) => (StatusCode::OK, Json(v)).into_response(),
        Ok(Err(r)) => r,
        Err(_) => err_response(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL"),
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

fn upload_part_blocking(input: UploadPartInput<'_>) -> Result<Value, Response> {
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
    let status = match media.upload_status(actor, upload_id) {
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

    let progress = match media.upload_chunk(actor, upload_id, offset, bytes, sha256) {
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

/// `POST /api/v1/uploads/{upload_id}/parts/complete`（会话鉴权）：part 协议的
/// 完成端点，复用 media 服务的 `upload_complete`（分片齐全 + 总大小 + 摘要校验）。
/// 不齐时 media 服务返回 Conflict，这里映射为稳定码 `UPLOAD_INCOMPLETE`（409）。
async fn complete_parts(
    State(state): State<PartsState>,
    Extension(actor): Extension<String>,
    Path(upload_id): Path<String>,
    body: Bytes,
) -> Response {
    let digest = parse_json(&body)
        .and_then(|v| v.get("digest").and_then(|d| d.as_str()).map(str::to_string));
    let media = state.media.clone();
    let parts = state.parts.clone();
    let id = upload_id.clone();
    let ran = tokio::task::spawn_blocking(move || {
        match media.upload_complete(&actor, &id, digest.as_deref()) {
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
    })
    .await;
    match ran {
        Ok(Ok(v)) => (StatusCode::OK, Json(v)).into_response(),
        Ok(Err(r)) => r,
        Err(_) => err_response(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL"),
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
    use super::gate::{pattern_matches, MountAuth, MEDIA_MOUNT_ROUTES};
    use super::*;
    use axum::body::Body;
    use axum::http::{header, HeaderMap, Request, StatusCode};
    use http_body_util::BodyExt as _;
    use tower::ServiceExt as _;
    use wxlike_media::http::SessionVerifier as _;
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

    fn bearer(token: &str) -> HeaderMap {
        let mut h = HeaderMap::new();
        h.insert(
            header::AUTHORIZATION,
            format!("Bearer {token}").parse().unwrap(),
        );
        h
    }

    /// 校验器认的就是平台 `sessions` 表： issued → 通过、吊销 → 立刻不通过。
    /// 这条是"没有第二套鉴权、也没有放行分支"的直接证据。
    #[test]
    fn verifier_follows_the_platform_session_table() {
        let platform = platform();
        let user_id = platform.register("verifier", "pw").unwrap();
        let verifier = PlatformSessions::new(platform.clone());

        assert_eq!(verifier.verify(&HeaderMap::new()), None, "匿名绝不该有主体");
        assert_eq!(verifier.verify(&bearer("not-a-token")), None);

        let token = platform.create_session(&user_id, TEST_TTL_MS).unwrap();
        assert_eq!(
            verifier.verify(&bearer(&token)).as_deref(),
            Some(user_id.as_str())
        );

        platform.revoke_session(&token).unwrap();
        assert_eq!(
            verifier.verify(&bearer(&token)),
            None,
            "退出登录后同一 token 必须立刻失效"
        );
    }

    /// P2-4：media 分片写入的存储类错误必须映射成 5xx（fail-closed），
    /// 不能像旧的 platform.db 回退那样把查询错误 `.ok()` 吞成 None 再落 404。
    #[test]
    fn media_part_error_maps_storage_failure_to_5xx() {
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
    #[test]
    fn complete_removes_the_whole_parts_session() {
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
    #[test]
    fn stale_incomplete_sessions_are_evicted_by_ttl() {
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
    #[test]
    fn over_capacity_evicts_oldest_and_keeps_protected_and_fresh() {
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
        let platform = platform();
        let (app, _service) = assemble(&platform, None).unwrap();
        let user_id = platform.register("mounted", "pw").unwrap();
        let token = platform.create_session(&user_id, TEST_TTL_MS).unwrap();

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
        // 1 GiB 是 G04 的能力承诺，落到挂载后的 app 上仍然是它。
        assert_eq!(value["max_object_bytes"], wxlike_media::GIB);
    }

    /// 密钥太短 = 装配失败，不降级继续跑。`normalize_options` 只把**空**密钥
    /// 换成随机值，"abc" 这种 3 字符密钥会原样留下——正是部署方手滑的样子。
    #[test]
    fn weak_or_absent_secret_refuses_to_assemble() {
        let weak = Platform::in_memory_with(PlatformOptions {
            media_signing_key: "abc".into(),
            ..Default::default()
        })
        .unwrap()
        .shared();
        assert_eq!(weak.options().media_signing_key, "abc", "非空即原样保留");
        let err = assemble(&weak, None)
            .map(|(router, _service)| router)
            .expect_err("3 字节密钥不该装出 media 域");
        assert!(
            err.to_string()
                .contains(&format!("{SECRET_ENV} 未配置到至少")),
            "报错要点名 env，实际：{err}"
        );

        let empty = Platform::in_memory_with(PlatformOptions {
            media_signing_key: "   ".into(),
            ..Default::default()
        })
        .unwrap()
        .shared();
        // 空白密钥由平台归一化成 32 字节随机值：装配成功，但那是"本次启动的
        // 随机密钥"，二进制入口在没配 env 时已经先拒绝启动了。
        assert_eq!(
            empty.options().media_signing_key.len(),
            MIN_SECRET_BYTES * 2
        );
        assert!(assemble(&empty, None).is_ok());
    }

    /// 登记表里的等价能力路由只有对象下载 URL：同前缀的 access/revoke 管理动作、
    /// 其它方法、其它路径都必须仍是会话态（闸门按登记表判定，无默认放行）。
    #[test]
    fn equivalent_capability_is_only_the_download_url() {
        // 每条登记都必须写明方法/路径，且鉴权类别合法。
        for spec in MEDIA_MOUNT_ROUTES {
            assert!(!spec.method.is_empty(), "登记项必须写明方法");
            assert!(!spec.path.is_empty(), "登记项必须写明路径");
            assert!(
                matches!(
                    spec.auth,
                    MountAuth::Session | MountAuth::EquivalentCapability
                ),
                "鉴权类别必须是 Session/EquivalentCapability"
            );
        }
        let download = MEDIA_MOUNT_ROUTES
            .iter()
            .find(|s| s.path == "/api/v1/objects/{id}")
            .expect("下载路由必须登记");
        assert_eq!(download.method, "GET");
        assert!(matches!(download.auth, MountAuth::EquivalentCapability));

        // 同前缀管理动作是会话态，不能被当成等价能力 URL。
        for p in [
            "/api/v1/objects/abc123/access",
            "/api/v1/objects/abc123/revoke",
        ] {
            let matched = MEDIA_MOUNT_ROUTES
                .iter()
                .find(|s| s.method == "POST" && pattern_matches(s.path, p));
            assert!(
                matched.is_some_and(|s| matches!(s.auth, MountAuth::Session)),
                "{p} 必须是会话态管理动作"
            );
        }
        // 段数不同的占位符不会误匹配。
        assert!(pattern_matches(
            "/api/v1/objects/{id}",
            "/api/v1/objects/abc123"
        ));
        assert!(!pattern_matches(
            "/api/v1/objects/{id}",
            "/api/v1/objects/abc/extra"
        ));
    }

    /// Q-24 覆盖率锁定：遍历 media crate 的 `.route(...)` 注册点，逐条要求在
    /// [`MEDIA_MOUNT_ROUTES`] 登记鉴权来源；反向也要求登记项在源码真实存在，
    /// 防止登记漂移/拼写错误。server 薄适配的两条 parts 路由在本文件注册。
    #[test]
    fn registry_covers_every_media_crate_registration_point() {
        let manifest = env!("CARGO_MANIFEST_DIR");
        let http_rs =
            std::fs::read_to_string(format!("{manifest}/../crates/features/media/src/http.rs"))
                .expect("read crates/features/media/src/http.rs");
        let registered = scan_route_registrations(&http_rs);

        // 登记无重复。
        let mut seen = std::collections::BTreeSet::new();
        for spec in MEDIA_MOUNT_ROUTES {
            let key = (spec.method, spec.path);
            assert!(seen.insert(key), "MEDIA_MOUNT_ROUTES 重复登记 {key:?}");
            assert!(
                matches!(
                    spec.auth,
                    MountAuth::Session | MountAuth::EquivalentCapability
                ),
                "登记项鉴权类别非法：{} {}",
                spec.method,
                spec.path
            );
        }

        let registry: std::collections::BTreeSet<(String, String)> = MEDIA_MOUNT_ROUTES
            .iter()
            .map(|r| (r.method.to_string(), r.path.to_string()))
            .collect();

        // 正向：media crate 每个注册点都被登记（漏登记即红）。
        for (method, path) in &registered {
            assert!(
                registry.contains(&(method.clone(), path.clone())),
                "media crate 注册点 {method} {path} 未在 MEDIA_MOUNT_ROUTES 登记鉴权来源"
            );
        }

        // 反向：登记的 media crate 路由必须真实存在（parts 两条是 server 薄适配）。
        for spec in MEDIA_MOUNT_ROUTES
            .iter()
            .filter(|r| !r.path.contains("{upload_id}"))
        {
            assert!(
                registered.contains(&(spec.method.to_string(), spec.path.to_string())),
                "登记的 {} {} 在 media crate 注册点不存在（拼写/漂移）",
                spec.method,
                spec.path
            );
        }

        // server 薄适配两条 parts 路由确实在本文件注册。
        let own = std::fs::read_to_string(format!("{manifest}/src/media_mount.rs"))
            .expect("read server/src/media_mount.rs");
        assert!(own.contains(".route(\"/api/v1/uploads/{upload_id}/parts\""));
        assert!(own.contains("/api/v1/uploads/{upload_id}/parts/complete"));
    }

    /// 运行时负向探测：匿名打每条 mount 路由——session 路由必须被闸门 401
    /// （稳定错误形状 `{"error":"UNAUTHORIZED"}`）；唯一等价白名单的下载路由
    /// 在无能力凭据时也不得成功（handler 内部 HMAC/share 校验兜底）。
    #[tokio::test]
    async fn every_mount_route_rejects_anonymous_unless_equivalent_capability() {
        let platform = platform();
        let (app, _service) = assemble(&platform, None).unwrap();

        for spec in MEDIA_MOUNT_ROUTES {
            let uri = concretize_path(spec.path);
            let resp = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method(spec.method)
                        .uri(uri)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            if matches!(spec.auth, MountAuth::Session) {
                assert_eq!(
                    resp.status(),
                    StatusCode::UNAUTHORIZED,
                    "匿名 {} {} 必须被 mount 闸门拒绝",
                    spec.method,
                    spec.path
                );
                let bytes = resp.into_body().collect().await.unwrap().to_bytes();
                let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
                assert_eq!(
                    value["error"], "UNAUTHORIZED",
                    "{} {} 闸门错误形状",
                    spec.method, spec.path
                );
            } else {
                assert!(
                    !resp.status().is_success(),
                    "等价鉴权路由 {} {} 匿名无能力凭据不得成功",
                    spec.method,
                    spec.path
                );
            }
        }
    }

    /// 把路由模式里的 `{param}` 替换成具体段，供 oneshot 探测。
    fn concretize_path(pattern: &str) -> String {
        let mut out = String::with_capacity(pattern.len());
        let mut in_param = false;
        for c in pattern.chars() {
            match c {
                '{' => in_param = true,
                '}' => {
                    in_param = false;
                    out.push_str("0000000000000000");
                }
                _ if !in_param => out.push(c),
                _ => {}
            }
        }
        out
    }

    /// 扫描 media crate `http.rs` 里所有 `.route("path", get/post/...)` 注册点，
    /// 返回 `(方法大写, 路径)`。支持链式多方法（`patch(x).delete(y)`）与多行写法。
    fn scan_route_registrations(src: &str) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let needle = ".route(";
        let mut search_from = 0;
        while let Some(rel) = src[search_from..].find(needle) {
            let marker = search_from + rel;
            let after_marker = marker + needle.len();
            let Some(q1) = src[after_marker..].find('"') else {
                search_from = after_marker;
                continue;
            };
            let path_start = after_marker + q1 + 1;
            let Some(q2) = src[path_start..].find('"') else {
                search_from = after_marker;
                continue;
            };
            let path = src[path_start..path_start + q2].to_string();
            let seg_start = path_start + q2 + 1;
            // 深度计数找到与 `.route(` 配对的右括号。
            let mut depth = 1i32;
            let mut seg_end = seg_start;
            let bytes = src.as_bytes();
            while seg_end < src.len() && depth > 0 {
                match bytes[seg_end] {
                    b'(' => depth += 1,
                    b')' => depth -= 1,
                    _ => {}
                }
                seg_end += 1;
            }
            let segment = &src[seg_start..seg_end];
            for method in ["get", "post", "put", "patch", "delete"] {
                if segment.contains(&format!("{method}(")) {
                    out.push((method.to_uppercase(), path.clone()));
                }
            }
            search_from = seg_end;
        }
        out
    }
}
