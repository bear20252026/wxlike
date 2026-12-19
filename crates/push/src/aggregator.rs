//! P3 通知聚合 + 多级免打扰（合同 §3.13，ADR-19 决策层，goim 分层推送设计）。
//!
//! 决策/传输分离（不变式 5）：本模块是**决策层**——离线事件进来，先过多级
//! 免打扰规则，再进聚合窗口；窗口到期才把折叠后的摘要交给传输层
//! （[`crate::DispatchHook`] → provider）。`push-gateway` 永远只收"已决策"
//! 的最终通知。
//!
//! 多级免打扰（按会话/频道粒度 + 关键词）：
//! * `All` —— 正常推送（默认）；
//! * `MentionOnly` —— 仅 @我 才推（群/频道高频消息的解药）；
//! * `None` —— 完全静音；
//! * `keywords` 黑名单：正文预览命中任一关键词即不推。
//!
//! 聚合（goim"活跃实时/非活跃聚合"的窗口化落法）：同一会话窗口内的多条
//! 消息折叠为一条摘要任务，`count` 与 `last_from` 供客户端渲染"群X：张三
//! 等 5 人发来 8 条消息"。

use std::collections::HashMap;
use std::sync::{Arc, Weak};

/// 会话级免打扰级别。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MuteLevel {
    /// 正常推送。
    #[default]
    All,
    /// 仅 @我 才推。
    MentionOnly,
    /// 完全静音。
    None,
}

impl MuteLevel {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "all" => Some(Self::All),
            "mention" => Some(Self::MentionOnly),
            "none" => Some(Self::None),
            _ => None,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::All => "all",
            Self::MentionOnly => "mention",
            Self::None => "none",
        }
    }
}

/// 一条会话的免打扰规则（级别 + 关键词黑名单）。
#[derive(Clone, Debug, PartialEq, Default)]
pub struct MuteRule {
    pub level: MuteLevel,
    pub keywords: Vec<String>,
}

impl MuteRule {
    pub fn new(level: MuteLevel, keywords: &[String]) -> Self {
        Self {
            level,
            keywords: keywords.to_vec(),
        }
    }
}

/// 一次待决通知的最小事实（不含正文——与 crate 铁律一致）。
#[derive(Clone, Debug, PartialEq)]
pub struct PendingPush {
    pub conv_id: String,
    pub from_user: String,
    /// 是否点名了收件人（@我 / 直聊天然算点名）。
    pub mentioned: bool,
    /// 正文预览仅供关键词过滤，不进入摘要 payload。
    pub preview: String,
    pub at_ms: u64,
}

/// 折叠后的摘要推送任务（传输层拿到的最终形态）。
#[derive(Clone, Debug, PartialEq)]
pub struct AggregatedPush {
    pub conv_id: String,
    pub count: u64,
    /// 最近一位发送者（"群X：张三 等 N 人"）。
    pub last_from: String,
    /// 是否包含 @收件人 的消息（客户端可据此渲染强提醒）。
    pub mentioned: bool,
    pub first_at_ms: u64,
    pub last_at_ms: u64,
}

/// 免打扰 + 聚合的纯决策函数：这条消息要不要进入推送管道？
///
/// 直聊（`direct = true`）天然视为点名，`MentionOnly` 也放行；群/频道帧按
/// 级别与关键词裁决。`rules` 缺省 = `All`（不过滤）。
pub fn should_notify(rule: Option<&MuteRule>, direct: bool, pending: &PendingPush) -> bool {
    let Some(rule) = rule else {
        return true;
    };
    // 关键词黑名单：命中即不推（级别再宽松也不推）
    for kw in &rule.keywords {
        if !kw.is_empty() && pending.preview.contains(kw.as_str()) {
            return false;
        }
    }
    if direct {
        return rule.level != MuteLevel::None;
    }
    match rule.level {
        MuteLevel::All => true,
        MuteLevel::MentionOnly => pending.mentioned,
        MuteLevel::None => false,
    }
}

