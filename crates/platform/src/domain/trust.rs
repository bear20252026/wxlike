//! P4 审核管线接入面（ADR-20 第二层的调用边界）。
//!
//! 审核判定本身在 [`wxlike_moderation`]；这里做三件事：
//!
//! 1. **发送路径的闸门**：`moderate_for_send` 返回处置结论，`Hold` 时把消息
//!    放进 `moderation_queue`（先审后发），投递方拿不到可投递内容——挂起是
//!    真的挂起，不是"打个标记照发"。
//! 2. **运营复核**：管理令牌可查看队列、放行（release 返回原文，由调用方
//!    投递）与切换模式。
//! 3. **自查接口**：客户端发前自检（`/api/moderation/check`），降低用户
//!    因误触敏感词被挂起的挫败感。
//!
//! 多模态：`Pipeline` 支持注入 [`wxlike_moderation::MediaJudge`]，本层不
//! 直接依赖任何模型；没有注入时带媒体的消息按"未扫描"进复核（
//! `media_unscanned` 标签），绝不假装干净。
//!
//! **领域层**：本模块只含业务规则与类型，SQL 一律走 [`crate::domain::repo::trust`]。

use crate::error::Result;
use crate::Platform;
use serde::Serialize;
use wxlike_moderation::{Decision, Mode};

use super::repo::trust as trust_repo;

/// 发送闸门的返回：结论 + 挂起队列 id（仅 Hold 时有值）。
#[derive(Clone, Debug, Serialize)]
pub struct SendVerdict {
    pub decision: Decision,
    pub queued_id: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct QueuedItem {
    pub id: String,
    pub conv_id: String,
    pub sender: String,
    pub text: String,
    pub labels: Vec<String>,
    pub created_at: i64,
}

impl Platform {
    /// 纯判定（不落库）。
    pub(crate) fn moderate(&self, text: &str) -> Decision {
        self.moderation_pipeline().judge_text(text)
    }

    /// 发送闸门：判定 + （先审后发时）挂起。
    pub(crate) async fn moderate_for_send(
        &self,
        sender: &str,
        conv_id: &str,
        text: &str,
    ) -> Result<SendVerdict> {
        let decision = self.moderation_pipeline().judge_text(text);
        let mut queued_id = None;
        if decision.outcome == wxlike_moderation::Outcome::Hold {
            let id = crate::auth::random_hex(8);
            let labels = serde_json::to_string(&decision.labels)?;
            let decision_json = serde_json::to_string(&decision)?;
            let c = self.db().acquire();
            trust_repo::enqueue(
                &c,
                &trust_repo::ModerationEnqueueInput {
                    id: &id,
                    conv_id,
                    sender,
                    text,
                    labels: &labels,
                    decision: &decision_json,
                    now: wxlike_core::types::now_ms() as i64,
                },
            )
            .await?;
            queued_id = Some(id);
        }
        Ok(SendVerdict {
            decision,
            queued_id,
        })
    }

    pub(crate) fn moderation_mode(&self) -> Mode {
        self.moderation_pipeline().mode()
    }

    /// 热切换模式（运营在"先审后发/先发后审"之间调整，无需重启）。
    pub(crate) fn set_moderation_mode(&self, mode: Mode) {
        self.moderation_pipeline().set_mode(mode);
    }

    /// 挂起队列（最早在前：先挂起的先处理）。
    pub(crate) async fn moderation_queue(&self, limit: usize) -> Result<Vec<QueuedItem>> {
        let c = self.db().acquire();
        trust_repo::queue(&c, limit.clamp(1, 200) as i64).await
    }

    /// 放行：从队列取出并返回原文（调用方负责真正投递）。
    ///
    /// 原子认领（#654 HIGH trust）：在单个事务内先读再按主键删除，并以删除行数
    /// 作为 CAS 裁决——只有实际删掉 1 行的调用方拿到原文；并发/重复放行时第二个
    /// 事务删除 0 行，返回 `None`，杜绝同一条审核项被两次放行/双投。
    pub(crate) async fn release_moderated(
        &self,
        id: &str,
        actor: &str,
    ) -> Result<Option<QueuedItem>> {
        let released = self
            .db()
            .with_tx(move |port| async move {
                let Some(item) = trust_repo::item(&port, id).await? else {
                    return Ok(None);
                };
                let deleted = trust_repo::delete(&port, id).await?;
                if deleted == 0 {
                    // 并发胜者已删除该行：本次放行幂等返回 None，不重复投递。
                    return Ok(None);
                }
                Ok(Some(item))
            })
            .await?;
        if released.is_some() {
            self.audit(actor, "moderation.release", id, "").await;
        }
        Ok(released)
    }

    /// 拒绝：从队列删除，不投递。
    pub(crate) async fn reject_moderated(&self, id: &str, actor: &str) -> Result<bool> {
        let c = self.db().acquire();
        let n = trust_repo::delete(&c, id).await?;
        drop(c);
        if n > 0 {
            self.audit(actor, "moderation.reject", id, "").await;
        }
        Ok(n > 0)
    }
}

#[cfg(test)]
mod security_tests {
    use super::*;
    use std::sync::Arc;

    async fn enqueue_item(p: &Platform, id: &str) {
        let c = p.db().acquire();
        trust_repo::enqueue(
            &c,
            &trust_repo::ModerationEnqueueInput {
                id,
                conv_id: "conv-1",
                sender: "user-1",
                text: "待审原文",
                labels: "[]",
                decision: "{}",
                now: 1_700_000_000_000,
            },
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn release_moderated_is_idempotent_after_first_release() {
        let p = Platform::in_memory().unwrap();
        enqueue_item(&p, "mod-1").await;

        let first = p.release_moderated("mod-1", "mod1").await.unwrap();
        assert!(first.is_some());
        assert_eq!(first.unwrap().id, "mod-1");

        // 第二次放行：行已删除 → None，不重复返回原文（防双投）。
        assert!(p
            .release_moderated("mod-1", "mod1")
            .await
            .unwrap()
            .is_none());
        // 不存在的 id 同样返回 None。
        assert!(p
            .release_moderated("missing", "mod1")
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn concurrent_release_delivers_exactly_once() {
        let p = Arc::new(Platform::in_memory().unwrap());
        enqueue_item(&p, "mod-concurrent").await;

        let outcomes: Vec<Option<String>> = std::thread::scope(|scope| {
            let mut handles = Vec::new();
            for _ in 0..8 {
                let p = Arc::clone(&p);
                handles.push(scope.spawn(move || {
                    crate::test_block_on(async move {
                        p.release_moderated("mod-concurrent", "mod1")
                            .await
                            .map(|item| item.map(|queued| queued.id))
                    })
                }));
            }
            handles
                .into_iter()
                .map(|handle| {
                    handle
                        .join()
                        .expect("release thread panicked")
                        .expect("release result")
                })
                .collect()
        });

        let winners = outcomes.iter().filter(|item| item.is_some()).count();
        assert_eq!(winners, 1, "并发放行必须恰好一个调用方拿到原文");
        assert!(outcomes
            .iter()
            .all(|item| item.as_ref().is_none_or(|id| id == "mod-concurrent")));
    }
}
