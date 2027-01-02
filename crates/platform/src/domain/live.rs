//! P5 直播频道（合同 §3.7 / ADR-13）：**信令与弹幕独立于频道时间线**。
//!
//! 职责切分（ADR-21）：
//! * 本模块 = 直播**会话控制面**：开播授权、推流凭据、观众计数、弹幕路由；
//! * 媒体面 = 外部 RTMP ingest（Xiu）+ HLS 分发（nginx/静态），本仓库不实现
//!   转码与分发——那是有状态边缘节点的事，放进来只会变成一个坏掉的媒体服务器；
//! * 消息面 = 弹幕走 `high_priority` 通道（`live.danmaku` 已在类型注册表登记），
//!   **不落库、不占频道序列号**（不变式 3）。
//!
//! # 推流凭据
//!
//! RTMP 的 `on_publish` 回调必须能独立验证"这把流密钥现在还有效"，因此凭据
//! 是自包含的：`<exp_ms>.<hmac_sha256(secret, channel|stream_key|exp)>`。
//! 验证不查库（避免 ingest 节点依赖数据库），过期即失效；签名同时绑定公开
//! channel 与私有 stream_key，A 频道签发的凭据不能拿去推 B 频道（#669 HIGH #4）。
//! 停播后再推流由 `verify_ingest` 的会话状态检查拒绝。
//!
//! # 观众与弹幕
//!
//! 观众名单是弹幕的收件集来源：弹幕只发给**当前在房**的人（离线者拉历史时
//! 不该看到三小时前的弹幕）。因此 `join/leave` 维护 `live_viewers`，弹幕路由
//! 读它。峰值观众数落库，供 P6 运营看板。
//!
//! **领域层**：本模块只含业务规则与类型，SQL 一律走 [`crate::domain::repo::live`]。

use crate::error::{PlatformError, Result};
use crate::validate;
use crate::Platform;
use hmac::{Hmac, Mac as _};
use serde::Serialize;
use sha2::Sha256;
use wxlike_core::secure::constant_time_eq;

use super::repo::communities::{
    channel_community as repo_channel_community, community_role as repo_community_role,
};
use super::repo::live::{
    active_live_snapshot, active_session_exists, active_session_id, active_session_ref,
    danmaku_recipients, delete_viewer, end_live_session, insert_live_session, insert_viewer,
    live_state_for_stream, refresh_viewer_counts,
};
use super::repo::trust as trust_repo;

type HmacSha256 = Hmac<Sha256>;

/// 推流凭据默认有效期（开播时下发；过期由 RTMP 回调重新取）。
pub const INGEST_TTL_MS: u64 = 6 * 60 * 60 * 1000;

