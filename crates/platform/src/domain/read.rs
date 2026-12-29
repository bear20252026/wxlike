//! P3 读扩散接线：把**已存在**的信箱能力暴露成 HTTP。
//!
//! 重要：这里不新建表、不新建游标。序列号、已读游标、未读数、五层同步指令
//! 全部来自 [`wxlike_message::MessageStore`]（`crates/message`，ADR-16/17）。
//! 之前我在 platform 层另写了一套 `read_cursor`，与它重复，已回滚——见
//! `docs/p3-mailbox.md`。
//!
//! 本模块只解决一件事：**会话 id → 属主三元组**（owner_type, owner_id）。
//! 信箱按属主组织，而 HTTP 拿到的是 conv_id，所以需要一张映射表。direct 的
//! `d-a~b` 可以推出来，群与频道是随机 id，必须落表（`conv_owner`）。
//!
//! 当前覆盖：channel（`communities::send_channel_message` 已写入信箱）。
//! direct/group 仍走 `core::Store` 扇出，**未镜像进信箱**，因此它们的
//! `unread` 会是 0——这是接线未完成，不是算错。
//!
//! 参与者闸门（AUTHZ-012 / #230）：三个入口都先过
//! `Platform::assert_conv_participant`——登录不等于有资格读这个会话。
//!
//! **领域层**：本模块只含业务规则与类型，SQL 一律走 [`crate::domain::repo::read`]。

use crate::error::{PlatformError, Result};
use crate::storage::StorageConnection;
use crate::Platform;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

use super::repo::read::{owner_kind, set_owner_kind as set_owner_kind_row};

/// W1c：端口错误 → 平台错误，与 [`mail`] 保持同一 `Mail` 映射语义。
pub(crate) fn mail_port<T>(
    r: std::result::Result<T, wxlike_message::MessageStorePortError>,
) -> Result<T> {
    r.map_err(|e| PlatformError::Mail(e.to_string()))
}

/// 同步领域入口等待异步信箱端口的受控桥。
///
/// 仅用于仍为同步签名、且生产调用方已位于 `spawn_blocking` 的历史领域方法
/// （成员快照刷新等）；async 路径应直接 `.await` 端口。多线程 runtime 下在
/// 作用域线程经同一 runtime 的 `Handle::block_on` 驱动（不新建长期 runtime），
/// current-thread/无 runtime 的测试上下文使用临时 current-thread runtime。
pub fn block_on_message_port<F, T>(future: F) -> Result<T>
where
    F: std::future::Future<Output = std::result::Result<T, wxlike_message::MessageStorePortError>>
        + Send,
    T: Send,
{
    fn map<T>(r: std::result::Result<T, wxlike_message::MessageStorePortError>) -> Result<T> {
        mail_port(r)
    }
    match tokio::runtime::Handle::try_current() {
        Ok(handle) if handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => {
            let out = std::thread::scope(|scope| {
                scope
                    .spawn(|| handle.block_on(future))
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            });
            map(out)
        }
        Ok(_) => std::thread::scope(|scope| {
            scope
                .spawn(|| {
                    tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .map_err(|e| {
                            PlatformError::Internal(format!("mailbox helper runtime: {e}"))
                        })
                        .and_then(|rt| map(rt.block_on(future)))
                })
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
        }),
        Err(_) => tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| PlatformError::Internal(format!("mailbox helper runtime: {e}")))
            .and_then(|rt| map(rt.block_on(future))),
    }
}

/// 待写入信箱的成员快照任务：在阻塞线程里收集好属主与成员名单，
/// 由 async 请求路径直接 `.await` 端口执行，不再经 [`block_on_message_port`]
/// 同步桥在阻塞池里再套一层 `Handle::block_on`。
///
/// 快照任务只持有可跨线程移动的 `Arc<dyn MessageStorePort>` 与已归集数据；
/// 不持有 `StorageConnection` 锁守卫，因此不会跨 `await` 持锁。
#[derive(Clone)]
pub struct PendingMemberSnapshot {
    store: Arc<dyn wxlike_message::MessageStorePort>,
    owner_type: wxlike_message::OwnerType,
    owner_id: String,
    member_ids: Vec<String>,
}