/// 判定一条离线信封是否点名了 `user_id`：
/// - 直聊（`d-` 前缀）：收件人列表包含该用户即天然点名；
/// - 群/频道：解析 `mention` 自定义 payload 的 `user_ids`（@我 标记）。
///
/// 旧实现用 `!conv_id.starts_with("g-")` 把所有群消息一律判为“未点名”，
/// 导致群里的 @mention 在 `MentionOnly` 免打扰下被错误屏蔽。
fn env_mentions_user(env: &Envelope, user_id: &str) -> bool {
    if env.conv_id.starts_with("d-") {
        return env.to.iter().any(|to| to == user_id);
    }
    if let MsgBody::Custom { kind, payload } = &env.body {
        if kind == wxlike_core::custom_kind::MENTION {
            return payload
                .get("user_ids")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str())
                        .any(|id| id == user_id)
                })
                .unwrap_or(false);
        }
    }
    false
}

/// 聚合器：按 (user, conv) 缓冲窗口内的离线事件；`flush` 把到期的缓冲折叠
/// 成每会话一条摘要任务。
///
/// 纯内存、无锁快照由调用方持锁；线程化（每用户 flush 定时器）是 server
/// 装配的事——决策逻辑保持可单测。
#[derive(Default)]
pub struct Aggregator {
    /// user -> conv -> 窗口内待决条目（保留最早/最晚时间与 mentioned 并集）。
    buffer: HashMap<String, HashMap<String, Buffered>>,
}

#[derive(Clone, Debug)]
struct Buffered {
    count: u64,
    mentioned: bool,
    last_from: String,
    first_at_ms: u64,
    last_at_ms: u64,
    /// 首条是否已走实时推送（hook 层成功发出后置位）。flush 时据此跳过首条
    /// 重复、并把摘要计数扣减 1，避免 30s 后把已即时推送的首条再推一遍。
    immediate_sent: bool,
}

/// 聚合窗口：同会话此窗口内的事件折叠为一条（goim 非活跃聚合的窗口参数）。
pub const AGGREGATION_WINDOW_MS: u64 = 30_000;
/// 每个用户最多缓存的会话数（超出淘汰最早开始的会话），防止单用户缓冲无限增长。
const MAX_BUFFERED_CONVS_PER_USER: usize = 64;
/// 全局最多缓存的用户数（超出淘汰最早有缓冲的用户），防止离线事件洪泛撑爆内存。
const MAX_BUFFERED_USERS: usize = 2048;

impl Aggregator {
    pub fn new() -> Self {
        Self::default()
    }

    /// 一条离线事件进缓冲。返回 `Some(count)` = 该会话窗口内的当前条数
    /// （首条时为 1——调用方可立即推送首条，其余等窗口，即"首条实时、
    /// 后续聚合"的 goim 两段式）。
    pub fn push(&mut self, user: &str, pending: PendingPush) -> u64 {
        let convs = self.buffer.entry(user.to_string()).or_default();
        let entry = convs.entry(pending.conv_id.clone()).or_insert(Buffered {
            count: 0,
            mentioned: false,
            last_from: String::new(),
            first_at_ms: pending.at_ms,
            last_at_ms: pending.at_ms,
            immediate_sent: false,
        });
        entry.count += 1;
        entry.mentioned |= pending.mentioned;
        entry.last_from = pending.from_user;
        entry.last_at_ms = entry.last_at_ms.max(pending.at_ms);
        let count = entry.count;
        self.enforce_limits();
        count
    }

    /// 标记某会话窗口的首条已成功实时发出。flush 时首条不再重复进摘要，
    /// 摘要计数相应扣减 1。幂等。
    pub fn mark_immediate(&mut self, user: &str, conv: &str) {
        if let Some(entry) = self
            .buffer
            .get_mut(user)
            .and_then(|convs| convs.get_mut(conv))
        {
            entry.immediate_sent = true;
        }
    }

