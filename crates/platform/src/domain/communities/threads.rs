//! 话题（Thread）：话题创建/列表/回复/订阅/扇出，回复聚合在话题内、
//! 不占频道主时间线。

use super::*;

use crate::error::{PlatformError, Result};
use crate::validate;
use crate::Platform;

use crate::domain::repo::communities::{
    community_threads as repo_community_threads, delete_thread_sub as repo_delete_thread_sub,
    fetch_thread_messages as repo_fetch_thread_messages, insert_thread as repo_insert_thread,
    insert_thread_message as repo_insert_thread_message, list_threads as repo_list_threads,
    thread_channel as repo_thread_channel, thread_community as repo_thread_community,
    thread_fanout as repo_thread_fanout, thread_subscribers as repo_thread_subscribers,
    upsert_thread_sub as repo_upsert_thread_sub,
};

/// 话题标题长度上限（与 `threads.title` TEXT 列对齐；自由文本，允许撇号等普通标点）。
const MAX_THREAD_TITLE_CHARS: usize = 200;

/// 话题标题校验：非空（去空白后）、有界、无控制字符。标题是自由文本，
/// 不走 `validate::name` 的引号元字符否决（`it's me` 合法）。
fn validate_thread_title(title: &str) -> Result<()> {
    if title.trim().is_empty() {
        return Err(PlatformError::BadInput("thread title must not be empty"));
    }
    if title.chars().count() > MAX_THREAD_TITLE_CHARS {
        return Err(PlatformError::BadInput("thread title too long"));
    }
    if title.chars().any(|c| c.is_control()) {
        return Err(PlatformError::BadInput(
            "thread title contains control characters",
        ));
    }
    Ok(())
}

impl Platform {
    // ---- 话题（Zulip 语义：聚合在话题内，不占频道主时间线） ----

    pub(crate) async fn create_thread(
        &self,
        channel: &str,
        actor: &str,
        root_seq: i64,
        title: &str,
    ) -> Result<String> {
        let channel = validate::id(channel)?;
        let actor = validate::id(actor)?;
        // ADR-28：频道权限闸门是同步读库，走 blocking pool，不在 tokio worker 上 lock。
        self.require_in_channel_offloaded(channel, actor, crate::domain::perms::Perm::CreateThread)
            .await?;
        validate_thread_title(title)?;
        if root_seq <= 0 {
            return Err(PlatformError::BadInput(
                "root_seq must reference a channel message",
            ));
        }
        // 根消息必须在频道时间线内存在。W1c：head_seq 走信箱端口（async）。
        let store = self
            .message_port()
            .ok_or_else(|| PlatformError::Mail("message store unavailable".into()))?;
        let head = store
            .head_seq((wxlike_message::OwnerType::Channel, channel))
            .await
            .map_err(PlatformError::from)?;
        if root_seq as u64 > head {
            return Err(PlatformError::BadInput("root_seq beyond channel timeline"));
        }
        let id = crate::auth::random_hex(8);
        let now = wxlike_core::types::now_ms() as i64;
        // ADR-28：帖子 + 订阅两行必须在同一事务里（repo 注释要求事务原子），
        // 而同步事务是阻塞调用；把整段事务搬进 blocking pool（spawn_blocking
        // 持有 clone 出来的 Db 与 owned 参数），不在 tokio worker 上跑 SQL。
        // 事务体抽到模块级同步 helper `insert_thread_with_subs`：async fn 原文
        // 不直接出现同步事务调用（#656 守卫规则 1 扫描 async fn 函数体原文）。
        let db = self.db().clone();
        let insert_id = id.clone();
        let insert_channel = channel.to_owned();
        let insert_title = title.to_owned();
        let insert_actor = actor.to_owned();
        let inserted = tokio::task::spawn_blocking(move || {
            insert_thread_with_subs(
                &db,
                &insert_id,
                &insert_channel,
                root_seq,
                &insert_title,
                &insert_actor,
                now,
            )
        })
        .await;
        crate::storage::join_blocking(inserted)?;
        Ok(id)
    }