impl PendingMemberSnapshot {
    /// 用已归集的属主与成员名单构造任务（成员名单读取由调用方在阻塞池完成）。
    pub fn new(
        store: Arc<dyn wxlike_message::MessageStorePort>,
        owner_type: wxlike_message::OwnerType,
        owner_id: &str,
        member_ids: Vec<String>,
    ) -> Self {
        Self {
            store,
            owner_type,
            owner_id: owner_id.to_owned(),
            member_ids,
        }
    }

    /// 把成员快照全量重置进信箱（async 路径直接 await）。
    pub async fn apply(self) -> Result<()> {
        mail_port(
            self.store
                .reset_member_snapshot((self.owner_type, &self.owner_id), &self.member_ids)
                .await,
        )
    }

    /// 同步领域方法等待快照写入。调用方必须已位于阻塞池/非 async 上下文中，
    /// 与 [`block_on_message_port`] 的约束相同。
    pub fn apply_blocking(self) -> Result<()> {
        block_on_message_port(
            self.store
                .reset_member_snapshot((self.owner_type, &self.owner_id), &self.member_ids),
        )
    }
}

/// 直聊 id 的两半；不是恰好 `d-a~b` 形状就返回 `None`。
///
/// 畸形 id（`d-a~b~c`、空段）不猜参与者——宁可拒绝也不放行。
fn direct_participants(conv: &str) -> Option<(&str, &str)> {
    let mut parts = conv.strip_prefix("d-")?.split('~');
    let a = parts.next()?;
    let b = parts.next()?;
    if parts.next().is_some() || a.is_empty() || b.is_empty() {
        return None;
    }
    Some((a, b))
}

/// 未读快照（全部来自信箱）。
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct UnreadView {
    pub conv: String,
    /// 属主类型：direct / group / channel。
    pub owner: String,
    /// 信箱最新序列号。
    pub head_seq: u64,
    /// 我的已读游标。
    pub read_seq: u64,
    /// `head_seq − read_seq`。
    pub unread: u64,
}

/// 五层差分指令（原样透出 `MessageStore::sync_plan` 的判定）。
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "directive", rename_all = "snake_case")]
pub enum SyncView {
    UpToDate,
    Delta { since_version: u64 },
    BatchCollapse,
    FullResync,
}

impl Platform {
    /// 会话 → 属主类型。direct 由 id 推导，其余查 `conv_owner`。
    pub(crate) fn owner_kind_of(&self, conv: &str) -> Result<wxlike_message::OwnerType> {
        let c = self.db().acquire();
        owner_kind_on_port(&c, conv)
    }

    /// 登记会话属主（建群 / 建频道时调用）。幂等。
    /// #684 3B-2f：关系域建群路径迁入 server 后仍需登记属主，提升为 `pub`。
    pub(crate) fn set_owner_kind(&self, conv: &str, kind: wxlike_message::OwnerType) -> Result<()> {
        let name = match kind {
            wxlike_message::OwnerType::Direct => "direct",
            wxlike_message::OwnerType::Group => "group",
            wxlike_message::OwnerType::Channel => "channel",
        };
        let c = self.db().acquire();
        set_owner_kind_row(&c, conv, name)?;
        Ok(())
    }

    /// 这个用户能不能读这个会话（直聊看 id 两半，群看成员表）。
    ///
    /// 与 `server::authorize_conv` 同一条规则；wallet 等平台域与 server 组合根
    /// （经 `ConversationAccess` 门面）都调它。#683 前它住在已删除的
    /// `domain/media.rs`（媒体下载授权复用），旧媒体 REST 面删除后迁到会话读域
    /// `domain/read.rs`，避免这条通用授权方法随 media 模块一起消失。
    pub(crate) fn may_read_conv(&self, user_id: &str, conv_id: &str) -> bool {
        if let Some(rest) = conv_id.strip_prefix("d-") {
            let mut parts = rest.split('~');
            let (Some(a), Some(b), None) = (parts.next(), parts.next(), parts.next()) else {
                return false;
            };
            return a == user_id || b == user_id;
        }
        // #684 3B-2f：群成员判定经关系事实端口（server RelationsService 注入）。
        self.rel_is_group_member(conv_id, user_id).unwrap_or(false)
    }

