//! G02 身份域服务端挂载：登录挑战/校验/重发、登录方式、设备密钥轮换、
//! 桌面扫码登录（bind/refresh/scan/approve/reject/poll）与隐私策略评估。
//!
//! 口径（与 `mount_common` / `commerce_mount` 一致）：
//! * actor 只来自平台 sessions 表（`actor_of_checked`/`actor_or_response`），不信请求体自报；公开的登录/扫码
//!   预认证面用域内 PKCE/验证码状态机做凭据，不绕过平台鉴权中间件。
//! * 短信通道在本构建未接供应商：`UnconfiguredSmsSender` fail-closed，挑战/重发
//!   一律 501 `SMS_CHANNEL_NOT_CONFIGURED`，**绝不回显/伪造验证码**。
//! * 错误只回稳定分类码（`{"error":"CODE"}`），不回显内部细节。
//! * DB 段经后端无关执行端口：identity `SqlExec` 由 `StorageConnection` 直接实现，
//!   SQLite/PG 共用同一份域 SQL，async handler 经 `acquire()`/`with_tx` 取 owned
//!   连接，不持同步连接守卫跨 await。
//!
//! 说明：`/api/keys/rotate` 已装配真实轮换（#684 3B-2a）：请求体解析为
//! `PreKeyBundle`（反序列化失败 400），actor 只来自会话；PG 走原生 async
//! `wxlike_security::device_keys_pg::rotate_pg`（事务内 `FOR UPDATE` + epoch CAS，
//! 写 `security_rotation` 审计），SQLite 走既有同步 `wxlike_security::device_keys::rotate`
//! 经阻塞框架执行。设备不存在→404、身份未变→409、验签/归属失败→400、存储故障→500，
//! 不回显内部细节。PG 三表由 M032（`schema/proposals/G02/0013_security_device_keys_pg.sql`）
//! 建立，SQLite 由 `wxlike_security::migrate` 幂等建表。
//!
//! 子模块按子域拆分：`sms`（登录方式/挑战/校验/重发/密钥轮换）、`qr`（扫码
//! 建票/扫描/批准/绑定/刷新/轮询/兑换）、`refresh`（刷新令牌旋转）、`session`
//! （隐私策略评估）、`legacy`（#684 3B-2 从 Platform::router 迁入的 devices/
//! keys(publish/own/claim)/captcha/recovery 旧 identity HTTP 面），共享状态与
//! 阻塞辅助在 `support`。公开路由路径、错误码与鉴权行为与拆分前单文件版本等价
//! （旧 `/api/qr/tickets/*` secret 流按口径收敛到 `/api/qr/login*`，不在此保留）。

// axum `Response` 本体超过 clippy `result_large_err` 的 128 字节阈值；本模块的
// 阻塞 DB 辅助函数/闭包以 `Result<_, Response>` 为既有错误形状，错误只在鉴权/坏输入
// 冷路径构造（与 `mount_common.rs` 装箱理由一致）。模块级定向豁免该 lint，不影响其它
// clippy 规则，也不改运行时类型/行为。
#![allow(clippy::result_large_err)]

use std::sync::Arc;

use axum::routing::{get, post};
use axum::Router;
use wxlike_api::AppSecrets;
use wxlike_platform::{storage::StorageConnection, PlatformState};

use support::{spawn_qr_counter_sweeper, IdentityState};

mod legacy;
mod qr;
mod refresh;
mod session;
mod sms;
mod support;

use qr::*;
use refresh::*;
use session::*;
use sms::*;

#[cfg(test)]
mod tests;

/// 装配 G02 身份路由。幂等：`wxlike_identity::migrate` 在平台库上建身份表
/// （`identity_challenge`/`identity_qr`/`identity_job`/consent 等），`IF NOT EXISTS`。
pub fn assemble(platform: &PlatformState) -> anyhow::Result<Router> {
    let secrets = crate::env::dev_secrets()?;
    assemble_with_secrets(platform, &secrets)
}

