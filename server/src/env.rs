//! 环境变量与基础设施构建：平台选项、MQ 路由、搜索索引、视频域状态/策略。
//!
//! 从原 `server/src/lib.rs` 按职责拆出；`non_empty_env`/`sidecar_dir` 经
//! `pub(crate) use` 留在 crate 根，供既有 `*_mount.rs` 以 `crate::` 引用。

use std::sync::Arc;

use wxlike_api::client_ip::TrustedProxyConfig;
use wxlike_api::AppSecrets;
use wxlike_core::Store;
use wxlike_platform::{AccountSessionsAsync, PlatformState};

use crate::media_mount;

/// 视频域的存储与策略（控制面认证/配额/回调白名单归 issue #7 #8）。
///
/// 忘了装认证器的后果是"视频控制面不可用"，不是"谁都能用"——
/// 所以这一句留在组合根里，而不是塞进 `wxlike_video` 的默认值。
///
/// #684 3B-3c：`video_pg=Some`（PG 后端）时把原生 async PG 仓储挂进
/// [`wxlike_video::VideoStore`]，视频元数据三表走 PG；`None` 表示组合根尚未注入
/// PG 仓储，触及元数据三表的方法会显式报错（不存在本地 SQLite 回退）。对象二进制
/// （源文件/HLS/缩略图）始终留在本地盘或对象存储，不随元数据迁移。
pub(crate) fn build_video_state(
    db_path: Option<&str>,
    platform: &PlatformState,
    secrets: &AppSecrets,
    video_pg: Option<&wxlike_video::PgVideo>,
) -> wxlike_video::VideoState {
    let mut store = wxlike_video::VideoStore::new(sidecar_dir(db_path, "video"))
        .with_policy(video_policy_from_env(platform.clone(), secrets));
    if let Some(pg) = video_pg {
        store = store.with_pg(pg.clone());
    }
    wxlike_video::VideoState { store }
}

/// 开发/测试路径的密钥加载：`start_stack` 默认（未由 binary 注入严格 secrets）与
/// 各 mount 兼容包装使用。生产 binary 在 `run()` 严格调用 `AppSecrets::from_env()`
/// 后经 `start_stack_with_secrets` 显式注入，不再重复读 env。
pub(crate) fn dev_secrets() -> anyhow::Result<Arc<AppSecrets>> {
    Ok(Arc::new(
        AppSecrets::from_env_dev_allow_missing().map_err(|err| anyhow::anyhow!("{err}"))?,
    ))
}

pub(crate) fn resolve_stack_secrets(
    supplied: Option<Arc<AppSecrets>>,
) -> anyhow::Result<Arc<AppSecrets>> {
    match supplied {
        Some(secrets) => Ok(secrets),
        None => dev_secrets(),
    }
}

/// 平台选项：三条凭据都**没有公开默认值**。
///
/// 推流密钥没配就随机生成（重启后旧 token 失效，可接受——它本来就是短期的）；
/// 管理面与视频回调没配就是**关闭**，不是"放行"。默认值等于把这三件事一起敞开。
///
/// `WXLIKE_MEDIA_SECRET` 此前只是 `PlatformOptions::media_signing_key` 的
/// **文档承诺**（`crates/platform/src/lib.rs` 写着"多实例部署必须用它配成
/// 同一个值"），全仓 grep 零命中 = 从来没人读过它。#683 后 platform 私有
/// `/api/media/{id}/url` 已删除，该密钥由 server 组合根 `media_mount` 从
/// `PlatformOptions` 读出，作为统一 media v1 域
/// （`POST /api/v1/objects/{id}/access` 签发的签名下载 URL）的签名密钥。
pub(crate) fn platform_options_from_env(secrets: &AppSecrets) -> wxlike_platform::PlatformOptions {
    let mut options = wxlike_platform::PlatformOptions::default();
    if secrets.live_ingest_secret.is_empty() {
        options.live_ingest_secret = wxlike_platform::random_hex(32);
        tracing::warn!(
            "WXLIKE_LIVE_INGEST_SECRET 未设置：已生成本次启动的随机密钥（重启后旧推流 token 失效）"
        );
    } else {
        options.live_ingest_secret = secrets.live_ingest_secret.clone();
    }
    // 空 = 交给平台 `normalize_options` 随机化；短密钥由
    // `media_mount::assemble` 拒绝装配（见 media_mount.rs）。
    if secrets.media_secret.is_empty() {
        tracing::warn!(
            "{env} 未设置：media 域用本次启动的随机密钥签名，重启即失效、多实例互不认（只允许开发/CI 走到这里）",
            env = media_mount::SECRET_ENV
        );
    }
    options.media_signing_key = secrets.media_secret.clone();
    options.admin_token = secrets.admin_token.clone();
    options.video_callback_token = secrets.video_callback_token.clone();
    options
}

