//! QUIC hub 装配与平台→hub 适配器（投递策略、设备目录、免打扰、成员、事件 sink）。

use std::sync::Arc;

use wxlike_core::Envelope;
use wxlike_net::HubHandle;
// #684 3B-2f：好友/拉黑/禁言/群成员事实经 Platform 关系事实端口（rel_* 助手）。
use wxlike_platform::{
    AccountDevices, GovernanceGate, MessagingPrefs, PlatformState, RelationFacts,
};

use crate::env::sidecar_dir;
use crate::routes::SessionAuth;
use crate::stack::StackOptions;

/// 起 QUIC hub：信箱、成员、策略、离线队列、推送钩子都在这里接上。
pub(crate) async fn build_hub(
    opts: &StackOptions,
    router: wxlike_mq::MqRouter,
    // 节点本地归档 Store：仅 SQLite 模式注入（legacy 归档写 + 本地 delivery_outbox）。
    // PG 模式传 `None`——归档正文真相改由 `archive_writer`（M037 原生 PG 端口）承担，
    // 投递任务改由 `delivery_outbox`（M040 原生 PG 端口）承担。
    storage: Option<Arc<wxlike_core::Store>>,
    // #684 3B-3a 写侧闭环：PG 模式注入与 history 读共用同一池的 PG 归档写端口；
    // SQLite 模式传 `None`，hub 回退 `storage` 的同步 Store 归档（零回归）。
    archive_writer: Option<Arc<dyn wxlike_net::ArchiveWritePort>>,
    // PG 模式注入 M040 投递任务端口（与归档写共用共享池）；SQLite 传 `None`，
    // hub 回退 `storage` 的本地 delivery_outbox。
    delivery_outbox: Option<Arc<dyn wxlike_net::DeliveryOutboxPort>>,
    // W1d：hub 写路径只依赖后端中立端口。SQLite 默认由组合根把共享
    // `MessageStore` 包成 `Arc<dyn MessageStorePort>` 传入（与 history 读端口同源）；
    // PG 模式由组合根传 `PgMessageStore` 的原生端口，hub 无需按后端分支改动。
    mailbox: Arc<dyn wxlike_message::MessageStorePort>,
    offline: Arc<dyn wxlike_net::offline::OfflineStore>,
    platform: &PlatformState,
) -> anyhow::Result<wxlike_net::MqHub> {
    wxlike_net::run_mq_hub_with(
        opts.hub_id.clone(),
        opts.quic_bind,
        router,
        wxlike_net::MqHubOptions {
            storage,
            archive_writer,
            delivery_outbox,
            // 信箱：读扩散的唯一真相。SQLite 下端口背后是与 platform/history 同源的
            // 共享 `MessageStore`（序列号分配 `UPDATE … RETURNING` 原子，WAL +
            // busy_timeout 下并发写安全）；PG 下为原生 async 端口实现。
            mailbox: Some(mailbox),
            offline,
            membership: Some(Arc::new(PlatformMembership(platform.clone()))),
            policy: Some(Arc::new(PlatformPolicy(platform.clone()))),
            // 身份只从凭据解析：`Hello` 不再接受客户端自报的 user_id（issue #3）。
            // 没有这一行，hub 会拒绝所有连接（fail closed）——这是故意的。
            auth: Some(Arc::new(SessionAuth {
                platform: platform.clone(),
            })),
            // QUIC 证书要跟着数据目录走：换了证书，所有客户端 pin 都对不上，
            // 表现与"有人做中间人"完全相同（issue #12）。
            // 跟着数据目录走：内存库（测试）每次给一个唯一临时目录，
            // 文件库用 db 的父目录 —— 重启后证书不变，pin 仍然匹配。
            cert_dir: Some(sidecar_dir(opts.db_path.as_deref(), "quic")),
            reclaim_idle_ms: Some(wxlike_net::DEFAULT_CLAIM_IDLE_MS),
            push_hook: Some(wxlike_push::AggregatingDispatchHook::spawn(
                wxlike_push::DispatchHook::from_env(Arc::new(PlatformDevices(platform.clone()))),
                Arc::new(PlatformRules(platform.clone())),
                std::env::var("WXLIKE_PUSH_WINDOW_MS")
                    .ok()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(30_000),
            )),
            ..Default::default()
        },
    )
    .await
}

