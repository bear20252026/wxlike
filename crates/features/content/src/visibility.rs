//! 读时可见性裁决（content-v1 不变式：作者永远可见自己的；好友/分组按读时刻关系；
//! 拉黑双向失效；删除后所有人都不可读——删除状态由调用方先判）。

use crate::model::RelationGraph;

/// 朋友圈可见性。`audience_group` 仅在 visibility=groups 时使用。
pub async fn moment_visible(
    viewer: &str,
    author: &str,
    visibility: &str,
    audience_group: &str,
    rel: &dyn RelationGraph,
) -> bool {
    if viewer == author {
        return true; // 作者永远可见自己的
    }
    if rel.blocked_either(author, viewer).await {
        return false; // 双向拉黑立即失效
    }
    match visibility {
        "public" => true,
        "friends" => rel.is_friend(author, viewer).await,
        "groups" => {
            rel.is_friend(author, viewer).await
                && rel.friend_group(author, viewer).await.as_deref() == Some(audience_group)
        }
        "private" => false, // 仅作者（上面已短路）
        _ => false,
    }
}

/// 状态受众可见性（friends/public/private）。
pub async fn status_visible(
    viewer: &str,
    owner: &str,
    audience: &str,
    rel: &dyn RelationGraph,
) -> bool {
    if viewer == owner {
        return true;
    }
    if rel.blocked_either(owner, viewer).await {
        return false;
    }
    match audience {
        "public" => true,
        "friends" => rel.is_friend(owner, viewer).await,
        "private" => false,
        _ => false,
    }
}

/// 视频/文章等公开内容的基础可见性：作者可见；非作者需未被拉黑（公开/好友由各自查询再过滤）。
pub async fn public_content_visible(viewer: &str, author: &str, rel: &dyn RelationGraph) -> bool {
    if viewer == author {
        return true;
    }
    !rel.blocked_either(author, viewer).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use std::collections::HashMap;

    struct FakeRel {
        friends: HashMap<(String, String), String>,
        blocks: Vec<(String, String)>,
    }
    #[async_trait]
    impl RelationGraph for FakeRel {
        async fn is_friend(&self, a: &str, b: &str) -> bool {
            self.friends.contains_key(&(a.to_string(), b.to_string()))
                || self.friends.contains_key(&(b.to_string(), a.to_string()))
        }
        async fn friend_group(&self, owner: &str, friend: &str) -> Option<String> {
            self.friends
                .get(&(owner.to_string(), friend.to_string()))
                .cloned()
        }
        async fn blocked_either(&self, a: &str, b: &str) -> bool {
            self.blocks
                .iter()
                .any(|(x, y)| (x == a && y == b) || (x == b && y == a))
        }
    }

    fn rel() -> FakeRel {
        let mut friends = HashMap::new();
        friends.insert(("a".into(), "in_g".into()), "同事".into());
        friends.insert(("a".into(), "out_g".into()), "朋友".into());
        FakeRel {
            friends,
            blocks: vec![],
        }
    }

    #[tokio::test]
    async fn group_visibility_matrix() {
        let r = rel();
        assert!(moment_visible("in_g", "a", "groups", "同事", &r).await);
        assert!(!moment_visible("out_g", "a", "groups", "同事", &r).await);
        assert!(moment_visible("out_g", "a", "friends", "", &r).await);
        assert!(!moment_visible("stranger", "a", "friends", "", &r).await);
        assert!(moment_visible("stranger", "a", "public", "", &r).await);
        assert!(!moment_visible("stranger", "a", "private", "", &r).await);
        assert!(moment_visible("a", "a", "private", "", &r).await);
    }

    #[tokio::test]
    async fn block_invalidates_both_directions() {
        let mut r = rel();
        r.blocks.push(("a".into(), "in_g".into()));
        assert!(!moment_visible("in_g", "a", "public", "", &r).await);
        assert!(!moment_visible("in_g", "a", "friends", "", &r).await);
        // 作者本人仍可见
        assert!(moment_visible("a", "a", "private", "", &r).await);
    }

    #[tokio::test]
    async fn status_audience() {
        let r = rel();
        assert!(status_visible("in_g", "a", "friends", &r).await);
        assert!(!status_visible("stranger", "a", "friends", &r).await);
        assert!(status_visible("stranger", "a", "public", &r).await);
        assert!(!status_visible("stranger", "a", "private", &r).await);
    }
}