    /// 调用者是不是这个会话的参与者（AUTHZ-012 / #230）。
    ///
    /// 直聊 id `d-a~b` 可预测（uid 能从好友列表/群成员拿到），所以
    /// "登录即可读"会变成通信量侧信道：`head_seq` 泄露两人之间有多少条消息，
    /// `read` 还能给别人会话写自己的已读游标。三个入口（unread/read/sync）
    /// 都必须先过这道闸。
    ///
    /// 判定复用权威关系数据，不靠 id 形状猜成员：
    /// - direct：参与者就是 id 两半（与 [`Self::may_read_conv`] 同规则）；
    /// - group：`group_members` 有行；
    /// - channel：`channel_role` 专属行或社区角色继承（`effective_channel_role`）。
    ///
    /// 查不到/查错一律按非成员处理——鉴权闸门 fail closed。
    pub(crate) fn assert_conv_participant(&self, user_id: &str, conv: &str) -> Result<()> {
        let c = self.db().acquire();
        participant_on_port(&c, user_id, conv).map(|_| ())
    }

    /// ADR-28：async 域方法里的参与者闸门走 blocking pool（端口版），
    /// 避免同步 acquire / 查库直接跑在 tokio worker 上；闭包只拿端口，
    /// 不跨 await 持有连接守卫。
    pub(crate) async fn assert_conv_participant_async(
        &self,
        user_id: &str,
        conv: &str,
    ) -> Result<()> {
        let user_id = user_id.to_owned();
        let conv = conv.to_owned();
        self.db()
            .offload_port(move |port| participant_on_port(port, &user_id, &conv))
            .await
            .map(|_| ())
    }

    pub(crate) async fn conv_unread(&self, user_id: &str, conv: &str) -> Result<UnreadView> {
        let user_id_owned = user_id.to_owned();
        let conv_owned = conv.to_owned();
        // ADR-28：参与者鉴权 + 属主解析是同步读库，整体进 blocking pool，
        // 不占 tokio worker；闭包只拿端口，不跨 await 持连接守卫。
        let owner = self
            .db()
            .offload_port(move |port| participant_on_port(port, &user_id_owned, &conv_owned))
            .await?;
        let store = self
            .message_port()
            .ok_or_else(|| PlatformError::Mail("mailbox unavailable".into()))?;
        let head_seq = mail_port(store.head_seq((owner, conv)).await)?;
        let unread = mail_port(store.unread((owner, conv), user_id).await)?;
        Ok(UnreadView {
            conv: conv.to_string(),
            owner: match owner {
                wxlike_message::OwnerType::Direct => "direct",
                wxlike_message::OwnerType::Group => "group",
                wxlike_message::OwnerType::Channel => "channel",
            }
            .to_string(),
            head_seq,
            read_seq: head_seq.saturating_sub(unread),
            unread,
        })
    }

    pub(crate) async fn mark_conv_read(
        &self,
        user_id: &str,
        conv: &str,
        upto: Option<u64>,
    ) -> Result<UnreadView> {
        let user_id_owned = user_id.to_owned();
        let conv_owned = conv.to_owned();
        let owner = self
            .db()
            .offload_port(move |port| participant_on_port(port, &user_id_owned, &conv_owned))
            .await?;
        let store = self
            .message_port()
            .ok_or_else(|| PlatformError::Mail("mailbox unavailable".into()))?;
        let target = match upto {
            Some(seq) => seq,
            None => mail_port(store.head_seq((owner, conv)).await)?,
        };
        mail_port(store.ack((owner, conv), user_id, target).await)?;
        self.conv_unread(user_id, conv).await
    }

