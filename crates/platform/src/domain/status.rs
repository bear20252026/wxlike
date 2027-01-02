//! G05-06 我的状态 / 好友状态（`/api/statuses`）。
//!
//! **到期由服务端判定**：`expires_at` 在写入时由服务端时钟算出，读路径与
//! 清理作业都用服务端 `now`；客户端改系统时间不会延长状态。清理保留
//! `cleared_at` 行与审计记录，不物理删除（审计与举报追溯需要）。
//!
//! 可见性每次读时计算：owner 自己永远可见；好友关系、双向拉黑、`audience`
//! 与到期状态共同决定别人能不能看到。设置/清除都在事务里完成，并在成功后
//! 通过 `StatusChanged` 系统事件推给好友（在线端立即刷新，离线端拉列表）。
//!
//! 背景图必须先是本人上传、经统一 media 管线校验过的图片；草稿单独存一行，
//! 设置失败时草稿保留，客户端不必重传。
//!
//! **领域层**：本模块只含业务规则与类型，SQL 一律走 [`crate::domain::repo::status`]。
//!
//! #683：图片归属/MIME 校验走 [`crate::domain::media_port::MediaAssetPort`]
//! （server 适配 wxlike-media）；视频转码状态仍走 repo 的 `video_refs` 查询。

use crate::error::{PlatformError, Result};
use crate::validate;
use crate::{Platform, PlatformState};
use serde::{Deserialize, Serialize};

use super::repo::status::{
    background_draft, check_video_media, clear_owner, delete_background, delete_background_draft,
    expired_statuses, feed_status_views, friend_ids_for, insert_status_indexed, mark_cleared,
    mark_expired, reaction_count, status_meta, status_owner, status_row, toggle_reaction,
    upsert_background_draft,
};

/// 微信语义：24 小时。客户端不能把它改长。
pub const STATUS_TTL_MS: i64 = 24 * 60 * 60 * 1000;
pub const MAX_STATUS_TEXT_CHARS: usize = 500;
const KINDS: [&str; 3] = ["text", "image", "video"];
const AUDIENCES: [&str; 3] = ["friends", "public", "private"];

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct StatusView {
    pub id: String,
    pub owner: String,
    pub owner_name: String,
    pub kind: String,
    pub text: String,
    pub media_id: String,
    pub background_media_id: String,
    pub audience: String,
    pub version: i64,
    pub created_at: i64,
    pub updated_at: i64,
    pub expires_at: i64,
    /// 服务端时间下的剩余时长（秒）；已到期为 0。
    pub seconds_left: i64,
    pub reactions: i64,
    pub my_reaction: bool,
}