/// G02-09 / M-36：把平台同步 dispatch 投来的断连命令交给 async hub。
///
/// 这是 `ChannelGovernanceSink` 文档里那条桥的生产实现。没有它时，封禁
/// 只删除 sessions 行，idle 连接仍然挂在 hub 上；有了它，本 hub 上该用户
/// 的所有 WS/QUIC 泵会被主动关闭。
pub(crate) async fn drain_governance_disconnects(
    hub: HubHandle,
    mut cmds: tokio::sync::mpsc::UnboundedReceiver<wxlike_platform::GovernanceDisconnect>,
) {
    while let Some(cmd) = cmds.recv().await {
        match cmd {
            wxlike_platform::GovernanceDisconnect::User(user_id) => {
                let dropped = hub.disconnect_user(&user_id).await;
                // Q-27/IR-090：user/device 标识进日志前过统一脱敏。
                tracing::info!(
                    user = %crate::redact::redact_value(&user_id),
                    dropped,
                    "governance closed local hub connections"
                );
            }
            wxlike_platform::GovernanceDisconnect::Device { user_id, device_id } => {
                let dropped = hub.disconnect_device(&user_id, &device_id).await;
                tracing::info!(
                    user = %crate::redact::redact_value(&user_id),
                    device = %crate::redact::redact_value(&device_id),
                    dropped,
                    "governance closed local device connection"
                );
            }
        }
    }
}

/// Pushes platform system envelopes (friend/group lifecycle) into the QUIC hub.
pub(crate) struct HubSink(pub(crate) HubHandle);

#[async_trait::async_trait]
impl wxlike_platform::EventSink for HubSink {
    async fn publish(&self, env: Envelope) -> anyhow::Result<()> {
        self.0.publish(&env).await
    }
}

/// The platform's `devices` table behind the push dispatcher's directory
/// trait (WP-06). Adapter lives here for the same layering reason as below.
struct PlatformDevices(PlatformState);

#[async_trait::async_trait]
impl wxlike_push::DeviceDirectory for PlatformDevices {
    async fn devices_of(&self, user_id: &str) -> anyhow::Result<Vec<(String, String)>> {
        // 设备目录查询是同步 Platform 调用：移到 blocking pool，避免占 MqHub 的
        // Tokio worker（A3）。
        let platform = self.0.clone();
        let user_id = user_id.to_owned();
        let rows = tokio::task::spawn_blocking(move || platform.devices_of(&user_id))
            .await
            .map_err(|err| anyhow::anyhow!("devices_of blocking task failed: {err}"))??;
        Ok(rows
            .into_iter()
            .map(|d| (d.platform, d.device_token))
            .collect())
    }
}

/// P3 投递策略适配器：把 hub 的裁决咨询翻译成平台关系/禁言表查询。
/// 查询失败一律放行（fail-open）——拦截增强不得成为可用性单点。
struct PlatformPolicy(PlatformState);

