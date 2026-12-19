//! **handler 层**（`wallet`）：路由 + 提取器 + 响应组装。
//! 不碰 SQL——`crate::domain::repo` 对本模块不可见。
//!
//! # 基线审计（2026-12-13，包3）：本模块**仍有真实调用链，保留，不得删除**
//!
//! 路由在 `crates/platform/src/lib.rs:503` 经 `wallet::routes()` 挂进 `Platform::router`，
//! 后者由 `server/src/feature_apps.rs:83` 合并进运行中的 server。逐条链路：
//!
//! * `GET  /api/wallet/balance`  → [`balance`]（本文件 :239）→ `Platform::wallet_balance`
//!   （`domain/wallet.rs:112`）→ `repo_wallet_balance`（`domain/repo/wallet.rs:35`，表 `wallets`）。
//! * `GET  /api/wallet/ledger`   → [`ledger`]（:250）→ `ledger_of`/`ledger_head`
//!   （`domain/wallet.rs:254`/`:264`）→ `repo_ledger_of`/`repo_ledger_head`
//!   （`domain/repo/wallet.rs:103`/`:128`，表 `ledger`）。
//! * `POST /api/wallet/transfer` → [`transfer`]（:57）→ `transfer_idem`（`domain/wallet.rs:160`）
//!   → `transfer_with_idem`（:172）→ `debit_if_sufficient`/`credit`/`log_ledger`
//!   （`domain/repo/wallet.rs:60`/`:72`/`:85`）。
//! * `POST /api/wallet/redpacket`、`GET /api/wallet/redpacket/{id}`、
//!   `POST /api/wallet/redpacket/{id}/claim` → [`create_redpacket`]/[`redpacket_get`]/[`claim`]
//!   （:115/:175/:206）→ `create_redpacket_idem`/`redpacket`/`claim_redpacket`
//!   （`domain/wallet.rs:292`/`:367`/`:375`）→ `insert_redpacket`/`repo_redpacket`/
//!   `claim_redpacket_tx`（`domain/repo/wallet.rs:138`/`:157`/`domain/wallet.rs:417`）。
//!
//! 外部真实调用方：桌面 Tauri 桥 `ui/src-tauri/src/core_bridge/wallet.inc:7,50,87,118,156,170`
//! 与 `ui/src-tauri/src/app_state/wallet.rs:9,24,37,49`；端到端 `tests/e2e/run.py:176-511`；
//! 鉴权测试 `tests/security/tests/authorization.rs:26,339-359`；平台集成测试
//! `crates/platform/tests/wallet/*` 与 `tests/p4_ops.rs:62-116`。后台过期退款由
//! `spawn_redpacket_sweeper`（`lib.rs:143`，server 于 `server/src/stack/mod.rs:124` 启动）
//! 调 `sweep_expired_redpackets`（`domain/wallet.rs:561`）。`fund` 生产入口是 dev 水龙头
//! `server/src/routes/dev.rs:188`（`/api/dev/fund`，admin-token 门控，仅开发）。
//! `total_money`/`money_supply`（`domain/wallet.rs:590`/`:599`）是守恒审计读数，经
//! `facade/commerce.rs:47-48,112-118` 暴露并由 `tests/wallet/*` 断言，保留。
//!
//! 与新资金域的关系：本 `/api/wallet/*` 是**旧版单式账本栈**（`wallets`/`ledger`/`redpackets`
//! 表）；新版权威资金域是 `crates/features/commerce` 的 `/api/v1/commerce/actions/*`
//! （`server/src/commerce_mount.rs`，复式分录 `wxlike-ledger`）。两套目前并存且都在 server
//! 挂载，退役/合并需独立决策，**本次审计不删任何代码、不改行为**。注意：旧栈红包领取在
//! `domain/wallet.rs:483-487`（`claimable`）本就拒绝发送方自领，与新 commerce 栈
//! `crates/features/commerce/src/redpackets.rs` 的服务端拦截口径一致。

use crate::auth::Authed;
use crate::db::{offload, offload_api};
use crate::error::ApiError;
use crate::extract::ApiJson;
use crate::PlatformState;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};

use crate::domain::wallet::{
    ensure_conv_postable, idem_key, request_hash, wallet_message, WalletIdemOutcome,
    LEDGER_DEFAULT_LIMIT,
};

pub fn routes() -> Router<PlatformState> {
    Router::new()
        .route("/api/wallet/transfer", post(transfer))
        .route("/api/wallet/redpacket", post(create_redpacket))
        .route("/api/wallet/redpacket/{id}", get(redpacket_get))
        .route("/api/wallet/redpacket/{id}/claim", post(claim))
        .route("/api/wallet/balance", get(balance))
        .route("/api/wallet/ledger", get(ledger))
}