fn default_audience() -> String {
    "friends".to_string()
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct BackgroundDraft {
    pub owner: String,
    pub media_id: String,
    pub updated_at: i64,
}

impl Platform {
    /// 好友 id 列表（状态变更事件的收件人集合）。
    pub(crate) async fn friend_ids(&self, user: &str) -> Result<Vec<String>> {
        let c = self.db().acquire();
        friend_ids_for(&c, user).await
    }

    /// 设置状态。同一用户旧的活跃状态在**同一事务**里被清掉（含索引与
    /// 收藏撤权），因此两端不会同时看到两条"当前状态"。
    pub(crate) async fn set_status(&self, owner: &str, body: &StatusBody) -> Result<StatusView> {
        let owner = validate::id(owner)?.to_string();
        let kind = body.kind.as_str();
        if !KINDS.contains(&kind) {
            return Err(PlatformError::BadInput("unknown status kind"));
        }
        let audience = body.audience.trim().to_ascii_lowercase();
        if !AUDIENCES.contains(&audience.as_str()) {
            return Err(PlatformError::BadInput("unknown status audience"));
        }
        check_status_text(&body.text, kind)?;
        let (media_id, background) = resolve_status_media(self, &owner, kind, body).await?;
        let now = wxlike_core::types::now_ms() as i64;
        let expires_at = now + STATUS_TTL_MS;
        let id = crate::auth::random_hex(8);
        self.db()
            .with_tx(move |conn| async move {
                clear_owner(&conn, &owner, now).await?;
                if !background.is_empty() {
                    // 背景草稿被用掉了；清掉引用，不留下一个“未使用”的草稿。
                    delete_background_draft(&conn, &owner, &background).await?;
                }
                insert_status_indexed(
                    &conn,
                    StatusInsert {
                        id: &id,
                        owner: &owner,
                        kind,
                        text: &body.text,
                        media_id: &media_id,
                        background: &background,
                        audience: &audience,
                        now,
                        expires_at,
                    },
                )
                .await?;
                status_row(&conn, &owner, &id)
                    .await?
                    .ok_or(PlatformError::NotFound)
            })
            .await
    }

    pub(crate) async fn clear_status(&self, owner: &str, id: &str) -> Result<()> {
        let id = validate::id(id)?;
        let now = wxlike_core::types::now_ms() as i64;
        self.db()
            .with_tx(move |conn| async move {
                let changed = mark_cleared(&conn, id, owner, now).await?;
                crate::db::ensure_updated(changed)?;
                // #682 PR2.4：旧 content_index/favorites 仓储已随 7 个旧域删除；
                // 旧 platform `/api/statuses` 清除只更新 statuses 行。状态收藏撤权与
                // 检索索引由新 wxlike_content status 动作/PG 仓储负责（见 parity-matrix §9）。
                Ok(())
            })
            .await
    }

    pub(crate) async fn clear_all_statuses(&self, owner: &str) -> Result<usize> {
        let now = wxlike_core::types::now_ms() as i64;
        self.db()
            .with_tx(move |conn| async move { clear_owner(&conn, owner, now).await })
            .await
    }

    /// 好友 + 自己的可见状态（每人只返回最新一条活跃状态）。
    ///
    /// #636 P2：旧实现先 `visible_status_ids` 拿 id 列表，再对每条重复跑
    /// `status_visible`（meta + 双向拉黑 + 好友）与 `status`（再次
    /// `status_visible` + 行查询），是 2N+1 次库访问。现在由
    /// [`feed_status_views`] 一条聚合 SQL 完成筛选与投影，可见性/拉黑/好友/
    /// audience/过期/清除语义与旧候选谓词逐字一致；单条详情仍走
    /// [`Self::status`] / [`Self::status_visible`]。
    pub(crate) async fn statuses(&self, viewer: &str) -> Result<Vec<StatusView>> {
        let now = wxlike_core::types::now_ms() as i64;
        let c = self.db().acquire();
        feed_status_views(&c, viewer, now).await
    }

    pub(crate) async fn status_visible(&self, viewer: &str, id: &str) -> Result<bool> {
        let meta = {
            let c = self.db().acquire();
            status_meta(&c, id).await?
        };
        let Some(meta) = meta else {
            return Ok(false);
        };
        if meta.cleared_at.is_some() || meta.expires_at <= wxlike_core::types::now_ms() as i64 {
            return Ok(false);
        }
        if meta.owner == viewer {
            return Ok(true);
        }
        // #684 3B-2f：拉黑/好友事实经关系事实端口（server RelationsService 注入）。
        if self.rel_is_blocked(viewer, &meta.owner).await?
            || self.rel_is_blocked(&meta.owner, viewer).await?
        {
            return Ok(false);
        }
        match meta.audience.as_str() {
            "public" => Ok(true),
            "friends" => self.rel_are_friends(&meta.owner, viewer).await,
            _ => Ok(false),
        }
    }

    pub(crate) async fn status(&self, viewer: &str, id: &str) -> Result<Option<StatusView>> {
        let id = validate::id(id)?;
        if !self.status_visible(viewer, id).await? {
            return Ok(None);
        }
        let c = self.db().acquire();
        status_row(&c, viewer, id).await
    }

    pub(crate) async fn react_status(&self, user: &str, id: &str) -> Result<(bool, i64)> {
        let id = validate::id(id)?;
        if !self.status_visible(user, id).await? {
            return Err(PlatformError::NotFound);
        }
        let now = wxlike_core::types::now_ms() as i64;
        self.db()
            .with_tx(move |conn| async move {
                let active = toggle_reaction(&conn, id, user, now).await?;
                if active {
                    if let Some(owner) = status_owner(&conn, id).await? {
                        crate::domain::repo::inbox::notify(
                            &conn,
                            &crate::domain::repo::inbox::NotificationInput {
                                user_id: &owner,
                                kind: "status_reaction",
                                actor: user,
                                target_kind: "status",
                                target_id: id,
                                text: "回应了你的状态",
                                dedupe: &format!("heart:status:{id}:{user}"),
                                now,
                            },
                        )
                        .await?;
                    }
                }
                let count = reaction_count(&conn, id).await?;
                Ok((active, count))
            })
            .await
    }

    /// 背景草稿：先校验再落行；校验失败不会覆盖已存在的草稿。
    pub(crate) async fn save_status_background(
        &self,
        owner: &str,
        media_id: &str,
    ) -> Result<BackgroundDraft> {
        let media_id = validate::id(media_id)?.to_string();
        let now = wxlike_core::types::now_ms() as i64;
        verify_status_image(self, owner, &media_id).await?;
        let c = self.db().acquire();
        upsert_background_draft(&c, owner, &media_id, now).await?;
        Ok(BackgroundDraft {
            owner: owner.to_string(),
            media_id,
            updated_at: now,
        })
    }

    pub(crate) async fn status_background(&self, owner: &str) -> Result<Option<BackgroundDraft>> {
        let c = self.db().acquire();
        background_draft(&c, owner).await
    }

    pub(crate) async fn remove_status_background(&self, owner: &str) -> Result<()> {
        let c = self.db().acquire();
        delete_background(&c, owner).await
    }

    /// 服务端到期清理：清可见性并留审计。返回清理条数。
    /// 由 `spawn_status_sweeper` 定时调用；测试直接调用以获得确定性。
    ///
    /// #682 PR2.4：旧 content_index 索引删除与 favorites 撤权已随旧域移除；新的
    /// 同事务 sweep（批量 expire + status_audit + 撤 `kind='status'` 收藏）在
    /// `wxlike_content` 层（SQLite `Content::status_sweep_expired` / PG 仓储）实现。
    pub(crate) async fn sweep_expired_statuses(&self) -> Result<usize> {
        let now = wxlike_core::types::now_ms() as i64;
        let expired = self
            .db()
            .with_tx(move |conn| async move {
                let rows = expired_statuses(&conn, now).await?;
                for (id, _) in &rows {
                    mark_expired(&conn, id, now).await?;
                }
                Ok(rows)
            })
            .await?;
        for (id, owner) in &expired {
            self.audit(owner, "status_expire", id, "expires_at reached")
                .await;
        }
        Ok(expired.len())
    }
}

/// 状态正文闸：限长 + 无控制字符；文字状态还要求非空。
fn check_status_text(text: &str, kind: &str) -> Result<()> {
    if text.chars().count() > MAX_STATUS_TEXT_CHARS
        || text.contains(|c: char| c.is_control() && c != '\n')
    {
        return Err(PlatformError::BadInput("status text malformed"));
    }
    if kind == "text" && text.trim().is_empty() {
        return Err(PlatformError::BadInput("status text is required"));
    }
    Ok(())
}

/// 状态媒体经 media 资产端口校验存在、属主（图片额外要求 `image/*` MIME）。
/// 端口未装配时 fail-closed（`Unavailable`），不接受未校验 id。
async fn verify_status_media(
    platform: &Platform,
    owner: &str,
    media_id: &str,
    require_image: bool,
) -> Result<()> {
    let port = platform
        .media_asset()
        .ok_or(PlatformError::Unavailable("media asset port not wired"))?;
    port.verify_object(owner, media_id, require_image)
        .await
        .map_err(crate::domain::media_port::MediaAssetError::into_platform)?;
    Ok(())
}

/// 状态图片（背景 / 图片状态）校验。
async fn verify_status_image(platform: &Platform, owner: &str, media_id: &str) -> Result<()> {
    verify_status_media(platform, owner, media_id, true).await
}

/// 背景是"草稿消费"：给定了 media 就先验证归属/图片类型，设置成功后由
/// 事务删草稿行。空串 = 不换背景。
async fn consume_background(
    platform: &Platform,
    owner: &str,
    background_media_id: &str,
) -> Result<String> {
    if background_media_id.trim().is_empty() {
        return Ok(String::new());
    }
    let id = validate::id(background_media_id)?.to_string();
    verify_status_image(platform, owner, &id).await?;
    Ok(id)
}

/// 状态媒体前置校验：非文本状态验证媒体归属，背景走"草稿消费"。
/// 返回 (media_id, background_media_id)，文本状态媒体为空串。
async fn resolve_status_media(
    platform: &Platform,
    owner: &str,
    kind: &str,
    body: &StatusBody,
) -> Result<(String, String)> {
    let media_id = match kind {
        "text" => String::new(),
        "image" => {
            let media_id = validate::id(&body.media_id)?.to_string();
            verify_status_image(platform, owner, &media_id).await?;
            media_id
        }
        "video" => {
            let media_id = validate::id(&body.media_id)?.to_string();
            // 属主/存在走 media 端口；转码可播状态仍查 video_refs。
            verify_status_media(platform, owner, &media_id, false).await?;
            let c = platform.db().acquire();
            check_video_media(&c, &media_id).await?;
            media_id
        }
        _ => return Err(PlatformError::BadInput("unknown status kind")),
    };
    let background = consume_background(platform, owner, &body.background_media_id).await?;
    Ok((media_id, background))
}

/// 新状态行的写入载荷（状态正文 + 索引/引用同步所需字段）。
pub(in crate::domain) struct StatusInsert<'a> {
    pub(crate) id: &'a str,
    pub(crate) owner: &'a str,
    pub(crate) kind: &'a str,
    pub(crate) text: &'a str,
    pub(crate) media_id: &'a str,
    pub(crate) background: &'a str,
    pub(crate) audience: &'a str,
    pub(crate) now: i64,
    pub(crate) expires_at: i64,
}