    /// 内存上限：先按每用户会话数淘汰最早窗口，再按全局用户数淘汰最早用户，
    /// 保证离线事件洪泛下缓冲有界（淘汰的是尚未到期的聚合，属 best-effort）。
    fn enforce_limits(&mut self) {
        for convs in self.buffer.values_mut() {
            while convs.len() > MAX_BUFFERED_CONVS_PER_USER {
                let oldest = convs
                    .iter()
                    .min_by_key(|(_, b)| (b.first_at_ms, b.last_at_ms))
                    .map(|(k, _)| k.clone());
                if let Some(k) = oldest {
                    convs.remove(&k);
                } else {
                    break;
                }
            }
        }
        while self.buffer.len() > MAX_BUFFERED_USERS {
            let oldest_user = self
                .buffer
                .iter()
                .min_by_key(|(_, convs)| {
                    convs
                        .values()
                        .map(|b| b.first_at_ms)
                        .min()
                        .unwrap_or(u64::MAX)
                })
                .map(|(u, _)| u.clone());
            if let Some(u) = oldest_user {
                self.buffer.remove(&u);
            } else {
                break;
            }
        }
    }

    /// 冲刷某用户全部到期的缓冲（`now_ms` 起算窗口）。返回折叠后的摘要任务
    /// 并清空对应缓冲；未到窗口的会话保留。
    pub fn flush(&mut self, user: &str, now_ms: u64) -> Vec<AggregatedPush> {
        let Some(convs) = self.buffer.get_mut(user) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let convs_snapshot: Vec<String> = convs.keys().cloned().collect();
        for conv in convs_snapshot {
            if let Some(push) = Self::expire_one_conversation(convs, &conv, now_ms) {
                out.push(push);
            }
        }
        if convs.is_empty() {
            self.buffer.remove(user);
        }
        out
    }

    /// 处理单个会话的到期缓冲：到期则折叠为摘要并从缓冲移除；未到期返回 `None`。
    fn expire_one_conversation(
        convs: &mut HashMap<String, Buffered>,
        conv: &str,
        now_ms: u64,
    ) -> Option<AggregatedPush> {
        let entry = convs.get(conv)?;
        // 到期判定：首条事件起算超窗（goim 窗口化聚合的窗口参数）
        if now_ms.saturating_sub(entry.first_at_ms) < AGGREGATION_WINDOW_MS {
            return None;
        }
        // 先把字段拷出，再 remove，避免可变借用与只读借用交叠。
        let immediate_sent = entry.immediate_sent;
        let count = entry.count;
        let last_from = entry.last_from.clone();
        let mentioned = entry.mentioned;
        let first_at_ms = entry.first_at_ms;
        let last_at_ms = entry.last_at_ms;
        convs.remove(conv);
        // 首条已实时推送：窗口内只有首条时不再发摘要（否则 30s 后重复）；
        // 有多条时摘要只覆盖首条之后的消息，计数扣减 1。
        let summary_count = if immediate_sent {
            count.saturating_sub(1)
        } else {
            count
        };
        if summary_count == 0 {
            return None;
        }
        Some(AggregatedPush {
            conv_id: conv.to_string(),
            count: summary_count,
            last_from,
            mentioned,
            first_at_ms,
            last_at_ms,
        })
    }

    /// 某用户缓冲中的会话数（观测面）。
    pub fn buffered_convs(&self, user: &str) -> usize {
        self.buffer.get(user).map(|c| c.len()).unwrap_or(0)
    }
}

impl Aggregator {
    /// 冲刷**全部用户**的到期缓冲（后台冲刷循环节拍用）。
    pub fn flush_all(&mut self, now_ms: u64) -> Vec<(String, AggregatedPush)> {
        let users: Vec<String> = self.buffer.keys().cloned().collect();
        let mut out = Vec::new();
        for user in users {
            for task in self.flush(&user, now_ms) {
                out.push((user.clone(), task));
            }
        }
        out
    }
}

// ---------------------------------------------------------------------------
// AggregatingDispatchHook：离线事件 → 免打扰裁决 → 首条实时/后续聚合
// → 窗口到期发摘要。不变式 5：传输层（provider）只收已决策的最终通知。
// ---------------------------------------------------------------------------

use crate::{DispatchHook, PushPayload};
use wxlike_core::{Envelope, MsgBody};

/// 免打扰规则查询（server 用平台 notification_settings 表实现）。
/// `None` = 该会话无规则（默认 All 放行）。
#[async_trait::async_trait]
pub trait MuteRuleDirectory: Send + Sync + 'static {
    async fn rule_of(&self, user: &str, conv: &str) -> Option<MuteRule>;
}