/// P4 发送闸门同步主体：风控原子裁决 + 内容审核；在 blocking pool 上执行，
/// 不占 MqHub 的 Tokio worker（A3）。失败语义保持 fail-open。
fn send_gate_blocking(
    platform: &PlatformState,
    from: &str,
    conv: &str,
    text: &str,
) -> wxlike_net::SendGate {
    let now = wxlike_core::types::now_ms();
    // 原子「裁决 + 预留」：check 与放行落账在风控存储的同一临界区完成，
    // 50 路并发突发下不会因 check→record 两次加锁的 TOCTOU 穿透限流。
    match platform
        .risk()
        .check_and_record(wxlike_risk::Action::Send, from, now)
    {
        Ok(wxlike_risk::Verdict::Allow) => {}
        Ok(wxlike_risk::Verdict::Throttle { retry_after_ms }) => {
            return wxlike_net::SendGate::Throttle { retry_after_ms };
        }
        Ok(wxlike_risk::Verdict::Deny { reason }) => {
            return wxlike_net::SendGate::Reject { reason };
        }
        Ok(wxlike_risk::Verdict::Challenge { .. }) => {
            // 发送路径没有挑战交互，按限流处理
            return wxlike_net::SendGate::Throttle {
                retry_after_ms: 1_000,
            };
        }
        Err(err) => {
            // 风控存储故障 fail-open：放行到内容审核；best-effort 补一次记录。
            tracing::warn!(from, "risk check_and_record failed (fail-open): {err}");
            let record_result = platform.risk().record(wxlike_risk::Action::Send, from, now);
            if let Err(record_err) = record_result {
                tracing::warn!(from, "risk record failed after check error: {record_err}");
            }
        }
    }
    match platform.moderate_for_send(from, conv, text) {
        Ok(v) => match v.decision.outcome {
            wxlike_moderation::Outcome::Publish | wxlike_moderation::Outcome::PublishFlagged => {
                wxlike_net::SendGate::Allow
            }
            wxlike_moderation::Outcome::Hold => wxlike_net::SendGate::Reject {
                reason: "held for review".into(),
            },
            wxlike_moderation::Outcome::Reject => wxlike_net::SendGate::Reject {
                reason: "blocked by moderation".into(),
            },
        },
        Err(err) => {
            tracing::warn!(from, conv, "moderation failed (fail-open): {err}");
            wxlike_net::SendGate::Allow
        }
    }
}

#[async_trait::async_trait]
impl wxlike_net::DeliveryPolicy for PlatformPolicy {
    async fn blocked(&self, from: &str, to: &str) -> bool {
        // 策略查询是同步 Platform/SQLite 调用：整段投 blocking pool，避免在
        // MqHub fanout/入站 async 任务里同步占 worker（A3）。
        let platform = self.0.clone();
        let from = from.to_owned();
        let to = to.to_owned();
        let from_task = from.clone();
        let to_task = to.clone();
        match tokio::task::spawn_blocking(move || platform.is_blocked(&from_task, &to_task)).await {
            Ok(Ok(v)) => v,
            Ok(Err(err)) => {
                tracing::warn!(%from, %to, "policy blocked lookup failed (fail-open): {err}");
                false
            }
            Err(err) => {
                tracing::warn!(%from, %to, "policy blocked blocking task failed (fail-open): {err}");
                false
            }
        }
    }

    async fn muted(&self, group: &str, user: &str) -> bool {
        let platform = self.0.clone();
        let group = group.to_owned();
        let user = user.to_owned();
        let group_task = group.clone();
        let user_task = user.clone();
        match tokio::task::spawn_blocking(move || platform.rel_is_muted(&group_task, &user_task))
            .await
        {
            Ok(Ok(v)) => v,
            Ok(Err(err)) => {
                tracing::warn!(%group, %user, "policy mute lookup failed (fail-open): {err}");
                false
            }
            Err(err) => {
                tracing::warn!(%group, %user, "policy mute blocking task failed (fail-open): {err}");
                false
            }
        }
    }

    /// AR-6（第四轮审计 #30）：秘密会话 TTL——hub 补发离线帧时丢弃已过期
    /// 消息，实时链路的服务端兜底与 HTTP 检索/搜索面同口径。
    async fn secret_ttl_ms(&self, conv_id: &str) -> Option<u64> {
        let platform = self.0.clone();
        let conv_id = conv_id.to_owned();
        let conv_task = conv_id.clone();
        match tokio::task::spawn_blocking(move || platform.secret_state(&conv_task)).await {
            Ok(Ok(state)) if state.enabled => Some(state.ttl_ms),
            Ok(Ok(_)) => None,
            Ok(Err(err)) => {
                tracing::warn!(%conv_id, "secret ttl lookup failed (fail-open): {err}");
                None
            }
            Err(err) => {
                tracing::warn!(%conv_id, "secret ttl blocking task failed (fail-open): {err}");
                None
            }
        }
    }