/// `status_row` 查出的裸行；字段名与 SELECT 列序一一对应。
pub(in crate::domain) struct StatusRow {
    pub(crate) id: String,
    pub(crate) owner: String,
    pub(crate) owner_name: String,
    pub(crate) kind: String,
    pub(crate) text: String,
    pub(crate) media_id: String,
    pub(crate) background_media_id: String,
    pub(crate) audience: String,
    pub(crate) version: i64,
    pub(crate) created_at: i64,
    pub(crate) updated_at: i64,
    pub(crate) expires_at: i64,
    pub(crate) reactions: i64,
}

/// `status_row` 里尾部两列的下标（与 SELECT 列序一致）。
pub(in crate::domain) const COL_STATUS_EXPIRES_AT: usize = 11;
pub(in crate::domain) const COL_STATUS_REACTIONS: usize = 12;

/// 定时清理（启动时由装配层调用，与红包退款 sweeper 同一形状）。
async fn sweep_and_log(state: &PlatformState) {
    match state.sweep_expired_statuses().await {
        Ok(0) => {}
        Ok(n) => tracing::info!(cleared = n, "expired status(es) cleared"),
        Err(err) => tracing::error!(error = %err, "status sweep failed"),
    }
}

pub async fn spawn_status_sweeper(
    state: PlatformState,
    every: std::time::Duration,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(every).await;
            sweep_and_log(&state).await;
        }
    })
}

// ---- HTTP handlers ----

#[derive(Deserialize)]
pub struct StatusBody {
    pub kind: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub media_id: String,
    #[serde(default)]
    pub background_media_id: String,
    #[serde(default = "default_audience")]
    pub audience: String,
}
