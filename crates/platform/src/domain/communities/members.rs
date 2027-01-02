//! 社区成员/角色与社区本体：成员资格、社区角色判定、建社区/入社区/成员列表。

use super::*;

use crate::error::{PlatformError, Result};
use crate::validate;
use crate::Platform;

use crate::domain::repo::communities::{
    channel_community as repo_channel_community, channel_kind as repo_channel_kind,
    community_members as repo_community_members, community_role as repo_community_role,
    create_community as repo_create_community,
    insert_community_member as repo_insert_community_member, join_limits as repo_join_limits,
    lock_community_for_join as repo_lock_community_for_join, my_communities as repo_my_communities,
};

impl Platform {
    // ---- 成员/角色（TangSeng 形状） ----

    pub(super) async fn community_role(&self, community: &str, user: &str) -> Result<Option<i64>> {
        let c = self.db().acquire();
        repo_community_role(&c, community, user).await
    }

    pub(crate) async fn require_member(&self, community: &str, user: &str) -> Result<i64> {
        self.community_role(community, user)
            .await?
            .ok_or(PlatformError::Forbidden)
    }

    pub(crate) async fn require_manager(&self, community: &str, user: &str) -> Result<()> {
        match self.require_member(community, user).await? {
            r if r == ROLE_OWNER || r == ROLE_ADMIN => Ok(()),
            _ => Err(PlatformError::Forbidden),
        }
    }

    pub(crate) async fn channel_community(&self, channel: &str) -> Result<Option<String>> {
        let c = self.db().acquire();
        repo_channel_community(&c, channel).await
    }

    /// 频道发送裁决：announce 型仅管理员/群主（Mattermost 广播频道语义）；
    /// 其余三型成员可发。直播/语音的时间线在此为过渡承载，P5 媒体面接管。
    /// 频道类型（`text|announce|voice|live`）；不存在返回 `None`。
    pub(crate) async fn channel_kind(&self, channel: &str) -> Result<Option<String>> {
        let c = self.db().acquire();
        repo_channel_kind(&c, channel).await
    }

    pub(crate) async fn channel_send_allowed(&self, channel: &str, user: &str) -> Result<bool> {
        let perm = if self.channel_kind(channel).await?.as_deref() == Some("announce") {
            crate::domain::perms::Perm::PostInAnnounce
        } else {
            crate::domain::perms::Perm::PostMessage
        };
        self.can_in_channel(channel, user, perm).await
    }
    // ---- 社区 ----

    pub(crate) async fn create_community(
        &self,
        owner: &str,
        name: &str,
        member_limit: i64,
    ) -> Result<String> {
        let name = validate::name(name)?;
        let owner = validate::id(owner)?;
        let member_limit = member_limit.clamp(2, 100_000);
        let id = crate::auth::random_hex(8);
        let tx_id = id.clone();
        let now = wxlike_core::types::now_ms() as i64;
        self.db()
            .with_tx(move |c| async move {
                repo_create_community(&c, &tx_id, name, owner, member_limit, now).await
            })
            .await?;
        Ok(id)
    }