#[derive(serde::Deserialize)]
pub struct TransferBody {
    pub to_uid: String,
    pub amount: i64,
    #[serde(default)]
    pub memo: Option<String>,
}

#[derive(serde::Deserialize)]
pub struct RedpacketBody {
    pub amount: i64,
    pub count: i64,
    #[serde(default)]
    pub memo: Option<String>,
    /// Optional conversation the packet is posted into. New clients should pass
    /// a real conversation id so members can claim it. When absent/empty the
    /// packet is stored with its own id as a legacy standalone marker; such
    /// packets are **not** claimable by third parties (fail-closed, #636 P1) and
    /// the frozen balance is refunded on expiry.
    #[serde(default)]
    pub conv_id: Option<String>,
}

#[derive(serde::Deserialize, Default)]
pub struct LedgerQuery {
    #[serde(default)]
    since: Option<i64>,
    #[serde(default)]
    limit: Option<i64>,
}

async fn transfer(
    State(platform): State<PlatformState>,
    authed: Authed,
    headers: HeaderMap,
    ApiJson(body): ApiJson<TransferBody>,
) -> std::result::Result<Json<serde_json::Value>, ApiError> {
    let memo = body.memo.clone().unwrap_or_default();
    let actor = authed.user_id.clone();
    let to_uid = body.to_uid;
    let amount = body.amount;
    let key = idem_key(&headers).ok_or_else(|| {
        ApiError::new(
            StatusCode::BAD_REQUEST,
            "wallet transfer requires an Idempotency-Key header",
        )
    })?;
    let hash = request_hash(&[&actor, &to_uid, &amount.to_string(), &memo]);
    let idem_key = key.clone();
    let hash_for_task = hash.clone();
    let actor_for_task = actor.clone();
    let to_uid_for_task = to_uid.clone();
    let memo_for_task = memo.clone();
    // 幂等占位与扣款在**同一事务**内：Fresh 才扣款并在同事务回写 done；
    // Replay 原样返回首次响应；Conflict/InFlight 由域层返回 409，且不动钱。
    let outcome = offload_api(&platform, move |p| {
        let outcome = p.transfer_idem(
            &actor_for_task,
            &to_uid_for_task,
            amount,
            &memo_for_task,
            &idem_key,
            &hash_for_task,
        )?;
        Ok(outcome)
    })
    .await?;
    let ref_id = match outcome {
        WalletIdemOutcome::Replay(hit) => return Ok(Json(hit)),
        WalletIdemOutcome::Done(id) => id,
    };
    platform
        .emit(wallet_message(
            &crate::direct_conv_id(&actor, &to_uid),
            &actor,
            vec![to_uid.clone()],
            wxlike_core::custom_kind::WALLET_TRANSFER,
            serde_json::json!({
                "transfer_id": &ref_id,
                "amount": amount,
                "from": &actor,
                "to": &to_uid,
                "memo": &memo,
            }),
        ))
        .await;
    Ok(Json(serde_json::json!({ "transfer_id": ref_id })))
}

async fn create_redpacket(
    State(platform): State<PlatformState>,
    authed: Authed,
    headers: HeaderMap,
    ApiJson(body): ApiJson<RedpacketBody>,
) -> std::result::Result<Json<serde_json::Value>, ApiError> {
    let memo = body.memo.clone().unwrap_or_default();
    let actor = authed.user_id.clone();
    let amount = body.amount;
    let count = body.count;
    let conv_id = body.conv_id;
    let key = idem_key(&headers);
    let hash = request_hash(&[
        &actor,
        &amount.to_string(),
        &count.to_string(),
        &memo,
        conv_id.as_deref().unwrap_or_default(),
    ]);
    let idem_key = key.clone();
    let hash_for_task = hash.clone();
    let actor_for_task = actor.clone();
    let memo_for_task = memo.clone();
    let conv_id_for_task = conv_id.clone();
    // 带键：占位与冻结扣款同一事务；不带键：走无幂等的旧入口（红包键可选）。
    let outcome = offload_api(&platform, move |p| {
        ensure_conv_postable(p, &actor_for_task, conv_id_for_task.as_deref())?;
        let outcome = match idem_key.as_deref() {
            Some(key) => p.create_redpacket_idem(
                &actor_for_task,
                amount,
                count,
                &memo_for_task,
                conv_id_for_task.as_deref(),
                key,
                &hash_for_task,
            )?,
            None => p
                .create_redpacket(
                    &actor_for_task,
                    amount,
                    count,
                    &memo_for_task,
                    conv_id_for_task.as_deref(),
                )
                .map(WalletIdemOutcome::Done)?,
        };
        Ok(outcome)
    })
    .await?;
    let id = match outcome {
        WalletIdemOutcome::Replay(hit) => return Ok(Json(hit)),
        WalletIdemOutcome::Done(id) => id,
    };
    announce_redpacket(&platform, &actor, &id, amount, count, &memo).await?;
    Ok(Json(serde_json::json!({ "redpacket_id": id })))
}