/// 聚合式离线推送钩子，实现 [`wxlike_net::OfflinePush`]。
///
/// 两段式（goim）：会话首条**实时**发出（最快感知），窗口内的后续消息只进
/// 缓冲；到期由后台冲刷循环发一条 `count>1` 的摘要。免打扰在进缓冲前裁决
/// ——被静音的消息从不进入推送管道。收件人设备查询沿用内层 [`DispatchHook`]
/// 的目录与 provider。
pub struct AggregatingDispatchHook {
    inner: std::sync::Arc<DispatchHook>,
    rules: std::sync::Arc<dyn MuteRuleDirectory>,
    agg: std::sync::Mutex<Aggregator>,
    /// 后台冲刷任务句柄：保留所有权，避免 `tokio::spawn` 后 JoinHandle 被丢弃
    /// 而完全脱管（任务仍随进程存活，但句柄可被观测/后续取消）。
    flush_task: std::sync::Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// drop 时通知后台循环退出；循环只持有 [`Weak`]，不形成强引用环。
    cancel: Arc<tokio::sync::Notify>,
}

impl Drop for AggregatingDispatchHook {
    fn drop(&mut self) {
        // 唤醒可能正挂在 select! 上的循环；并 abort 句柄确保任务尽快退出，
        // 避免强引用 Arc 让后台任务在外部 Arc 全部 drop 后仍永久存活（issue #653 问题 8）。
        self.cancel.notify_waiters();
        if let Ok(mut task) = self.flush_task.lock() {
            if let Some(handle) = task.take() {
                handle.abort();
            }
        }
    }
}

impl AggregatingDispatchHook {
    /// 构造并拉起后台冲刷循环（每 `window_ms/4` 检查一次到期缓冲）。
    /// 必须在 tokio 运行时上下文中调用（server 的 start_stack 满足）。
    pub fn spawn(
        inner: std::sync::Arc<DispatchHook>,
        rules: std::sync::Arc<dyn MuteRuleDirectory>,
        window_ms: u64,
    ) -> std::sync::Arc<Self> {
        let cancel = Arc::new(tokio::sync::Notify::new());
        let hook = std::sync::Arc::new(Self {
            inner,
            rules,
            agg: std::sync::Mutex::new(Aggregator::new()),
            flush_task: std::sync::Mutex::new(None),
            cancel: cancel.clone(),
        });
        // 冲刷循环：window/4 节拍；只传 Weak，外部 Arc 释放后任务可自行退出。
        let interval = (window_ms / 4).max(50);
        let handle = tokio::spawn(flush_loop(Arc::downgrade(&hook), interval, cancel));
        *hook
            .flush_task
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(handle);
        hook
    }
}

/// window/4 节拍地检查到期缓冲，到期就发一条摘要。
///
/// 循环只持有 [`Weak`]：外部 [`Arc`] 全部 drop 后 `upgrade` 失败即退出；
/// 同时监听取消信号，hook drop 时由 [`Drop`] 唤醒/abort，任务不泄漏。
async fn flush_loop(
    hook: Weak<AggregatingDispatchHook>,
    interval_ms: u64,
    cancel: Arc<tokio::sync::Notify>,
) {
    let mut tick = tokio::time::interval(std::time::Duration::from_millis(interval_ms));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = tick.tick() => {
                let Some(hook) = hook.upgrade() else {
                    break;
                };
                flush_once(&hook).await;
            }
            _ = cancel.notified() => break,
        }
    }
}

async fn flush_once(hook: &AggregatingDispatchHook) {
    let now = wxlike_core::types::now_ms();
    let due = {
        let mut agg = hook
            .agg
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        agg.flush_all(now)
    };
    for (user, task) in due {
        let payload = PushPayload {
            from_user: task.last_from,
            conv_id: task.conv_id,
            count: Some(task.count),
        };
        if let Err(err) = hook.inner.dispatch_devices(&user, &payload).await {
            eprintln!("[push] aggregated send to {user} failed: {err:#}");
        }
    }
}

