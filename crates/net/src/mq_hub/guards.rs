//! 入站守卫与策略：发送者校验、帧形状、重放冲突、发送闸门与投递策略裁决。

use std::sync::Arc;

use anyhow::Context as _;
use wxlike_core::{Envelope, Store};

use crate::policy::DeliveryPolicy;

use super::state::HubState;

/// 用户能合法发出的控制帧：回执（`receipt`）、撤回（`Recall` body）、typing。
///
/// 这三类以前也带 `Notice`/`System` 的形状（回执的 body 就是空 Notice），
/// 所以"禁掉 Notice"必须放行它们，否则读回执和撤回会一起失灵。
fn is_user_control_frame(env: &Envelope) -> bool {
    env.receipt.is_some() || env.is_recall() || env.is_typing()
}
/// 只有服务端能发的帧形状：`Notice`（界面上渲染成系统文案）。
///
/// **不能**用 `env.kind == System` 判断：`kind_of()` 把 `Custom`（typing、@、
/// 红包、通话信令）也归成 `System`，按 kind 拦会把用户自己的功能帧一起打死。
/// 形状才是契约：系统文案只有 `Notice` 这一种。
fn is_server_only_frame(env: &Envelope) -> bool {
    matches!(env.body, wxlike_core::MsgBody::Notice(_))
}
/// 直聊 `d-<a>~<b>` 的两个成员；不是直聊 id 就返回 `None`。
///
/// 只认这一种形状：`d-` 前缀 + 恰好一个 `~` + 两端非空。看不懂就当普通会话，
/// 交给成员表/收件人校验，不在这里猜。
pub(super) fn direct_members(conv_id: &str) -> Option<(&str, &str)> {
    let rest = conv_id.strip_prefix("d-")?;
    let (a, b) = rest.split_once('~')?;
    if a.is_empty() || b.is_empty() || b.contains('~') || a == b {
        return None;
    }
    Some((a, b))
}
/// Everything a hub does with one frame arriving from a connected client.
#[derive(Debug)]
pub struct QuoteReplayConflict;
impl std::fmt::Display for QuoteReplayConflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("idempotency key reused with different parameters")
    }
}
impl std::error::Error for QuoteReplayConflict {}
/// 重复 `msg_id` 的完整 envelope 比较。
///
/// `seq` 是服务端/信箱分配的投递序号，允许重放帧为 0；`msg_id` 是主键，
/// 天然相同。其余字段全部参与比较，`to` 先排序去重，避免仅换收件人顺序
/// 的帧被当成新消息。任何差异都是幂等键冲突，不落库、不投递、不分配新 seq。
fn replay_matches(prev: &Envelope, next: &Envelope) -> bool {
    fn recipients(to: &[String]) -> Vec<&str> {
        let mut out: Vec<&str> = to.iter().map(String::as_str).collect();
        out.sort_unstable();
        out.dedup();
        out
    }
    prev.version == next.version
        && prev.conv_id == next.conv_id
        && prev.sender == next.sender
        && recipients(&prev.to) == recipients(&next.to)
        && prev.kind == next.kind
        && prev.body == next.body
        && prev.sent_at_ms == next.sent_at_ms
        && prev.quote_of == next.quote_of
        && prev.receipt == next.receipt
}
pub(super) fn check_replay(store: &Store, env: &Envelope) -> anyhow::Result<()> {
    let stored = store
        .message_by_id(&env.msg_id)?
        .context("persisted message missing during replay check")?;
    if !replay_matches(&stored.envelope, env) {
        return Err(QuoteReplayConflict.into());
    }
    Ok(())
}
/// 1 + 1.5：客户端只能以自己声明的身份说话，用户通道也不接受系统事件。
pub(super) fn sender_allowed(bound_user: &str, env: &Envelope) -> bool {
    if env.sender != bound_user {
        eprintln!(
            "[mq-hub] dropped frame from {bound_user} claiming sender {}",
            env.sender
        );
        return false;
    }
    // `Notice` 与 `kind = System` 在客户端是用来渲染"XX 已成为好友""群已解散"
    // 这类服务端通知的。允许普通账号发它，等于让任何人往别人界面上伪造系统
    // 文案——而且这类帧以前还**跳过** send_gate 与关系过滤。
    //
    // 服务端自己的通知走 `HubHandle::publish`（`route_envelope` 直投），
    // 不经过这里，所以"真的系统通知"不受影响。
    if !is_user_control_frame(env) && is_server_only_frame(env) {
        eprintln!(
            "[mq-hub] dropped server-only frame from {bound_user} (kind={:?})",
            env.kind
        );
        return false;
    }
    true
}
/// 2. 群成员名单：优先信箱快照，缺失时退回平台成员表（迁移期兜底）。
pub(super) async fn resolve_members(
    state: &Arc<HubState>,
    env: &Envelope,
) -> anyhow::Result<Option<Vec<String>>> {
    let from_mailbox = match (&state.mailbox, env.conv_id.starts_with("d-")) {
        (Some(mailbox), false) => mailbox
            .members((wxlike_message::OwnerType::Group, &env.conv_id))
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    if !from_mailbox.is_empty() {
        return Ok(Some(from_mailbox));
    }
    match &state.membership {
        Some(membership) => membership.members_of(&env.conv_id).await,
        None => Ok(None),
    }
}
/// 2.2 直聊三元组：sender 必须在 `d-a~b` 里，内容帧的 `to` 必须是另一个人。
pub(super) fn direct_shape_ok(env: &Envelope) -> bool {
    let Some((a, b)) = direct_members(&env.conv_id) else {
        return true;
    };
    let other = if env.sender == a {
        Some(b)
    } else if env.sender == b {
        Some(a)
    } else {
        None
    };
    let Some(other) = other else {
        eprintln!(
            "[mq-hub] dropped frame from {} who is not in direct conv {}",
            env.sender, env.conv_id
        );
        return false;
    };
    if !is_user_control_frame(env) && (env.to.len() != 1 || env.to[0] != other) {
        eprintln!(
            "[mq-hub] dropped direct frame with recipients {:?} (conv {} expects [{other}])",
            env.to, env.conv_id
        );
        return false;
    }
    true
}
/// 2.3 用户通道不允许空收件人广播；群消息靠成员表扇出。
pub(super) fn broadcast_shape_ok(env: &Envelope, members: &Option<Vec<String>>) -> bool {
    if !is_user_control_frame(env) && env.to.is_empty() && members.is_none() {
        eprintln!(
            "[mq-hub] dropped broadcast content frame from {} (conv {})",
            env.sender, env.conv_id
        );
        return false;
    }
    true
}
/// 入站帧被**显式拒绝**的类别（类型化，供 HTTP 控制面映射状态码）。
///
/// 与"帧被静默丢弃 / 真正 no-op"区分：风控节流、审核拒绝、关系策略拒绝、
/// 非群成员都是可向发送方解释的失败，不能再折叠成 `Ok(None)` 让 HTTP 回
/// `200 accepted:true` 却不落库。`detail` 只用于日志/响应消息，分支判定只看
/// 本枚举，不许用字符串旁路。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RejectKind {
    /// 发送节流（Send 窗口超限）：可退避重试，HTTP 429。
    RateLimited { retry_after_ms: u64 },
    /// 内容审核 / 风控硬拒绝：HTTP 403。
    Moderation,
    /// 关系或群策略拒绝（禁言、拉黑、陌生人门）：HTTP 403。
    PolicyDenied,
    /// 非群成员：HTTP 403（HTTP 入口已先鉴权，这里是纵深防御）。
    NotMember,
}