/// `GET /api/wallet/redpacket/{id}`：红包本体行。发红包的人或该会话成员
/// 可读；对别人一律 404（不确认存在性）。
async fn redpacket_get(
    State(platform): State<PlatformState>,
    authed: Authed,
    Path(id): Path<String>,
) -> std::result::Result<Json<serde_json::Value>, ApiError> {
    let actor = authed.user_id.clone();
    let packet = offload_api(&platform, move |p| {
        let packet = p
            .redpacket(&id)?
            .ok_or_else(|| ApiError::not_found("no such redpacket"))?;
        if packet.from_uid != actor && !p.may_read_conv(&actor, &packet.conv_id) {
            return Err(ApiError::not_found("no such redpacket"));
        }
        Ok(packet)
    })
    .await?;
    Ok(Json(serde_json::json!({
        "id": packet.id,
        "from_uid": packet.from_uid,
        "conv_id": packet.conv_id,
        "total": packet.total,
        "count": packet.count,
        "claimed": packet.claimed,
        "claimed_total": packet.claimed_total,
        "memo": packet.memo,
        "status": packet.status,
        "created_at": packet.created_at,
        "expire_at": packet.expire_at,
    })))
}

async fn claim(
    State(platform): State<PlatformState>,
    authed: Authed,
    Path(id): Path<String>,
) -> std::result::Result<Json<serde_json::Value>, ApiError> {
    // identity comes from the token only: any `user_id` in the body is ignored
    let actor = authed.user_id.clone();
    let id_for_task = id.clone();
    let (share, conv_id) = offload_api(&platform, move |p| {
        let share = p.claim_redpacket(&id_for_task, &actor)?;
        let conv_id = p
            .redpacket(&id_for_task)?
            .map(|p| p.conv_id)
            .unwrap_or_else(|| id_for_task.clone());
        Ok((share, conv_id))
    })
    .await?;
    platform
        .emit(wallet_message(
            &conv_id,
            &authed.user_id,
            vec![],
            wxlike_core::custom_kind::WALLET_CLAIM,
            serde_json::json!({
                "redpacket_id": id,
                "by": authed.user_id,
                "amount": share,
            }),
        ))
        .await;
    Ok(Json(serde_json::json!({ "amount": share })))
}

async fn balance(
    State(platform): State<PlatformState>,
    authed: Authed,
) -> std::result::Result<Json<serde_json::Value>, ApiError> {
    let actor = authed.user_id.clone();
    let balance = offload(&platform, move |p| p.wallet_balance(&actor)).await?;
    Ok(Json(serde_json::json!({
        "balance": balance,
    })))
}

async fn ledger(
    State(platform): State<PlatformState>,
    authed: Authed,
    Query(q): Query<LedgerQuery>,
) -> std::result::Result<Json<serde_json::Value>, ApiError> {
    let since = q.since.unwrap_or(0).max(0);
    let limit = q.limit.unwrap_or(LEDGER_DEFAULT_LIMIT);
    let actor = authed.user_id.clone();
    let (rows, head) = offload(&platform, move |p| {
        let rows = p.ledger_of(&actor, since, limit)?;
        let head = p.ledger_head(&actor)?;
        Ok((rows, head))
    })
    .await?;
    Ok(Json(serde_json::json!({
        "entries": rows,
        "cursor": head,
        // a full page means there may be more; anything less is the tail
        "has_more": rows.len() as i64 == limit.clamp(1, 200),
    })))
}

/// 红包公告扇出：发给能看见该会话的所有人（除发红包者自己）。
async fn announce_redpacket(
    platform: &PlatformState,
    user_id: &str,
    id: &str,
    amount: i64,
    count: i64,
    memo: &str,
) -> std::result::Result<(), ApiError> {
    let actor = user_id.to_string();
    let actor_for_task = actor.clone();
    let id_for_task = id.to_string();
    let (conv_id, recipients) = offload_api(platform, move |p| {
        let packet = p
            .redpacket(&id_for_task)?
            .ok_or_else(|| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "packet vanished"))?;
        let recipients = match p.cached_members(&packet.conv_id) {
            Ok(Some(members)) => members,
            _ => vec![packet.from_uid.clone()],
        }
        .into_iter()
        .filter(|u| u.as_str() != actor_for_task.as_str())
        .collect::<Vec<String>>();
        Ok((packet.conv_id, recipients))
    })
    .await?;
    platform
        .emit(wallet_message(
            &conv_id,
            &actor,
            recipients,
            wxlike_core::custom_kind::WALLET_REDPACKET,
            serde_json::json!({
                "redpacket_id": id,
                "amount": amount,
                "count": count,
                "memo": memo,
            }),
        ))
        .await;
    Ok(())
}