    pub(crate) async fn join_community(&self, community: &str, user: &str) -> Result<&'static str> {
        let state = self
            .join_community_without_snapshot(community, user)
            .await?;
        if state == "joined" {
            // 锁/事务必须在 sync 之前放掉：sync 自己还要开一次连接，std Mutex 不可重入。
            self.sync_community_channels(community).await?;
        }
        Ok(state)
    }

    /// 入社区但暂不刷新频道快照：async HTTP 路径在阻塞池里调用此方法，
    /// 回到 async 上下文后再收集/await 快照任务（不在请求路径走同步桥）。
    pub(crate) async fn join_community_without_snapshot(
        &self,
        community: &str,
        user: &str,
    ) -> Result<&'static str> {
        let community = validate::id(community)?;
        let user = validate::id(user)?;
        if self.community_role(community, user).await?.is_some() {
            return Ok("already_member");
        }
        // 成员上限必须在同一事务里“锁社区行 → 数当前成员 → 条件插入”，
        // 否则 PG 多连接并发 join 会在 READ COMMITTED 下双双通过 COUNT 检查而超员
        // （#654 HIGH：并发超员）。SQLite 由 Mutex 串行，PG 由社区行写锁串行。
        // 入社区恒为 ROLE_MEMBER：被踢者重进也不会恢复旧社区管理员；频道级旧授权
        // 由 kick 清理 + effective_channel_role 成员资格闸双重保证不复活。
        self.db()
            .with_tx(move |c| async move {
                let locked = repo_lock_community_for_join(&c, community).await?;
                if locked == 0 {
                    return Err(PlatformError::NotFound);
                }
                let Some((limit, current)) = repo_join_limits(&c, community).await? else {
                    return Err(PlatformError::NotFound);
                };
                if current >= limit {
                    return Err(PlatformError::BadInput("community member limit reached"));
                }
                let inserted = repo_insert_community_member(
                    &c,
                    community,
                    user,
                    ROLE_MEMBER,
                    wxlike_core::types::now_ms() as i64,
                )
                .await?;
                if inserted != 1 {
                    // 并发下主键冲突等异常：不静默当成加入成功。
                    return Err(PlatformError::Storage(
                        "community member insert affected unexpected rows".into(),
                    ));
                }
                Ok(())
            })
            .await?;
        Ok("joined")
    }

    pub(crate) async fn my_communities(&self, user: &str) -> Result<Vec<(CommunityRow, i64)>> {
        let c = self.db().acquire();
        repo_my_communities(&c, user).await
    }

    pub(crate) async fn community_members(
        &self,
        community: &str,
        user: &str,
    ) -> Result<Vec<(String, i64)>> {
        self.require_member(community, user).await?;
        let c = self.db().acquire();
        repo_community_members(&c, community).await
    }
}

#[cfg(test)]
mod security_tests {
    use super::*;
    use crate::Platform;
    use std::sync::Arc;

    /// #654 HIGH：成员上限必须在事务内原子判定，并发 join 不得超员。
    /// limit=2：owner 占 1 个名额，只剩 1 个；6 个用户并发加入，恰好 1 人成功。
    #[tokio::test]
    async fn concurrent_join_respects_member_limit_without_overshoot() {
        let p = Arc::new(Platform::in_memory().unwrap());
        let owner = p.register("owner", "pw").await.unwrap();
        let community = p.create_community(&owner, "小圈子", 2).await.unwrap();
        let mut users = Vec::new();
        for i in 0..6 {
            users.push(p.register(&format!("u{i}"), "pw").await.unwrap());
        }

        let mut joined = 0usize;
        let mut rejected = 0usize;
        std::thread::scope(|scope| {
            let mut handles = Vec::new();
            for user in &users {
                let p = p.clone();
                let community = community.clone();
                let user = user.clone();
                handles.push(scope.spawn(move || {
                    crate::test_block_on(async move { p.join_community(&community, &user).await })
                }));
            }
            for handle in handles {
                match handle.join().unwrap() {
                    Ok("joined") => joined += 1,
                    Ok("already_member") => {}
                    Ok(other) => panic!("unexpected join result: {other}"),
                    Err(_) => rejected += 1,
                }
            }
        });

        assert_eq!(joined, 1, "只剩 1 个名额，并发下恰好 1 人加入");
        assert_eq!(rejected, 5, "其余并发 join 必须被上限拒绝");
        let members = p.community_members(&community, &owner).await.unwrap();
        assert_eq!(members.len(), 2, "成员总数不得超过 member_limit=2");
    }

    /// 被踢者重新加入：社区角色恒为普通成员，不恢复旧管理员身份。
    #[tokio::test]
    async fn rejoining_kicked_member_resets_to_plain_member() {
        let p = Platform::in_memory().unwrap();
        let owner = p.register("owner", "pw").await.unwrap();
        let bob = p.register("bob", "pw").await.unwrap();
        let community = p.create_community(&owner, "社群", 10).await.unwrap();
        p.join_community(&community, &bob).await.unwrap();
        // owner 把 bob 提为社区管理员。
        p.set_member_role(&community, &owner, &bob, "admin")
            .await
            .unwrap();
        assert_eq!(
            p.require_member(&community, &bob).await.unwrap(),
            ROLE_ADMIN
        );

        p.kick_member(&community, &owner, &bob).await.unwrap();
        assert!(p.require_member(&community, &bob).await.is_err());

        assert_eq!(p.join_community(&community, &bob).await.unwrap(), "joined");
        assert_eq!(
            p.require_member(&community, &bob).await.unwrap(),
            ROLE_MEMBER,
            "重进必须是普通成员，不得恢复旧 admin"
        );
    }
}