#[async_trait::async_trait]
impl wxlike_net::OfflinePush for AggregatingDispatchHook {
    async fn user_offline(&self, user_id: &str, env: &Envelope) {
        let conv_id = env.conv_id.clone();
        let pending = PendingPush {
            conv_id: conv_id.clone(),
            from_user: env.sender.clone(),
            // 直聊按 env.to 判定点名；群/频道解析 mention 自定义 payload 的
            // user_ids（hub @改写路径保证只把 mention 帧发给被点名者）。
            mentioned: env_mentions_user(env, user_id),
            preview: String::new(),
            at_ms: wxlike_core::types::now_ms(),
        };
        let rule = self.rules.rule_of(user_id, &conv_id).await;
        if !should_notify(rule.as_ref(), conv_id.starts_with("d-"), &pending) {
            return; // 免打扰：从不进管道
        }

        let immediate = {
            let mut agg = self
                .agg
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            agg.push(user_id, pending) == 1
        };
        if immediate {
            // 首条实时（goim 两段式的前段）；成功后标记，flush 不再重复首条。
            match self
                .inner
                .dispatch_devices(user_id, &crate::PushPayload::of(env))
                .await
            {
                Ok(_) => {
                    let mut agg = self
                        .agg
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    agg.mark_immediate(user_id, &conv_id);
                }
                Err(err) => {
                    // 发送失败不标记：窗口到期时摘要会把首条一并补发，避免丢失。
                    eprintln!("[push] immediate send to {user_id} failed: {err:#}");
                }
            }
        }
        // 后续消息等冲刷循环的摘要
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pending(conv: &str, from: &str, mentioned: bool, preview: &str, at: u64) -> PendingPush {
        PendingPush {
            conv_id: conv.into(),
            from_user: from.into(),
            mentioned,
            preview: preview.into(),
            at_ms: at,
        }
    }

    #[test]
    fn mute_levels_gate_group_but_direct_is_special() {
        let mention_rule = MuteRule::new(MuteLevel::MentionOnly, &[]);
        // 群帧：MentionOnly 只放行 @我
        assert!(!should_notify(
            Some(&mention_rule),
            false,
            &pending("g-1", "a", false, "hello", 1)
        ));
        assert!(should_notify(
            Some(&mention_rule),
            false,
            &pending("g-1", "a", true, "@bob look", 1)
        ));
        // 直聊天然点名：MentionOnly 也推
        assert!(should_notify(
            Some(&mention_rule),
            true,
            &pending("d-a~b", "a", false, "hi", 1)
        ));
        // None 级别：直聊也静音
        let none_rule = MuteRule::new(MuteLevel::None, &[]);
        assert!(!should_notify(
            Some(&none_rule),
            true,
            &pending("d-a~b", "a", true, "hi", 1)
        ));
        // 无规则 = 全推
        assert!(should_notify(
            None,
            false,
            &pending("g-1", "a", false, "x", 1)
        ));
    }

    #[test]
    fn keyword_blocklist_overrides_level() {
        let rule = MuteRule::new(MuteLevel::All, &["广告".into(), "加微".into()]);
        assert!(!should_notify(
            Some(&rule),
            true,
            &pending("d-a~b", "x", true, "最新广告不要错过", 1)
        ));
        assert!(!should_notify(
            Some(&rule),
            true,
            &pending("d-a~b", "x", true, "加我加微 xxx", 1)
        ));
        assert!(should_notify(
            Some(&rule),
            true,
            &pending("d-a~b", "x", true, "正常聊天", 1)
        ));
    }

    #[test]
    fn aggregator_collapses_burst_into_one_summary() {
        let mut agg = Aggregator::new();
        let user = "bob";
        // 窗口内同会话 3 条：首条计数 1，后续 2、3
        assert_eq!(agg.push(user, pending("g-big", "a", false, "m1", 1_000)), 1);
        assert_eq!(
            agg.push(user, pending("g-big", "b", true, "m2 @bob", 2_000)),
            2
        );
        assert_eq!(agg.push(user, pending("g-big", "a", false, "m3", 3_000)), 3);
        assert_eq!(agg.buffered_convs(user), 1);

        // 窗口未到（首条起 5s < 30s）不冲刷
        assert!(agg.flush(user, 6_000).is_empty());

        // 到期冲刷：折叠为一条，mentioned 并集保留、last_from 为最新
        let due = agg.flush(user, 31_000);
        assert_eq!(due.len(), 1);
        let task = &due[0];
        assert_eq!(task.conv_id, "g-big");
        assert_eq!(task.count, 3);
        assert!(task.mentioned, "m2 点名了 bob");
        assert_eq!(task.last_from, "a");
        assert_eq!(task.first_at_ms, 1_000);
        assert_eq!(task.last_at_ms, 3_000);

        // 冲刷后缓冲清空
        assert_eq!(agg.buffered_convs(user), 0);
        assert!(agg.flush(user, 40_000).is_empty());
    }

    #[test]
    fn aggregator_keeps_conversations_separate() {
        let mut agg = Aggregator::new();
        agg.push("u", pending("g-1", "a", false, "x", 1_000));
        agg.push("u", pending("g-2", "b", false, "y", 1_100));
        agg.push("v", pending("g-1", "c", false, "z", 1_200));
        assert_eq!(agg.buffered_convs("u"), 2);
        assert_eq!(agg.buffered_convs("v"), 1);

        // g-1@u 先到期（窗口按各自首条起算）；g-2 晚 100ms 属下个窗口
        let due = agg.flush("u", 31_000);
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].conv_id, "g-1");
        assert_eq!(agg.buffered_convs("u"), 1, "g-2 窗口未到");
        assert_eq!(agg.buffered_convs("v"), 1, "v 互不影响");