/// 一帧在 hub 入站路径被明确拒绝；经 `anyhow::Error` 传播到
/// `HubHandle::submit`，HTTP 层用 `downcast_ref` 取回类别。
#[derive(Debug, Clone)]
pub struct InboundRejected {
    pub kind: RejectKind,
    pub detail: String,
}

impl InboundRejected {
    fn new(kind: RejectKind, detail: impl Into<String>) -> Self {
        Self {
            kind,
            detail: detail.into(),
        }
    }
}

impl std::fmt::Display for InboundRejected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.kind {
            RejectKind::RateLimited { retry_after_ms } => {
                write!(f, "send rate limited, retry after {retry_after_ms}ms")
            }
            RejectKind::Moderation => write!(f, "send rejected: {}", self.detail),
            RejectKind::PolicyDenied => write!(f, "send policy denied: {}", self.detail),
            RejectKind::NotMember => write!(f, "not a group member: {}", self.detail),
        }
    }
}

impl std::error::Error for InboundRejected {}

/// 2.5 P3 投递策略：send gate → 关系裁决 → 群成员复核。
///
/// 成功返回投递后的 envelope；风控/审核/策略/成员拒绝走 `Err(InboundRejected)`
/// （可被 HTTP 层映射为 429/403）；真正的内部错误走 `anyhow`。
pub(super) async fn gate_content(
    state: &Arc<HubState>,
    env: Envelope,
    members: &Option<Vec<String>>,
) -> anyhow::Result<Envelope> {
    let owned = if let Some(policy) = &state.policy {
        if env.is_recall()
            || env.receipt.is_some()
            || matches!(env.body, wxlike_core::MsgBody::Notice(_))
        {
            env
        } else {
            run_send_gate(state, policy.as_ref(), &env).await?;
            match apply_delivery_policy(state, policy.as_ref(), &env, members).await? {
                PolicyOutcome::Deliver(owned) => owned,
                PolicyOutcome::Drop => {
                    return Err(InboundRejected::new(
                        RejectKind::PolicyDenied,
                        "delivery policy dropped frame",
                    )
                    .into());
                }
            }
        }
    } else {
        env
    };
    if let Some(members) = members {
        if !members.iter().any(|m| m == &owned.sender) {
            eprintln!(
                "[mq-hub] {} is not a member of group {}; frame rejected",
                owned.sender, owned.conv_id
            );
            return Err(InboundRejected::new(
                RejectKind::NotMember,
                format!("{} not in group {}", owned.sender, owned.conv_id),
            )
            .into());
        }
    }
    Ok(owned)
}
/// P4 发送闸门（风控 + 内容审核）：先看"这个人此刻能不能发、这条内容能不能投"。
///
/// `Allow`/可接受的 `Sleep` 返回 `Ok(())`；`Throttle`/`Reject`/超上限 Sleep
/// 返回带类别的 [`InboundRejected`]，由调用方决定 WS 日志或 HTTP 状态码。
async fn run_send_gate(
    state: &Arc<HubState>,
    policy: &dyn DeliveryPolicy,
    env: &Envelope,
) -> Result<(), InboundRejected> {
    let text = match &env.body {
        wxlike_core::MsgBody::Text(t) => t.as_str(),
        _ => "",
    };
    let limiter = policy.rate_limiter_name();
    match policy.send_gate(&env.sender, &env.conv_id, text).await {
        crate::SendGate::Allow => Ok(()),
        // Synapse `should_sleep` 同型：先退避再继续投递。上限存在的
        // 理由是无上限 sleep 会把连接读循环交给策略方任意挂起。
        crate::SendGate::Sleep { delay_ms } if delay_ms <= crate::MAX_SEND_GATE_SLEEP_MS => {
            state.metrics.rate_limit_sleep(limiter);
            tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
            Ok(())
        }
        gate => {
            state.metrics.rate_limit_reject(limiter);
            tracing::info!(
                hub = %state.hub_id,
                from = %env.sender,
                conv = %env.conv_id,
                gate = ?gate,
                limiter,
                "send gate rejected frame"
            );
            let rejected = match gate {
                crate::SendGate::Throttle { retry_after_ms } => InboundRejected::new(
                    RejectKind::RateLimited { retry_after_ms },
                    format!("send throttled, retry after {retry_after_ms}ms"),
                ),
                crate::SendGate::Reject { reason } => {
                    InboundRejected::new(RejectKind::Moderation, reason)
                }
                // Sleep 超过上限落入此臂：按拒绝处理（与旧 bool 语义一致）。
                other => InboundRejected::new(
                    RejectKind::Moderation,
                    format!("send gate rejected: {other:?}"),
                ),
            };
            Err(rejected)
        }
    }
}
pub(super) async fn apply_delivery_policy(
    state: &Arc<HubState>,
    policy: &dyn DeliveryPolicy,
    env: &Envelope,
    members: &Option<Vec<String>>,
) -> anyhow::Result<PolicyOutcome> {
    if members.is_some() {
        return group_frame(state, policy, env).await;
    }
    if env.to.is_empty() {
        // 广播（to 为空）：历史语义，不做关系过滤
        return Ok(PolicyOutcome::Deliver(env.clone()));
    }
    direct_frame(state, policy, env).await
}
/// 群帧：禁言裁决一次，命中即整帧丢弃。
async fn group_frame(
    state: &Arc<HubState>,
    policy: &dyn DeliveryPolicy,
    env: &Envelope,
) -> anyhow::Result<PolicyOutcome> {
    if policy.muted(&env.conv_id, &env.sender).await {
        tracing::info!(
            hub = %state.hub_id,
            from = %env.sender,
            conv = %env.conv_id,
            "muted sender frame dropped"
        );
        return Ok(PolicyOutcome::Drop);
    }
    Ok(PolicyOutcome::Deliver(env.clone()))
}
/// 直发帧：逐收件人过黑名单与陌生人门，保留下来的收件人写进帧副本。
async fn direct_frame(
    state: &Arc<HubState>,
    policy: &dyn DeliveryPolicy,
    env: &Envelope,
) -> anyhow::Result<PolicyOutcome> {
    let kept = permitted_recipients(state, policy, env).await;
    if kept.is_empty() {
        return Ok(PolicyOutcome::Drop);
    }
    if kept.len() == env.to.len() {
        return Ok(PolicyOutcome::Deliver(env.clone()));
    }
    let mut adjusted = env.clone();
    adjusted.to = kept;
    Ok(PolicyOutcome::Deliver(adjusted))
}
async fn permitted_recipients(
    state: &Arc<HubState>,
    policy: &dyn DeliveryPolicy,
    env: &Envelope,
) -> Vec<String> {
    let mut kept = Vec::with_capacity(env.to.len());
    for rcpt in &env.to {
        if recipient_allowed(state, policy, env, rcpt).await {
            kept.push(rcpt.clone());
        }
    }
    kept
}
/// 单个收件人是否还能收到这条直发帧。
async fn recipient_allowed(
    state: &Arc<HubState>,
    policy: &dyn DeliveryPolicy,
    env: &Envelope,
    rcpt: &str,
) -> bool {
    if policy.blocked(&env.sender, rcpt).await {
        tracing::info!(
            hub = %state.hub_id,
            from = %env.sender,
            to = %rcpt,
            "blocked frame dropped"
        );
        return false;
    }
    if !policy.direct_allowed(&env.sender, rcpt).await {
        tracing::info!(
            hub = %state.hub_id,
            from = %env.sender,
            to = %rcpt,
            "stranger-gate frame dropped"
        );
        return false;
    }
    true
}
pub(super) enum PolicyOutcome {
    Deliver(Envelope),
    Drop,
}