/// 弹幕长度上限（客户端渲染与带宽双重考虑）。
pub const DANMAKU_MAX_CHARS: usize = 80;

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct LiveSession {
    pub id: String,
    pub channel_id: String,
    pub host: String,
    pub stream_key: String,
    pub state: String,
    pub recording: bool,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub viewers: i64,
    pub peak_viewers: i64,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct LiveState {
    pub channel_id: String,
    pub live: bool,
    pub host: Option<String>,
    pub viewers: i64,
    pub recording: bool,
    /// HLS 播放地址（相对路径；由部署方反代到媒体节点）。
    pub hls_url: String,
}

impl Platform {
    fn live_secret(&self) -> &str {
        self.options().live_ingest_secret.as_str()
    }

    /// 签名载荷：`channel|stream_key|exp_ms`。channel 是公开频道 id，把它纳入
    /// HMAC 才能把凭据绑定到具体频道，防止 A 频道 token 被拿去推 B 频道。
    fn sign_ingest(&self, channel: &str, stream_key: &str, exp_ms: u64) -> String {
        let mut mac = match HmacSha256::new_from_slice(self.live_secret().as_bytes()) {
            Ok(mac) => mac,
            // HMAC 接受任意长度密钥；不可达错误按空签名 fail-closed。
            Err(_) => return String::new(),
        };
        mac.update(channel.as_bytes());
        mac.update(b"|");
        mac.update(stream_key.as_bytes());
        mac.update(b"|");
        mac.update(exp_ms.to_string().as_bytes());
        hex::encode(mac.finalize().into_bytes())
    }

    /// 自包含推流凭据：`<exp_ms>.<sig>`。ingest 节点只需共享 secret。
    pub(crate) fn ingest_token(&self, channel: &str, stream_key: &str, ttl_ms: u64) -> String {
        let exp = wxlike_core::types::now_ms().saturating_add(ttl_ms);
        format!("{exp}.{}", self.sign_ingest(channel, stream_key, exp))
    }

    /// 校验推流凭据：签名（绑定 channel+stream_key）+ 有效期 + 会话仍在直播。
    ///
    /// 对外 body 形状保持 `{stream_key, token}`（无 channel 字段）：平台凭私有
    /// stream_key 从当前活跃会话反查公开 channel_id，再按 `channel|stream_key|exp`
    /// 验签；会话不存在或已停播一律 Forbidden，不绕过 live 状态检查。
    pub(crate) async fn verify_ingest(
        &self,
        stream_key: &str,
        token: &str,
        now_ms: u64,
    ) -> Result<()> {
        let (exp_s, sig) = token.split_once('.').ok_or(PlatformError::Forbidden)?;
        let exp: u64 = exp_s.parse().map_err(|_| PlatformError::Forbidden)?;
        if now_ms > exp {
            return Err(PlatformError::Forbidden);
        }
        // 会话状态 + 公开 channel：停播后的凭据即使未过期也不能推流。
        let c = self.db().acquire();
        let session = live_state_for_stream(&c, stream_key)
            .await?
            .ok_or(PlatformError::Forbidden)?;
        if session.state != "live" {
            return Err(PlatformError::Forbidden);
        }
        let expected = self.sign_ingest(&session.channel_id, stream_key, exp);
        if !constant_time_eq(sig.as_bytes(), expected.as_bytes()) {
            return Err(PlatformError::Forbidden);
        }
        Ok(())
    }

    /// 开播：频道必须是 `live` 类型，且调用者是社群管理员/群主（合同 §3.4）。
    pub(crate) async fn start_live(
        &self,
        channel: &str,
        actor: &str,
        recording: bool,
    ) -> Result<LiveSession> {
        let channel = validate::id(channel)?.to_string();
        let community = self
            .channel_community(&channel)
            .await?
            .ok_or(PlatformError::NotFound)?;
        self.require_manager(&community, actor).await?;
        if self.channel_kind(&channel).await?.as_deref() != Some("live") {
            return Err(PlatformError::BadInput("channel is not a live channel"));
        }
        let now = wxlike_core::types::now_ms() as i64;
        let tx_channel = channel.clone();
        let (id, stream_key) = self
            .db()
            .with_tx(move |port| async move {
                if active_session_exists(&port, &tx_channel).await? {
                    return Err(PlatformError::Conflict("channel is already live".into()));
                }
                let id = crate::auth::random_hex(8);
                let stream_key = crate::auth::random_hex(12);
                insert_live_session(&port, &id, &tx_channel, actor, &stream_key, recording, now)
                    .await?;
                Ok((id, stream_key))
            })
            .await?;
        self.audit(actor, "live.start", &channel, &id).await;
        Ok(LiveSession {
            id,
            channel_id: channel,
            host: actor.to_string(),
            stream_key,
            state: "live".into(),
            recording,
            started_at: now,
            ended_at: None,
            viewers: 0,
            peak_viewers: 0,
        })
    }

    /// 停播：主播或社群管理员。幂等（已停播返回 `NotFound`）。
    pub(crate) async fn stop_live(&self, channel: &str, actor: &str) -> Result<()> {
        let channel = validate::id(channel)?.to_string();
        let community = self
            .channel_community(&channel)
            .await?
            .ok_or(PlatformError::NotFound)?;
        self.require_member(&community, actor).await?;
        // 先把权限结论算完再拿 DB 锁：require_manager 内部也要锁同一把
        // 非重入互斥锁，持锁调用会死锁（本模块第一次运行就被这条坑住）。
        let is_manager = self.require_manager(&community, actor).await.is_ok();
        let now = wxlike_core::types::now_ms() as i64;
        let tx_channel = channel.clone();
        let id = self
            .db()
            .with_tx(move |port| async move {
                let session = active_session_ref(&port, &tx_channel)
                    .await?
                    .ok_or(PlatformError::NotFound)?;
                let (id, host) = (session.id, session.host);
                // 主播本人，或社群管理员（主持人失联时的兜底）
                if host != actor && !is_manager {
                    return Err(PlatformError::Forbidden);
                }
                end_live_session(&port, &id, now).await?;
                Ok(id)
            })
            .await?;
        self.audit(actor, "live.stop", &channel, &id).await;
        Ok(())
    }

    /// 直播状态（成员可见）：是否在播、主播、观众数、播放地址。
    pub(crate) async fn live_state(&self, channel: &str, user: &str) -> Result<LiveState> {
        let channel = validate::id(channel)?.to_string();
        let community = self
            .channel_community(&channel)
            .await?
            .ok_or(PlatformError::NotFound)?;
        self.require_member(&community, user).await?;
        let c = self.db().acquire();
        let row = active_live_snapshot(&c, &channel).await?;
        Ok(match row {
            Some(snapshot) => LiveState {
                channel_id: channel.clone(),
                live: true,
                host: Some(snapshot.host),
                viewers: snapshot.viewers,
                recording: snapshot.recording != 0,
                // 播放地址只用非密频道 id 作路径段；绝不能把推流密钥 stream_key
                // 拼进观众可见的 HLS URL（拿到它即可向该频道推流，#654 HIGH live）。
                // 媒体边缘按 channel_id 解析当前活跃流；stream_key 仅开播者经
                // start_live 返回值/ingest 凭据持有。
                hls_url: format!("/live/{}/index.m3u8", channel),
            },
            None => LiveState {
                channel_id: channel,
                live: false,
                host: None,
                viewers: 0,
                recording: false,
                hls_url: String::new(),
            },
        })
    }

    async fn live_session_id(&self, channel: &str) -> Result<String> {
        active_session_id(&self.db().acquire(), channel)
            .await?
            .ok_or(PlatformError::NotFound)
    }

    /// 进房：观众计数 +1，峰值同步抬升。
    pub(crate) async fn join_live(&self, channel: &str, user: &str) -> Result<i64> {
        let channel = validate::id(channel)?.to_string();
        let community = self
            .channel_community(&channel)
            .await?
            .ok_or(PlatformError::NotFound)?;
        self.require_member(&community, user).await?;
        let session = self.live_session_id(&channel).await?;
        let now = wxlike_core::types::now_ms() as i64;
        self.db()
            .with_tx(move |port| async move {
                insert_viewer(&port, &session, user, now).await?;
                refresh_viewer_counts(&port, &session).await
            })
            .await
    }

    pub(crate) async fn leave_live(&self, channel: &str, user: &str) -> Result<i64> {
        let channel = validate::id(channel)?.to_string();
        // 与 join_live 对称：只有社群成员能退房/改观众计数，非成员不得借 leave
        // 触发 delete_viewer/计数刷新（#654 HIGH live）。
        let community = self
            .channel_community(&channel)
            .await?
            .ok_or(PlatformError::NotFound)?;
        self.require_member(&community, user).await?;
        let session = self.live_session_id(&channel).await?;
        self.db()
            .with_tx(move |port| async move {
                delete_viewer(&port, &session, user).await?;
                refresh_viewer_counts(&port, &session).await
            })
            .await
    }

    /// 弹幕：只发给当前在房观众，走 `high_priority`（不落库、不占序列号）。
    /// 返回实际收件人数（不含发送者自己）。
    pub(crate) async fn send_danmaku(
        &self,
        channel: &str,
        user: &str,
        text: &str,
    ) -> Result<usize> {
        let channel = validate::id(channel)?.to_string();
        let user = user.to_string();
        self.ensure_danmaku_member(&channel, &user).await?;
        if text.trim().is_empty() || text.chars().count() > DANMAKU_MAX_CHARS {
            return Err(PlatformError::BadInput("danmaku text length"));
        }
        let decision = self.moderate(text);
        match decision.outcome {
            wxlike_moderation::Outcome::Publish | wxlike_moderation::Outcome::PublishFlagged => {}
            wxlike_moderation::Outcome::Hold => {
                self.queue_held_danmaku(&channel, &user, text, decision)
                    .await?;
                return Err(PlatformError::Forbidden);
            }
            wxlike_moderation::Outcome::Reject => return Err(PlatformError::Forbidden),
        }
        let (session, recipients) = self.danmaku_delivery(&channel, &user).await?;
        if recipients.is_empty() {
            return Ok(0);
        }
        let mut env = crate::system_envelope(&channel, &user, recipients.clone(), "");
        env.body = wxlike_core::MsgBody::Custom {
            kind: "live.danmaku".into(),
            payload: serde_json::json!({
                "session_id": session,
                "text": text,
                "sent_at_ms": wxlike_core::types::now_ms(),
            }),
        };
        self.emit(env).await;
        Ok(recipients.len())
    }

    /// 频道成员才能发弹幕；权限判定在阻塞池里完成。
    async fn ensure_danmaku_member(&self, channel: &str, user: &str) -> Result<()> {
        let channel_for_task = channel.to_string();
        let user_for_task = user.to_string();
        self.db()
            .offload_port(move |port| async move {
                let community = repo_channel_community(&port, &channel_for_task)
                    .await?
                    .ok_or(PlatformError::NotFound)?;
                repo_community_role(&port, &community, &user_for_task)
                    .await?
                    .ok_or(PlatformError::Forbidden)?;
                Ok(())
            })
            .await
    }

    /// 软违规挂起：只把判定结果与原文写进审核队列，正文不落消息时间线。
    async fn queue_held_danmaku(
        &self,
        channel: &str,
        user: &str,
        text: &str,
        decision: wxlike_moderation::Decision,
    ) -> Result<()> {
        let labels = serde_json::to_string(&decision.labels)?;
        let decision_json = serde_json::to_string(&decision)?;
        let conv = channel.to_string();
        let sender = user.to_string();
        let body = text.to_string();
        let now = wxlike_core::types::now_ms() as i64;
        self.db()
            .offload_port(move |port| async move {
                let id = crate::auth::random_hex(8);
                trust_repo::enqueue(
                    &port,
                    &trust_repo::ModerationEnqueueInput {
                        id: &id,
                        conv_id: &conv,
                        sender: &sender,
                        text: &body,
                        labels: &labels,
                        decision: &decision_json,
                        now,
                    },
                )
                .await
            })
            .await
    }

    /// 当前活跃场次 + 收件人；空列表由调用方直接返回 0。
    async fn danmaku_delivery(&self, channel: &str, user: &str) -> Result<(String, Vec<String>)> {
        let channel_for_task = channel.to_string();
        let user_for_task = user.to_string();
        self.db()
            .offload_port(move |port| async move {
                let session = active_session_id(&port, &channel_for_task)
                    .await?
                    .ok_or(PlatformError::NotFound)?;
                let recipients = danmaku_recipients(&port, &session, &user_for_task).await?;
                Ok((session, recipients))
            })
            .await
    }
}

/// 常数时间比较（长度不同也走完全程，避免按字节提前返回）。

#[derive(Serialize)]
pub(crate) struct StartReply {
    pub(crate) session: LiveSession,
    pub(crate) ingest_token: String,
    pub(crate) ingest_url: String,
}

#[cfg(test)]
mod security_tests {
    use super::*;

    /// owner + 普通成员 + live 频道（与 tests/p5_live.rs 夹具同构，模块内真实路径）。
    async fn live_fixture() -> (Platform, String, String, String) {
        let p = Platform::in_memory().unwrap();
        let owner = p.register("owner", "pw").await.unwrap();
        let viewer = p.register("viewer", "pw").await.unwrap();
        let community = p.create_community(&owner, "直播社", 100).await.unwrap();
        p.join_community(&community, &viewer).await.unwrap();
        let channel = p
            .create_channel(&community, &owner, "主舞台", "live")
            .await
            .unwrap();
        (p, owner, viewer, channel)
    }

    #[tokio::test]
    async fn live_state_hls_url_does_not_leak_stream_key() {
        let (p, owner, viewer, channel) = live_fixture().await;
        let session = p.start_live(&channel, &owner, false).await.unwrap();

        let state = p.live_state(&channel, &viewer).await.unwrap();
        assert!(state.live);
        // 与 video 边缘 `wxlike_video::live_url(channel)` 逐字一致（跨 crate 无法
        // 直接依赖，各自单测断言同一字面量契约，见 issue #669 HIGH #4）。
        assert_eq!(
            state.hls_url,
            format!("/live/{channel}/index.m3u8"),
            "观众 HLS 播放标识必须是公开频道 id"
        );
        assert!(
            !state.hls_url.contains(&session.stream_key),
            "观众可见 HLS URL 不得包含推流密钥 stream_key"
        );

        // 非成员看不到直播状态（require_member 不回归）。
        let outsider = p.register("outsider", "pw").await.unwrap();
        assert!(p.live_state(&channel, &outsider).await.is_err());
    }

    #[tokio::test]
    async fn leave_live_rejects_non_member_and_allows_member() {
        let (p, owner, viewer, channel) = live_fixture().await;
        p.start_live(&channel, &owner, false).await.unwrap();

        let outsider = p.register("outsider", "pw").await.unwrap();
        // 非成员退房必须被拒，且不触碰观众计数。
        assert!(p.leave_live(&channel, &outsider).await.is_err());

        // 成员进房后可正常退房，计数回落到 0。
        assert_eq!(p.join_live(&channel, &viewer).await.unwrap(), 1);
        assert_eq!(p.leave_live(&channel, &viewer).await.unwrap(), 0);
    }
}