    pub(crate) fn list_threads(&self, channel: &str, user: &str) -> Result<Vec<ThreadRow>> {
        let channel = validate::id(channel)?;
        let Some(community) = self.channel_community(channel)? else {
            return Err(PlatformError::NotFound);
        };
        self.require_member(&community, user)?;
        let c = self.db().acquire();
        repo_list_threads(&c, channel)
    }

    /// 社区内**全部**话题（跨频道），带回复数与"我是否订阅"。
    ///
    /// 这是 C4 的 `/api/community/{id}/threads`：客户端只需要一个入口就能把
    /// "社区里正在讨论什么"列出来，不必先枚举频道再逐个问。
    pub(crate) fn community_threads(
        &self,
        community: &str,
        user: &str,
        limit: usize,
    ) -> Result<Vec<CommunityThreadRow>> {
        let community = validate::id(community)?;
        self.require_member(community, user)?;
        let limit = limit.clamp(1, 200) as i64;
        let c = self.db().acquire();
        repo_community_threads(&c, community, user, limit)
    }

    fn thread_community(&self, thread: &str) -> Result<String> {
        let c = self.db().acquire();
        repo_thread_community(&c, thread)?.ok_or(PlatformError::NotFound)
    }

    /// 话题属于哪个频道：推送要挂回频道会话，客户端才认得这条信封。
    fn thread_channel(&self, thread: &str) -> Result<String> {
        let c = self.db().acquire();
        repo_thread_channel(&c, thread)?.ok_or(PlatformError::NotFound)
    }

    /// 话题内回复的**写入部分**：落话题自持序列（绝不写频道信箱，不变式 3），
    /// 并算出订阅且未静音的扇出名单（C3）。
    ///
    /// ADR-28 样板 ①「消息写」：改前这是一个 `async fn`，里面直接
    /// `self.db().acquire()` + `INSERT` + 再一次上锁读名单，最后还 `emit().await`——
    /// 同步 SQL 全程占住 await 上下文。现在签名回到同步，写与读仍在**同一次
    /// 阻塞执行**里按原顺序跑完（`offload`），扇出留给 handler 在 async 侧做。
    /// 返回 `(seq, channel, 扇出名单)`。
    pub(crate) fn post_thread_reply(
        &self,
        thread: &str,
        actor: &str,
        text: &str,
    ) -> Result<(i64, String, Vec<String>)> {
        let thread = validate::id(thread)?;
        let actor = validate::id(actor)?;
        let channel = self.thread_channel(thread)?;
        self.require_in_channel(&channel, actor, crate::domain::perms::Perm::PostMessage)?;
        if text.is_empty() || text.chars().count() > 5_000 {
            return Err(PlatformError::BadInput("text required"));
        }
        let seq = {
            let c = self.db().acquire();
            repo_insert_thread_message(
                &c,
                thread,
                actor,
                text,
                wxlike_core::types::now_ms() as i64,
            )?
        };
        let to: Vec<String> = {
            let roster = self.thread_fanout(thread)?;
            roster.into_iter().filter(|u| u.as_str() != actor).collect()
        };
        Ok((seq, channel.to_string(), to))
    }

    /// 话题的推送扇出名单（C3 验收项）：订阅 ∩ 仍在社区 ∩ 未静音。
    ///
    /// 信箱的 `MessageStore::members` 回答"谁拥有这个会话"，这一层回答"其中谁
    /// 要被打扰"——退订或静音只把推送拿掉，**读**话题与频道时间线都不受影响。
    pub(crate) fn thread_fanout(&self, thread: &str) -> Result<Vec<String>> {
        let thread = validate::id(thread)?;
        let community = self.thread_community(thread)?;
        let c = self.db().acquire();
        repo_thread_fanout(&c, thread, &community)
    }

    pub(crate) fn fetch_thread_messages(
        &self,
        thread: &str,
        user: &str,
        after_seq: i64,
        limit: usize,
    ) -> Result<Vec<(i64, String, String, i64)>> {
        let thread = validate::id(thread)?;
        let community = self.thread_community(thread)?;
        self.require_member(&community, user)?;
        let limit = limit.clamp(1, 200) as i64;
        let c = self.db().acquire();
        repo_fetch_thread_messages(&c, thread, after_seq, limit)
    }

