//! 1v1 通话信令：服务端权威状态机 + 持久化（`call_session` 表）。
//!
//! # 状态机
//!
//! ```text
//! ringing ──accept──▶ accepted ──hangup──▶ ended
//! ringing ──decline─▶ declined
//! ringing ──cancel──▶ canceled            （主叫在振铃阶段挂断）
//! ringing ──miss────▶ missed               （超时未接，系统动作）
//! ringing ──hangup──▶ canceled / declined （按操作者角色区分）
//! ```
//!
//! 终态（`ended` / `declined` / `canceled` / `missed`）上的任何动作都是
//! 非法转移。非法转移在域层返回 [`PlatformError::Blocked`] + 哨兵
//! `ILLEGAL_TRANSITION_MARKER`，handler 层据此映射成 HTTP 400（任务契约
//! 要求 400，而非平台默认的 409）。
//!
//! # 边界（诚实声明）
//!
//! 本模块只做**信令状态与授权**：谁能发起、谁能接/挂、状态如何流转、
//! 会话落库。它**不**做媒体面：SFU 转发、DTLS-SRTP、TURN 凭据签发、
//! 离线来电推送均不在此模块（见报告 BLOCKED 清单）。`GET /api/call/ice`
//! 在未配置 TURN 时诚实返回 `enabled:false`，绝不返回假地址。

use serde::Serialize;

use crate::error::{PlatformError, Result};
use crate::Platform;

use super::repo::call_signaling as repo;

/// 非法状态转移的哨兵消息：handler 层据此把平台默认的 409 改写成任务要求的 400。
pub(crate) const ILLEGAL_TRANSITION_MARKER: &str = "call_signaling:illegal_transition";

/// 通话会话状态（与 `call_session.state` CHECK 约束一致）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallState {
    Ringing,
    Accepted,
    Ended,
    Declined,
    Canceled,
    Missed,
}

impl CallState {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            CallState::Ringing => "ringing",
            CallState::Accepted => "accepted",
            CallState::Ended => "ended",
            CallState::Declined => "declined",
            CallState::Canceled => "canceled",
            CallState::Missed => "missed",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        Some(match raw {
            "ringing" => CallState::Ringing,
            "accepted" => CallState::Accepted,
            "ended" => CallState::Ended,
            "declined" => CallState::Declined,
            "canceled" => CallState::Canceled,
            "missed" => CallState::Missed,
            _ => return None,
        })
    }

    #[must_use]
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            CallState::Ended | CallState::Declined | CallState::Canceled | CallState::Missed
        )
    }
}

/// 信令动作（与 HTTP 端点一一对应；`Cancel`/`Miss` 目前只在纯状态机内保留，
/// 分别对应"主叫振铃取消"与"超时未接"，HTTP 层当前用 `hangup` 按角色覆盖取消，
/// 系统超时触发留待来电推送/超时作业接入）。
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallAction {
    Accept,
    Decline,
    Cancel,
    Miss,
    Hangup,
}

/// 纯状态机：给定当前状态、动作、操作者是否为主叫，返回下一状态。
///
/// 非法转移返回 [`PlatformError::Blocked`]（哨兵标记），不做任何 IO，便于单测。
pub fn transition(state: CallState, action: CallAction, is_caller: bool) -> Result<CallState> {
    use CallState::{Accepted, Canceled, Declined, Ended, Missed, Ringing};
    let next = match (state, action) {
        (Ringing, CallAction::Accept) => Accepted,
        (Ringing, CallAction::Decline) => Declined,
        (Ringing, CallAction::Cancel) => Canceled,
        (Ringing, CallAction::Miss) => Missed,
        // 振铃阶段挂断：主叫=取消，被叫=拒绝。
        (Ringing, CallAction::Hangup) => {
            if is_caller {
                Canceled
            } else {
                Declined
            }
        }
        // 接通后任一方挂断 = 结束。
        (Accepted, CallAction::Hangup) => Ended,
        _ => {
            return Err(PlatformError::Blocked(ILLEGAL_TRANSITION_MARKER));
        }
    };
    Ok(next)
}

/// 对外视图（handler 直接序列化；字段名即 JSON 契约，snake_case）。
#[derive(Serialize, Clone, Debug)]
pub struct CallSessionView {
    pub id: String,
    pub conv_id: String,
    pub caller_id: String,
    pub callee_id: String,
    pub kind: String,
    pub state: String,
    pub created_at: i64,
    pub ended_at: i64,
}

fn row_to_view(row: repo::CallSessionRow) -> CallSessionView {
    CallSessionView {
        id: row.id,
        conv_id: row.conv_id,
        caller_id: row.caller_id,
        callee_id: row.callee_id,
        kind: row.kind,
        state: row.state,
        created_at: row.created_at,
        ended_at: row.ended_at,
    }
}