        // g-2 到期冲刷；v 到期冲刷
        let due = agg.flush("u", 31_200);
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].conv_id, "g-2");
        let _ = agg.flush("v", 31_200);
        assert_eq!(agg.buffered_convs("u"), 0);
    }

    #[test]
    fn filter_and_aggregator_compose() {
        // 组合语义：被免打扰拦下的消息不进聚合缓冲
        let rule = MuteRule::new(MuteLevel::None, &[]);
        let mut agg = Aggregator::new();
        let events = [
            pending("g-x", "a", false, "one", 1_000),
            pending("g-x", "b", false, "two", 2_000),
        ];
        for e in &events {
            if should_notify(Some(&rule), false, e) {
                agg.push("bob", e.clone());
            }
        }
        assert_eq!(agg.buffered_convs("bob"), 0, "全部被 None 级别拦下");
    }

    #[test]
    fn immediate_first_message_is_not_duplicated_at_flush() {
        let user = "bob";
        // 只有首条且已实时发出：到期 flush 不再产生摘要（修复 30s 后重复推送）。
        let mut agg = Aggregator::new();
        agg.push(user, pending("g-1", "a", false, "m1", 1_000));
        agg.mark_immediate(user, "g-1");
        assert!(agg.flush(user, 31_000).is_empty());
        assert_eq!(agg.buffered_convs(user), 0);

        // 首条实时 + 窗口内第二条：摘要只覆盖第二条（count=1），不重复首条。
        let mut agg = Aggregator::new();
        agg.push(user, pending("g-1", "a", false, "m1", 1_000));
        agg.mark_immediate(user, "g-1");
        agg.push(user, pending("g-1", "b", true, "m2", 2_000));
        let due = agg.flush(user, 31_000);
        assert_eq!(due.len(), 1);
        assert_eq!(
            due[0].count, 1,
            "summary covers only the post-immediate message"
        );
    }

    #[test]
    fn buffer_is_bounded_under_conversation_and_user_flood() {
        // 单用户超过每用户会话上限：只保留 MAX_BUFFERED_CONVS_PER_USER 个。
        let mut agg = Aggregator::new();
        for i in 0..(MAX_BUFFERED_CONVS_PER_USER + 10) {
            agg.push(
                "u",
                pending(&format!("g-{i}"), "a", false, "x", 1_000 + i as u64),
            );
        }
        assert!(agg.buffered_convs("u") <= MAX_BUFFERED_CONVS_PER_USER);

        // 全局用户上限：超出后淘汰最早用户，buffer 有界。
        let mut agg = Aggregator::new();
        for u in 0..(MAX_BUFFERED_USERS + 10) {
            agg.push(&format!("user-{u}"), pending("g-1", "a", false, "x", 1_000));
        }
        assert!(agg.buffer.len() <= MAX_BUFFERED_USERS);
    }

    #[test]
    fn env_mentions_user_parses_dm_and_group_payload() {
        // 直聊：env.to 含该用户即点名。
        let mut dm = Envelope::text("d-a~b", "alice", 1, "hi");
        dm.to = vec!["bob".into()];
        assert!(env_mentions_user(&dm, "bob"));
        assert!(!env_mentions_user(&dm, "carol"));

        // 群普通文本：不点名（旧实现会因 g- 前缀一律判否，这里验证非 mention 也为否）。
        let mut group = Envelope::text("g-1", "alice", 1, "hello");
        group.to = vec!["bob".into(), "carol".into()];
        assert!(!env_mentions_user(&group, "bob"));

        // 群 mention payload：user_ids 命中才点名（修复群 @mention 被硬编码屏蔽）。
        group.body = MsgBody::Custom {
            kind: wxlike_core::custom_kind::MENTION.to_string(),
            payload: serde_json::json!({"text": "@bob", "user_ids": ["bob", "dave"]}),
        };
        assert!(env_mentions_user(&group, "bob"));
        assert!(!env_mentions_user(&group, "carol"));
    }

    // ------------------------------------------------------------------
    // 后台冲刷循环生命周期：Weak + 取消信号，drop 后任务必须退出不泄漏
    // ------------------------------------------------------------------

    struct StubDeviceDirectory;

    #[async_trait::async_trait]
    impl crate::DeviceDirectory for StubDeviceDirectory {
        async fn devices_of(&self, _user_id: &str) -> anyhow::Result<Vec<(String, String)>> {
            Ok(Vec::new())
        }
    }

    struct StubMuteRules;

    #[async_trait::async_trait]
    impl MuteRuleDirectory for StubMuteRules {
        async fn rule_of(&self, _user: &str, _conv: &str) -> Option<MuteRule> {
            None
        }
    }

    fn test_hook(
        cancel: std::sync::Arc<tokio::sync::Notify>,
    ) -> std::sync::Arc<AggregatingDispatchHook> {
        let inner = std::sync::Arc::new(DispatchHook::new(
            std::sync::Arc::new(StubDeviceDirectory),
            std::sync::Arc::new(crate::NoopProvider::new()),
        ));
        std::sync::Arc::new(AggregatingDispatchHook {
            inner,
            rules: std::sync::Arc::new(StubMuteRules),
            agg: std::sync::Mutex::new(Aggregator::new()),
            flush_task: std::sync::Mutex::new(None),
            cancel,
        })
    }

    /// 外部 Arc 全部 drop 后，循环持有的 Weak 升级失败，任务必须退出。
    #[tokio::test]
    async fn flush_loop_exits_after_hook_dropped() {
        let cancel = std::sync::Arc::new(tokio::sync::Notify::new());
        let hook = test_hook(cancel.clone());
        let weak = std::sync::Arc::downgrade(&hook);
        let handle = tokio::spawn(flush_loop(weak, 50, cancel));
        drop(hook);

        tokio::time::timeout(std::time::Duration::from_secs(2), handle)
            .await
            .expect("flush_loop must exit after hook drop")
            .expect("flush_loop task must not panic");
    }

    /// 取消信号触发 select! 退出（长节拍下也能立即响应，不依赖下一次 tick）。
    #[tokio::test]
    async fn flush_loop_exits_on_cancel_signal() {
        let cancel = std::sync::Arc::new(tokio::sync::Notify::new());
        let hook = test_hook(cancel.clone());
        let weak = std::sync::Arc::downgrade(&hook);
        let handle = tokio::spawn(flush_loop(weak, 60_000, cancel.clone()));
        // notify_one 存一个许可：即使任务尚未进入 select，下一次 notified() 也立即完成。
        cancel.notify_one();

        tokio::time::timeout(std::time::Duration::from_secs(2), handle)
            .await
            .expect("flush_loop must exit on cancel")
            .expect("flush_loop task must not panic");
        drop(hook);
    }
}