    pub(crate) fn subscribe_thread(&self, thread: &str, user: &str) -> Result<()> {
        self.set_thread_subscription(thread, user, false)
    }

    /// 订阅 / 改静音状态。静音的人**仍在订阅名单里**（他要在话题列表里看得见
    /// 这条话题），只是从推送扇出名单里掉出去。
    pub(crate) fn set_thread_subscription(
        &self,
        thread: &str,
        user: &str,
        muted: bool,
    ) -> Result<()> {
        let thread = validate::id(thread)?;
        let user = validate::id(user)?;
        let community = self.thread_community(thread)?;
        self.require_member(&community, user)?;
        let c = self.db().acquire();
        repo_upsert_thread_sub(&c, thread, user, muted)
    }

    pub(crate) fn unsubscribe_thread(&self, thread: &str, user: &str) -> Result<()> {
        let thread = validate::id(thread)?;
        let community = self.thread_community(thread)?;
        self.require_member(&community, user)?;
        let c = self.db().acquire();
        repo_delete_thread_sub(&c, thread, user)?;
        Ok(())
    }

    /// 订阅名单（含静音标记）——推送用的是 `Platform::thread_fanout`。
    pub(crate) fn thread_subscribers(
        &self,
        thread: &str,
        user: &str,
    ) -> Result<Vec<ThreadSubscription>> {
        let community = self.thread_community(thread)?;
        self.require_member(&community, user)?;
        let c = self.db().acquire();
        repo_thread_subscribers(&c, thread)
    }
}

/// 同步事务助手：帖子主行 + 订阅行必须在**同一个**事务内原子写入
/// （`repo_insert_thread` 的 repo 注释要求）。
///
/// 仅在 blocking 线程（`tokio::task::spawn_blocking` 闭包）内调用：本函数是同步
/// fn，内部事务会阻塞当前线程；async `create_thread` 只在
/// `spawn_blocking(move || insert_thread_with_subs(...))` 里调用它，使 async fn
/// 原文不出现同步事务调用（#656 ADR-28 守卫规则 1 只扫 async fn 函数体）。
///
/// 参数为普通 owned/借用数据，配合 clone 出来的 [`crate::db::Db`] 可整体移入
/// `'static` 阻塞闭包；事务语义、返回值与错误传播与原内联实现完全一致。
fn insert_thread_with_subs(
    db: &crate::db::Db,
    id: &str,
    channel: &str,
    root_seq: i64,
    title: &str,
    actor: &str,
    now: i64,
) -> Result<()> {
    db.with_tx(|c| repo_insert_thread(c, id, channel, root_seq, title, actor, now))
}

#[cfg(test)]
mod security_tests {
    use super::*;
    use crate::Platform;

    /// #654：话题标题必须非空、有界、无控制字符（纯函数边界钉死）。
    #[test]
    fn thread_title_validation_rejects_empty_oversized_and_control_chars() {
        assert!(validate_thread_title("").is_err());
        assert!(validate_thread_title("   \n\t ").is_err());
        assert!(validate_thread_title(&"题".repeat(201)).is_err());
        assert!(validate_thread_title("bad\ntitle").is_err());
        // 200 字边界与含撇号的自由文本合法。
        assert!(validate_thread_title(&"题".repeat(200)).is_ok());
        assert!(validate_thread_title("正常标题 it's me").is_ok());
    }

    /// 真实路径：`create_thread` 在鉴权后、查信箱 head_seq 前校验标题，
    /// 空/纯空白标题无需先发频道消息即被拒。
    #[tokio::test]
    async fn create_thread_empty_title_rejected_on_real_path() {
        let p = Platform::in_memory().unwrap();
        let owner = p.register("owner", "pw").unwrap();
        let community = p.create_community(&owner, "社群", 10).unwrap();
        let channel = p
            .create_channel(&community, &owner, "综合", "text")
            .unwrap();
        assert!(p.create_thread(&channel, &owner, 1, "   ").await.is_err());
        assert!(p.create_thread(&channel, &owner, 1, "").await.is_err());
    }
}