impl Platform {
    /// 主叫发起一通 1v1 通话。`conv_id` 缺省时按 `d-<min>~<max>` 规范生成。
    pub(crate) async fn call_invite(
        &self,
        caller: &str,
        callee: &str,
        conv_id: Option<&str>,
        kind: &str,
    ) -> Result<CallSessionView> {
        let caller = crate::validate::id(caller)?.to_string();
        let callee = crate::validate::id(callee)?.to_string();
        if caller == callee {
            return Err(PlatformError::BadInput("cannot call yourself"));
        }
        let kind = match kind {
            "" | "audio" => "audio",
            "video" => "video",
            _ => return Err(PlatformError::BadInput("kind must be audio|video")),
        };
        let conv_id = match conv_id {
            Some(c) if !c.is_empty() => crate::validate::conv(c)?.to_string(),
            _ => wxlike_types::conv::direct_conv_id(&caller, &callee),
        };

        let now = wxlike_core::types::now_ms() as i64;
        let conn = self.db().acquire();
        if !repo::user_exists(&conn, &caller).await? || !repo::user_exists(&conn, &callee).await? {
            // 被叫不存在统一 404，不区分主叫/被叫缺失，避免账号枚举。
            return Err(PlatformError::NotFound);
        }
        let id = format!("cs_{}", crate::auth::random_hex(16));
        repo::insert_session(
            &conn,
            &repo::CallSessionRow {
                id: id.clone(),
                conv_id,
                caller_id: caller.clone(),
                callee_id: callee.clone(),
                kind: kind.to_string(),
                state: CallState::Ringing.as_str().to_string(),
                created_at: now,
                ended_at: 0,
            },
        )
        .await?;
        // 必须先释放 acquire() 拿到的互斥锁：call_session_get 会再次 acquire，
        // SQLite 连接锁是非重入 Mutex，持锁重入会自死锁。
        drop(conn);
        self.call_session_get(&caller, &id).await
    }

    /// 读取会话详情。**非参与者一律 404**（不泄漏会话是否存在）。
    pub(crate) async fn call_session_get(&self, actor: &str, id: &str) -> Result<CallSessionView> {
        let conn = self.db().acquire();
        let row = repo::get_session(&conn, id)
            .await?
            .ok_or(PlatformError::NotFound)?;
        if row.caller_id != actor && row.callee_id != actor {
            return Err(PlatformError::NotFound);
        }
        Ok(row_to_view(row))
    }

    pub(crate) async fn call_accept(&self, actor: &str, id: &str) -> Result<CallSessionView> {
        self.call_advance(actor, id, CallAction::Accept).await
    }

    pub(crate) async fn call_decline(&self, actor: &str, id: &str) -> Result<CallSessionView> {
        self.call_advance(actor, id, CallAction::Decline).await
    }

    pub(crate) async fn call_hangup(&self, actor: &str, id: &str) -> Result<CallSessionView> {
        self.call_advance(actor, id, CallAction::Hangup).await
    }

    /// 事务内：加载 → 参与者/角色校验 → 纯状态机 → 条件 UPDATE → 回读。
    async fn call_advance(
        &self,
        actor: &str,
        id: &str,
        action: CallAction,
    ) -> Result<CallSessionView> {
        let now = wxlike_core::types::now_ms() as i64;
        self.db()
            .with_tx(move |conn| async move {
                let row = repo::get_session(&conn, id)
                    .await?
                    .ok_or(PlatformError::NotFound)?;
                if row.caller_id != actor && row.callee_id != actor {
                    // 第三方操作返回 404 而非 403：不暴露资源存在性。
                    return Err(PlatformError::NotFound);
                }
                let is_caller = row.caller_id == actor;
                // 角色约束：接听/拒绝仅被叫；取消仅主叫；挂断双方均可。
                match action {
                    CallAction::Accept | CallAction::Decline if is_caller => {
                        return Err(PlatformError::Blocked(ILLEGAL_TRANSITION_MARKER));
                    }
                    CallAction::Cancel if !is_caller => {
                        return Err(PlatformError::Blocked(ILLEGAL_TRANSITION_MARKER));
                    }
                    _ => {}
                }

                let state = CallState::parse(&row.state).ok_or_else(|| {
                    PlatformError::Internal("stored call state is invalid".into())
                })?;
                let next = transition(state, action, is_caller)?;
                let ended_at = if next.is_terminal() { now } else { 0 };
                let changed =
                    repo::advance_state(&conn, id, state.as_str(), next.as_str(), ended_at).await?;
                if changed != 1 {
                    // 并发下状态已被别人推进：条件更新未命中。
                    return Err(PlatformError::Conflict(
                        "call session state changed concurrently".into(),
                    ));
                }
                let updated = repo::get_session(&conn, id)
                    .await?
                    .ok_or(PlatformError::NotFound)?;
                Ok(row_to_view(updated))
            })
            .await
    }
}