    /// P4 发送闸门：风控限流 + 内容审核（ADR-20 前两层）。
    ///
    /// 失败语义是 **fail-open**：风控/审核查询出错时放行并记日志——拦截
    /// 增强不能变成可用性单点（与 P3 投递策略同一约定）。
    async fn send_gate(&self, from: &str, conv: &str, text: &str) -> wxlike_net::SendGate {
        let platform = self.0.clone();
        let from = from.to_owned();
        let conv = conv.to_owned();
        let text = text.to_owned();
        let from_task = from.clone();
        let conv_task = conv.clone();
        match tokio::task::spawn_blocking(move || {
            send_gate_blocking(&platform, &from_task, &conv_task, &text)
        })
        .await
        {
            Ok(gate) => gate,
            Err(err) => {
                tracing::warn!(%from, %conv, "send_gate blocking task failed (fail-open): {err}");
                wxlike_net::SendGate::Allow
            }
        }
    }

    async fn direct_allowed(&self, from: &str, to: &str) -> bool {
        let platform = self.0.clone();
        let from = from.to_owned();
        let to = to.to_owned();
        let from_task = from.clone();
        let to_task = to.clone();
        match tokio::task::spawn_blocking(move || {
            if platform.are_friends(&from_task, &to_task).unwrap_or(false) {
                return true;
            }
            // 不变式 9：非好友需对方接受过陌生人请求（接受→正常会话）
            platform
                .rel_stranger_accepted(&from_task, &to_task)
                .unwrap_or(false)
        })
        .await
        {
            Ok(allowed) => allowed,
            Err(err) => {
                tracing::warn!(%from, %to, "direct_allowed blocking task failed (fail-open): {err}");
                false
            }
        }
    }
}

/// P3 免打扰规则适配器：hub 决策层的查询落到平台通知设置表。
struct PlatformRules(PlatformState);

#[async_trait::async_trait]
impl wxlike_push::MuteRuleDirectory for PlatformRules {
    async fn rule_of(&self, user: &str, conv: &str) -> Option<wxlike_push::MuteRule> {
        let platform = self.0.clone();
        let user = user.to_owned();
        let conv = conv.to_owned();
        let user_task = user.clone();
        let conv_task = conv.clone();
        match tokio::task::spawn_blocking(move || {
            let raw = platform.notification_rule(&user_task, &conv_task).ok()??;
            let level = wxlike_push::MuteLevel::parse(&raw.level)?;
            Some(wxlike_push::MuteRule::new(level, &raw.keywords))
        })
        .await
        {
            Ok(rule) => rule,
            Err(err) => {
                tracing::warn!(%user, %conv, "mute rule blocking task failed (fail-open): {err}");
                None
            }
        }
    }
}

/// Hands the hub the platform's group membership table (WP-04). The adapter
/// lives here so `wxlike-platform` does not have to depend on `wxlike-net`.
struct PlatformMembership(PlatformState);

#[async_trait::async_trait]
impl wxlike_net::Membership for PlatformMembership {
    async fn members_of(&self, conv_id: &str) -> anyhow::Result<Option<Vec<String>>> {
        // 成员表是同步 Platform 查询；放到 blocking pool，避免 group fanout 的
        // async 入站路径占 Tokio worker（A3）。
        let platform = self.0.clone();
        let conv_id = conv_id.to_owned();
        let members = tokio::task::spawn_blocking(move || platform.cached_group_members(&conv_id))
            .await
            .map_err(|err| anyhow::anyhow!("members_of blocking task failed: {err}"))??;
        Ok(members)
    }
}