/// 读一个"配了就用、没配就是 `None`"的环境变量；空串与纯空白算没配。
pub(crate) fn non_empty_env(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// #680 PR-B：受信代理配置（`TrustedClientIp` 提取器的运行时来源）。
///
/// * 默认关闭：`WXLIKE_TRUST_PROXY` 未显式等于 `1` 时返回 [`TrustedProxyConfig::default`]
///   （`trust_proxy=false`），XFF 一律忽略，只认 socket peer；
/// * `WXLIKE_TRUST_PROXY=1` 显式开启，`WXLIKE_TRUSTED_PROXY_CIDRS` 为逗号分隔 CIDR；
/// * 开启但 CIDR 为空 = 不信任任何代理（`trust_proxy=true` 但白名单为空，
///   运行时永不命中），并打印 warn，而不是静默当成"信任所有代理"；
/// * 任一 CIDR 非法 = 启动失败（错误上抛，绝不静默放宽白名单）。
pub(crate) fn trusted_proxy_config_from_env() -> anyhow::Result<TrustedProxyConfig> {
    let enabled = std::env::var("WXLIKE_TRUST_PROXY").as_deref() == Ok("1");
    if !enabled {
        return Ok(TrustedProxyConfig::default());
    }
    let raw = std::env::var("WXLIKE_TRUSTED_PROXY_CIDRS").unwrap_or_default();
    let cidrs: Vec<String> = raw
        .split(',')
        .map(str::trim)
        .filter(|segment| !segment.is_empty())
        .map(str::to_string)
        .collect();
    if cidrs.is_empty() {
        tracing::warn!(
            "WXLIKE_TRUST_PROXY=1 但 WXLIKE_TRUSTED_PROXY_CIDRS 为空：不采信任何 X-Forwarded-For，仅使用 socket peer"
        );
        return Ok(TrustedProxyConfig {
            trust_proxy: true,
            trusted_cidrs: Vec::new(),
        });
    }
    TrustedProxyConfig::from_cidr_strings(true, &cidrs)
        .map_err(|err| anyhow::anyhow!("WXLIKE_TRUSTED_PROXY_CIDRS 含非法 CIDR，拒绝启动: {err}"))
}

/// 与数据库同级的子目录（`<db 所在目录>/<name>`）；内存库给一个唯一临时目录。
///
/// 两处（搜索索引、视频对象）原本各写了一遍"pop 再 join"，改动时容易只改一处。
pub(crate) fn sidecar_dir(db_path: Option<&str>, name: &str) -> std::path::PathBuf {
    match db_path {
        Some(path) => {
            let mut dir = std::path::PathBuf::from(path);
            dir.pop();
            dir.join(name)
        }
        None => {
            static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            std::env::temp_dir().join(format!(
                "wxlike-{name}-{}-{}-{}",
                std::process::id(),
                wxlike_core::types::now_ms(),
                SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ))
        }
    }
}

/// 打开搜索索引，并把写侧挂到 store 的 append 监听上。
///
/// 读侧**不静默降级到内存索引**：那会让搜索"看着能用、结果全空"，与写侧
/// 刻意返回错误而不是 panic 的策略矛盾。索引打不开就是配置/磁盘问题，必须
/// 启动失败。
/// 查询端索引：探测到旧 schema 时删除重建（索引是可弃投影），其它错误显式上抛。
fn open_search_query(
    search_dir: &std::path::Path,
) -> anyhow::Result<Arc<wxlike_search::SearchIndex>> {
    match wxlike_search::SearchIndex::open_query(search_dir) {
        Ok(index) => Ok(Arc::new(index)),
        Err(err) if err.to_string().contains("legacy index schema") => {
            rebuild_legacy_search_index(search_dir)
        }
        Err(e) => Err(anyhow::anyhow!(
            "open tantivy query index at {search_dir:?}: {e}"
        )),
    }
}

/// 旧 schema 索引迁移：先回填旧文档到临时新索引并原子切换，绝不清空历史。
fn rebuild_legacy_search_index(
    search_dir: &std::path::Path,
) -> anyhow::Result<Arc<wxlike_search::SearchIndex>> {
    tracing::warn!(
        dir = ?search_dir,
        "legacy tantivy search-index schema detected; backfilling into new index before swap"
    );
    let migrated = wxlike_search::migrate_legacy_index(search_dir).map_err(|e| {
        anyhow::anyhow!("migrate legacy tantivy query index at {search_dir:?}: {e}")
    })?;
    let rebuilt = wxlike_search::SearchIndex::open_query(search_dir)
        .map_err(|e| anyhow::anyhow!("open tantivy query index at {search_dir:?}: {e}"))?;
    tracing::info!(
        dir = ?search_dir,
        docs = migrated,
        "legacy tantivy search index migrated"
    );
    Ok(Arc::new(rebuilt))
}

/// 写侧 append/withdraw 监听器：新消息按预览行提交 upsert；撤回成功由
/// `Store::withdraw` -> `on_withdraw` 触发，提交索引删除墓碑（按原消息 seq），
/// 使撤回后原文词项不再残留于 Tantivy（不只是查询时过滤）。
struct SearchIndexer {
    handle: wxlike_search::IndexerHandle,
}

impl wxlike_core::store::AppendListener for SearchIndexer {
    fn on_append(&self, conv_id: &str, seq: i64, env: &wxlike_core::Envelope) {
        // searchable text = the preview line (all kinds have one);
        // recall filtering happens at query time against the store
        let text = env.body.preview_text();
        if text.trim().is_empty() {
            return;
        }
        if let Err(err) = self.handle.submit(conv_id, seq, &env.sender, text) {
            // 有界通道背压/线程退出不能静默吞掉：显式记录被拒的索引更新。
            eprintln!("[search] index upsert rejected for {conv_id}:{seq}: {err}");
        }
    }

    fn on_withdraw(&self, conv_id: &str, seq: i64) {
        if let Err(err) = self.handle.submit_delete_message(conv_id, seq) {
            // 撤回删除被拒（队列满/线程退出）必须显式记录；查询时仍会复核撤回。
            eprintln!("[search] recall delete submit failed for {conv_id}:{seq}: {err}");
        }
    }
}

/// 打开节点本地 Tantivy 搜索索引，并把写侧挂到 store 的 append 监听上。
///
/// **仅 SQLite 消息后端使用**（#684 3B-3g）：PG 模式消息搜索走 M039 归档表原生
/// ILIKE 投影（`PgArchiveMessageSearch`），组合根**不得**在 PG 模式调用本函数建立/挂载
/// 本地 Tantivy——那会静默写节点本地索引、与 PG 归档真相脱节且多实例不一致。
///
/// 读侧**不静默降级到内存索引**：那会让搜索"看着能用、结果全空"，与写侧
/// 刻意返回错误而不是 panic 的策略矛盾。索引打不开就是配置/磁盘问题，必须
/// 启动失败。
/// 查询端索引：探测到旧 schema 时删除重建（索引是可弃投影），其它错误显式上抛。
pub(crate) fn build_search(
    db_path: Option<&str>,
    store: &Store,
) -> anyhow::Result<Arc<wxlike_search::SearchIndex>> {
    // P3 ADR-22: the Tantivy writer runs in its own thread (commit/fsync off the
    // gateway path — blocking the hub on a search commit stalled deliveries in
    // testing); the query side is a read-only replica whose reader reloads
    // before each search, so a committed batch is visible.
    let search_dir = sidecar_dir(db_path, "search-index");
    // 旧版索引（带 stored text、无 doc_key）在探测到旧 schema 时先回填历史
    // 文档到新索引并原子切换，避免存量部署升级后丢历史或静默清空。
    let search = open_search_query(&search_dir)?;
    // the writer thread owns its own index instance on the same directory
    // (tantivy allows exactly one writer per directory)
    let writer_index = wxlike_search::SearchIndex::open_writer(&search_dir)
        .map_err(|e| anyhow::anyhow!("open tantivy writer at {search_dir:?}: {e}"))?;
    store.set_append_listener(Arc::new(SearchIndexer {
        handle: wxlike_search::IndexerHandle::spawn(writer_index),
    }));
    Ok(search)
}

/// 视频控制面的认证器：**平台会话表就是真相**。
///
/// 与 hub 的 `SessionAuth` 同一份凭据、同一个 `lookup_token`——视频面不该有
/// 第二套"谁能上传"的答案。认 `Authorization: Bearer <token>`。
struct SessionVideoAuth {
    platform: PlatformState,
}

#[async_trait::async_trait]
impl wxlike_video::VideoAuth for SessionVideoAuth {
    async fn caller(&self, headers: &axum::http::HeaderMap) -> Option<String> {
        let token = headers
            .get(axum::http::header::AUTHORIZATION)?
            .to_str()
            .ok()?
            .strip_prefix("Bearer ")?
            .trim();
        if token.is_empty() {
            return None;
        }
        match self.platform.clone().lookup_token_async(token).await {
            Ok(found) => found,
            Err(err) => {
                // 库坏了不等于"凭据有效"：拒绝并留日志（与 hub 同一约定）
                tracing::error!(error = %err, "lookup_token_async failed during video auth");
                None
            }
        }
    }
}

/// 视频控制面策略：认证器 + 回调白名单（都是运维配置，不是用户输入）。
///
/// - `WXLIKE_VIDEO_CALLBACK_ALLOW=host1,host2`：允许客户端把回调发到这些主机。
///   **不配就是不允许**——回调是服务端发起的出站请求，默认放开等于把内网
///   探测能力借给任何能提交作业的人。
/// - `WXLIKE_VIDEO_CALLBACK_ALLOW_PRIVATE=1`：额外允许私网/回环目标（本地联调）。
fn video_policy_from_env(
    platform: PlatformState,
    secrets: &AppSecrets,
) -> wxlike_video::VideoPolicy {
    let hosts: Vec<String> = non_empty_env("WXLIKE_VIDEO_CALLBACK_ALLOW")
        .map(|raw| {
            raw.split(',')
                .map(|h| h.trim().to_string())
                .filter(|h| !h.is_empty())
                .collect()
        })
        .unwrap_or_default();
    let callbacks = wxlike_video::CallbackPolicy::allow_hosts(hosts)
        .allow_private(non_empty_env("WXLIKE_VIDEO_CALLBACK_ALLOW_PRIVATE").as_deref() == Some("1"))
        // 与平台侧的 `/api/video/callback` 用同一个共享令牌：不配对配置的话
        // 回调会一直 401（平台侧"未配置令牌 = 接口关闭"）。
        .with_token(secrets.video_callback_token.clone());
    wxlike_video::VideoPolicy::default()
        .with_auth(std::sync::Arc::new(SessionVideoAuth { platform }))
        .with_callbacks(callbacks)
}

/// The NatsRoutes table shares the backend's JetStream context.
#[cfg(feature = "nats")]
fn mq_context(mq: &wxlike_mq::nats_backend::NatsMq) -> async_nats::jetstream::Context {
    mq.context()
}

/// `WXLIKE_MQ_MAX_BACKLOG` 的解析规则：空值/非数字/0 都退回默认值。
///
/// 单独抽出来是为了跟 `redis` feature 解耦：默认构建（没有 redis）也要能编译
/// 并单测这段规则，否则覆盖率门槛会把这几行判成“改动未被插桩”。
#[cfg_attr(not(feature = "redis"), allow(dead_code))]
fn mq_max_backlog_from(raw: Option<&str>, default: u64) -> u64 {
    raw.and_then(|value| value.trim().parse::<u64>().ok())
        .filter(|n| *n > 0)
        .unwrap_or(default)
}

pub(crate) async fn build_mq_router(mq_mode: &str) -> anyhow::Result<wxlike_mq::MqRouter> {
    match mq_mode {
        "memory" => {
            let mq = Arc::new(wxlike_mq::memory::MemoryMq::new());
            let routes = wxlike_mq::memory::MemoryRoutes::new();
            Ok(wxlike_mq::MqRouter::new(mq, routes))
        }
        "redis" => {
            #[cfg(feature = "redis")]
            {
                let url = std::env::var("WXLIKE_REDIS_URL")
                    .unwrap_or_else(|_| "redis://127.0.0.1:6379".into());
                // H-35：所有 hub 队列的合计额度。超了就让 `publish` 直接失败，
                // 由发送方承受背压；绝不靠裁剪已有条目腾地方。
                let max_backlog = mq_max_backlog_from(
                    std::env::var("WXLIKE_MQ_MAX_BACKLOG").ok().as_deref(),
                    wxlike_mq::streams::DEFAULT_MAX_BACKLOG,
                );
                // Streams, not lists: entries stay pending until the hub has
                // delivered them, and the reclaim patrol recovers what a dead
                // hub left in flight.
                let streams =
                    wxlike_mq::streams::RedisStreamsMq::connect(&url, Some(&url_consumer(&url)))?
                        .with_timeouts(5_000, wxlike_net::DEFAULT_CLAIM_IDLE_MS)
                        .with_backlog_budget(max_backlog);
                let streams = Arc::new(streams);
                let routes = Arc::new(wxlike_mq::redis_backend::RedisRoutes::connect(&url)?);
                Ok(wxlike_mq::MqRouter::with_reliable(
                    streams.clone(),
                    routes,
                    streams,
                ))
            }
            #[cfg(not(feature = "redis"))]
            {
                anyhow::bail!("server built without --features redis; rebuild with: cargo build -p wxlike-server --features redis")
            }
        }
        "nats" => {
            #[cfg(feature = "nats")]
            {
                let url =
                    std::env::var("NATS_URL").unwrap_or_else(|_| "nats://127.0.0.1:4222".into());
                let mq = Arc::new(wxlike_mq::nats_backend::NatsMq::connect(&url).await?);
                let routes =
                    Arc::new(wxlike_mq::nats_backend::NatsRoutes::connect(&mq_context(&mq)).await?);
                Ok(wxlike_mq::MqRouter::with_reliable(mq.clone(), routes, mq))
            }
            #[cfg(not(feature = "nats"))]
            {
                anyhow::bail!("server built without --features nats; rebuild with: cargo build -p wxlike-server --features nats")
            }
        }
        other => anyhow::bail!("unknown mq mode '{other}' (memory|redis|nats)"),
    }
}

/// Consumer identity per Redis database, so two hubs on one Redis are
/// distinguishable in XPENDING output.
///
/// AR-2/H-10 (audit round 4): the URL itself is deliberately NOT part of the
/// name — Redis connection strings carry the password (`redis://:pw@host`),
/// and consumer names surface in XINFO CONSUMERS / XPENDING output and slow
/// logs. A short SHA-8 of the URL keeps per-database distinctness without
/// ever printing the credentials.
#[cfg(feature = "redis")]
fn url_consumer(url: &str) -> String {
    use sha2::{Digest as _, Sha256};
    let hash = hex::encode(&Sha256::digest(url.as_bytes())[..4]);
    format!("hub-{hash}-pid-{}", std::process::id())
}

#[cfg(test)]
mod mq_budget_tests {
    use super::mq_max_backlog_from;

    #[tokio::test]
    async fn backlog_env_falls_back_to_the_default() {
        assert_eq!(mq_max_backlog_from(None, 200_000), 200_000);
        // 空串、纯空白、非数字、0 都算“没配”，不能把预算配成 0 把发送全禁掉
        assert_eq!(mq_max_backlog_from(Some(""), 200_000), 200_000);
        assert_eq!(mq_max_backlog_from(Some("   "), 200_000), 200_000);
        assert_eq!(mq_max_backlog_from(Some("lots"), 200_000), 200_000);
        assert_eq!(mq_max_backlog_from(Some("0"), 200_000), 200_000);
        assert_eq!(mq_max_backlog_from(Some("-5"), 200_000), 200_000);
    }

    #[tokio::test]
    async fn backlog_env_accepts_a_trimmed_number() {
        assert_eq!(mq_max_backlog_from(Some("5000"), 200_000), 5_000);
        assert_eq!(mq_max_backlog_from(Some(" 5000\n"), 200_000), 5_000);
        assert_eq!(mq_max_backlog_from(Some("1"), 200_000), 1);
    }
}

#[cfg(test)]
mod legacy_search_tests {
    use super::open_search_query;

    #[tokio::test]
    async fn unopenable_index_is_reported_and_never_deleted() {
        let dir = std::env::temp_dir().join(format!(
            "wxlike-env-search-broken-{}-{}",
            std::process::id(),
            wxlike_core::types::now_ms()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("meta.json"), b"not-json").unwrap();
        assert!(open_search_query(&dir).is_err());
        assert_eq!(std::fs::read(dir.join("meta.json")).unwrap(), b"not-json");
        std::fs::remove_dir_all(&dir).ok();
    }
}