/// 组合根生产路径：使用启动期集中加载/校验的 [`AppSecrets`]（pepper 不再各自读 env）。
pub fn assemble_with_secrets(
    platform: &PlatformState,
    secrets: &AppSecrets,
) -> anyhow::Result<Router> {
    // 启动时把身份域表打到平台同一个 SQLite 库（与 platform sessions 同库，
    // 扫码兑换/会话审计可在同一连接内完成）。失败不阻断进程启动之外的语义：
    // 这里直接返回错误，让组合根显式暴露迁移问题，而不是带着缺表跑。
    {
        // 走 storage 端口取连接：SQLite 变体执行 wxlike_identity::migrate 建表；
        // PG 变体的身份表由 scripts/pg_apply_migrations.sh 预应用（PgStorage::open
        // 用 require_objects/require_columns 守卫），这里幂等补跑 identity_job
        // 开放作业部分唯一索引（见下方 PG 臂），不再 warn 跳过。
        match platform.db().acquire() {
            StorageConnection::Sqlite { .. } => {
                // 启动维护段：守卫在存储层闭包内部取得并释放，不跨 await。
                platform
                    .db()
                    .sqlite_maintain(|conn| -> wxlike_platform::error::Result<()> {
                        wxlike_identity::migrate(conn)
                            .map_err(wxlike_platform::error::PlatformError::from)?;
                        // #684 3B-2a：设备密钥三表（security_device_key/verify/rotation）
                        // 幂等建表，供 /api/keys/rotate 的 SQLite 路径调用
                        // wxlike_security::device_keys（与 PG M032 同语义）。
                        wxlike_security::migrate(conn).map_err(|err| {
                            wxlike_platform::error::PlatformError::Storage(err.to_string())
                        })?;
                        Ok(())
                    })
                    .map_err(|e| anyhow::anyhow!("identity/security sqlite migrate: {e}"))?;
            }
            StorageConnection::Postgres(pg) => {
                // PG 身份 schema 由 scripts/pg_apply_migrations.sh 预应用，
                // PgStorage::open 已用 require_objects/require_columns 守卫；这里幂等
                // 补跑 identity_job 的开放作业部分唯一索引（对齐 SQLite
                // ensure_job_open_unique），不再 warn 跳过。其余身份表（user/session/
                // refresh/challenge/qr/consent/pref/...）由 PG 迁移脚本统一建表。
                let ddl =
                    include_str!("../../../schema/proposals/G02/0009_identity_job_open_unique.sql");
                pg.execute_script(ddl)
                    .map_err(|e| anyhow::anyhow!("identity pg migrate: {e}"))?;
                // M027 扫码建票共享限流桶（对齐 SQLite qr_rate::migrate 建表）；
                // QR HTTP 链路在 PG 下经后端无关执行器 UPSERT/RETURNING 写该表。
                let counter_ddl = include_str!(
                    "../../../schema/proposals/G02/0010_identity_qr_create_counter_pg.sql"
                );
                pg.execute_script(counter_ddl)
                    .map_err(|e| anyhow::anyhow!("identity pg counter migrate: {e}"))?;

                // M028 短信重发冷却共享表（PG 侧幂等补跑；SQLite 由
                // wxlike_identity::migrate 建同构表，server 不再保留进程内 map）。
                let sms_cooldown_ddl = include_str!(
                    "../../../schema/proposals/G02/0011_identity_sms_resend_cooldown_pg.sql"
                );
                pg.execute_script(sms_cooldown_ddl)
                    .map_err(|e| anyhow::anyhow!("identity pg sms cooldown migrate: {e}"))?;

                // M032 设备密钥轮换三表（#684 3B-2a）：正式 PG 迁移由
                // scripts/pg_apply_migrations.sh 应用；这里幂等补跑，保证未跑
                // 迁移脚本的本地/测试 PG 也能直接用 /api/keys/rotate（IF NOT EXISTS）。
                let security_ddl =
                    include_str!("../../../schema/proposals/G02/0013_security_device_keys_pg.sql");
                pg.execute_script(security_ddl)
                    .map_err(|e| anyhow::anyhow!("identity pg security migrate: {e}"))?;
                tracing::info!("identity_mount: PostgreSQL identity schema ensured");
            }
            _ => {}
        }
    }

    // 建票计数表后台低频清理（45s 一轮，限量删过期桶）；多实例各自运行也幂等安全。
    spawn_qr_counter_sweeper(platform.clone());

    let state = IdentityState {
        platform: platform.clone(),
        pepper: Arc::new(secrets.identity_pepper.clone()),
    };
    let router = Router::new()
        // 登录方式清单（公开，供登录页渲染）。
        .route("/api/login/methods", get(login_methods))
        // 短信验证码挑战 / 校验 / 重发（公开预认证面）。
        // 桌面桥历史路径 `/api/login/*` 与 mobile FFI 契约路径
        // `/api/v1/identity/login/*` 共用同一 handler，不复制逻辑。
        .route("/api/login/challenge", post(login_challenge))
        .route("/api/v1/identity/login/challenge", post(login_challenge))
        .route("/api/login/verify", post(login_verify))
        .route("/api/v1/identity/login/verify", post(login_verify))
        .route("/api/login/resend", post(login_resend))
        .route("/api/v1/identity/login/resend", post(login_resend))
        // 设备密钥轮换（会话鉴权）。
        .route("/api/keys/rotate", post(keys_rotate))
        // #684 3B-2：从 Platform::router 迁入的 devices/keys(publish/own/claim)/
        // captcha/recovery 旧 identity HTTP 面（会话鉴权 + 稳定错误码，不双挂）。
        .merge(legacy::routes())
        // 桌面扫码登录：建票（PKCE 流入口）+ 桥碎片实际使用的带 challenge_id 路径。
        .route("/api/qr/login", post(qr_create))
        .route("/api/qr/login/scan", post(qr_scan))
        .route("/api/qr/login/bind", post(qr_bind_shorthand))
        .route("/api/qr/login/refresh", post(qr_refresh_shorthand))
        .route("/api/qr/login/{challenge_id}/approve", post(qr_approve))
        .route("/api/qr/login/{challenge_id}/reject", post(qr_reject))
        .route("/api/qr/login/{challenge_id}/bind", post(qr_bind))
        .route("/api/qr/login/{challenge_id}/refresh", post(qr_refresh))
        .route("/api/qr/login/{challenge_id}/exchange", post(qr_exchange))
        .route("/api/qr/login/{challenge_id}", get(qr_poll))
        // 刷新令牌旋转（公开）：旧 refresh 一次性失效，签发新 access+refresh。
        .route("/api/auth/refresh", post(auth_refresh))
        // 隐私策略评估（会话鉴权，纯函数判定）。
        .route("/api/privacy/evaluate", post(privacy_evaluate))
        .with_state(state);
    Ok(router)
}
