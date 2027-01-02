//! P3 多级免打扰的持久面（ADR-19 决策层）：每用户 × 每会话的级别与关键词。
//!
//! 存储原始字符串（level: all|mention|none + JSON 关键词数组），`MuteRule`
//! 的解释权在 push 决策层（不变式 5：本 crate 不知道"要不要推"，只知道
//! "用户想要什么"）。
//!
//! **领域层**：本模块只含业务规则与类型，SQL 一律走 [`crate::domain::repo::notification`]。

use crate::error::{PlatformError, Result};
use crate::validate;
use crate::Platform;
use serde::{Deserialize, Serialize};

use super::repo::notification as notification_repo;

/// 会话免打扰级别白名单（#684 3B-2f：原定义在已迁出的 `domain::relations`，
/// 唯一消费方是本通知偏好校验，故随通知域保留为单一来源）。
pub const MUTE_LEVELS: [&str; 3] = ["all", "mention", "none"];

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct NotificationRule {
    pub conv_id: String,
    pub level: String,
    pub keywords: Vec<String>,
}

impl Platform {
    pub(crate) async fn set_notification_rule(
        &self,
        user: &str,
        conv: &str,
        level: &str,
        keywords: &[String],
    ) -> Result<()> {
        let (user, conv) = (validate::id(user)?, validate::conv(conv)?);
        if MUTE_LEVELS.iter().all(|l| *l != level) {
            return Err(PlatformError::BadInput("level must be all|mention|none"));
        }
        if keywords.len() > 32 {
            return Err(PlatformError::BadInput("too many keywords"));
        }
        for kw in keywords {
            if kw.is_empty() || kw.chars().count() > 64 {
                return Err(PlatformError::BadInput("keyword must be 1..=64 chars"));
            }
        }
        let keywords = serde_json::to_string(keywords)?;
        let c = self.db().acquire();
        notification_repo::set(&c, user, conv, level, &keywords).await?;
        Ok(())
    }

    pub(crate) async fn notification_rule(
        &self,
        user: &str,
        conv: &str,
    ) -> Result<Option<NotificationRule>> {
        let conv = validate::conv(conv)?;
        let c = self.db().acquire();
        let row = notification_repo::get(&c, user, conv).await?;
        match row {
            Some((level, keywords_json)) => Ok(Some(NotificationRule {
                conv_id: conv.to_string(),
                level,
                keywords: serde_json::from_str(&keywords_json)?,
            })),
            None => Ok(None),
        }
    }

    pub(crate) async fn notification_rules(&self, user: &str) -> Result<Vec<NotificationRule>> {
        let c = self.db().acquire();
        let rows = notification_repo::list(&c, user).await?;
        let mut out = Vec::with_capacity(rows.len());
        for (conv_id, level, keywords_json) in rows {
            out.push(NotificationRule {
                conv_id,
                level,
                keywords: serde_json::from_str(&keywords_json)?,
            });
        }
        Ok(out)
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn rule_roundtrip_and_validation() {
        let p = Platform::in_memory().unwrap();
        let uid = p.register("alice", "pw").await.unwrap();
        let conv = "g-12345678";

        // 无规则 = None
        assert!(p.notification_rule(&uid, conv).await.unwrap().is_none());

        // 设置 mention + 关键词
        p.set_notification_rule(&uid, conv, "mention", &["广告".into(), "加微".into()])
            .await
            .unwrap();
        let rule = p.notification_rule(&uid, conv).await.unwrap().unwrap();
        assert_eq!(rule.level, "mention");
        assert_eq!(rule.keywords, vec!["广告".to_string(), "加微".to_string()]);

        // 覆盖更新
        p.set_notification_rule(&uid, conv, "none", &[])
            .await
            .unwrap();
        let rule = p.notification_rule(&uid, conv).await.unwrap().unwrap();
        assert_eq!(rule.level, "none");
        assert!(rule.keywords.is_empty());

        // 非法级别/关键词被拒
        assert!(p
            .set_notification_rule(&uid, conv, "loud", &[])
            .await
            .is_err());
        assert!(p
            .set_notification_rule(&uid, conv, "all", &["".into()])
            .await
            .is_err());
        let many: Vec<String> = (0..33).map(|i| format!("k{i}")).collect();
        assert!(p
            .set_notification_rule(&uid, conv, "all", &many)
            .await
            .is_err());

        // 列表
        p.set_notification_rule(&uid, "g-other0000", "all", &[])
            .await
            .unwrap();
        let all = p.notification_rules(&uid).await.unwrap();
        assert_eq!(all.len(), 2);
        // 他人隔离
        let bob = p.register("bob", "pw").await.unwrap();
        assert!(p.notification_rules(&bob).await.unwrap().is_empty());
    }
}