    pub(crate) async fn conv_sync(
        &self,
        user_id: &str,
        conv: &str,
        client_version: u64,
    ) -> Result<SyncView> {
        self.assert_conv_participant(user_id, conv)?;
        let owner = self.owner_kind_of(conv)?;
        let store = self
            .message_port()
            .ok_or(PlatformError::Mail("mailbox unavailable".into()))?;
        let plan = mail_port(store.sync_plan((owner, conv), client_version).await)?;
        Ok(match plan {
            wxlike_message::SyncDirective::UpToDate => SyncView::UpToDate,
            wxlike_message::SyncDirective::Delta { since_version } => {
                SyncView::Delta { since_version }
            }
            wxlike_message::SyncDirective::BatchCollapse => SyncView::BatchCollapse,
            wxlike_message::SyncDirective::FullResync => SyncView::FullResync,
        })
    }
}

/// 在已借出的 [`StorageConnection`] 上解析会话属主类型（ADR-28 端口版）。
fn owner_kind_on_port(
    port: &StorageConnection<'_>,
    conv: &str,
) -> Result<wxlike_message::OwnerType> {
    use wxlike_message::OwnerType;
    if conv.starts_with("d-") {
        return Ok(OwnerType::Direct);
    }
    let kind = owner_kind(port, conv)?;
    match kind.as_deref() {
        Some("group") => Ok(OwnerType::Group),
        Some("channel") => Ok(OwnerType::Channel),
        // 没有记录的老会话：默认按群处理（比 500 更有用，且可后续补录）
        _ => Ok(OwnerType::Group),
    }
}

/// 在已借出的 [`StorageConnection`] 上完成参与者闸门并返回属主类型。
///
/// 判定与旧 `Platform::assert_conv_participant` 一致：直聊校验 id 两半；
/// 群聊查 `group_members`；频道查有效角色（专属行优先、否则继承社区角色）。
/// 查库错误直接传播（#657：不再用 `.ok()` 把 DB 错误吞成 403）；无权限仍 fail-closed。
fn participant_on_port(
    port: &StorageConnection<'_>,
    user_id: &str,
    conv: &str,
) -> Result<wxlike_message::OwnerType> {
    use wxlike_message::OwnerType;
    let owner = owner_kind_on_port(port, conv)?;
    let allowed = match owner {
        OwnerType::Direct => {
            direct_participants(conv).is_some_and(|(a, b)| a == user_id || b == user_id)
        }
        OwnerType::Group => {
            // #684 3B-2f：群成员角色查询随关系域迁入 `wxlike-relations`；经平台
            // `StorageSqlExec` 走 `RelExec` 端口，`RelError` 经 `PlatformError::from`
            // 原样传播（查错 fail-closed，不吞错），与已删 `repo::groups::role_of`
            // 的 SQL / 非成员 None / 错误传播语义逐字等价。
            let exec = crate::storage::sql_port::StorageSqlExec(port);
            wxlike_relations::group::group_member_role_via(&exec, conv, user_id)
                .map_err(crate::error::PlatformError::from)?
                .is_some()
        }
        OwnerType::Channel => channel_participant_on_port(port, conv, user_id)?,
    };
    if allowed {
        Ok(owner)
    } else {
        Err(PlatformError::Forbidden)
    }
}

/// 频道参与者判定：与 `Platform::effective_channel_role` 同序——专属角色行
/// （解析失败视为无行）优先，否则继承社区角色；频道缺失 / 无角色均为非成员。
fn channel_participant_on_port(
    port: &StorageConnection<'_>,
    channel: &str,
    user_id: &str,
) -> Result<bool> {
    if let Some(role_str) =
        crate::domain::repo::communities::channel_role_raw(port, channel, user_id)?
    {
        if crate::domain::communities::ChannelRole::parse(&role_str).is_some() {
            return Ok(true);
        }
    }
    let Some(community) = crate::domain::repo::communities::channel_community(port, channel)?
    else {
        return Ok(false);
    };
    Ok(crate::domain::repo::communities::community_role(port, &community, user_id)?.is_some())
}
