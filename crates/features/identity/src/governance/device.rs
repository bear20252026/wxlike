//! G02-09 管理端设备撤销：`POST /api/admin/identity/devices/{id}/revoke`。
//!
//! 与 G02-01 用户自助 `device::revoke` 的区别只在**操作者**：这里是管理
//! audience（`authenticate_operator`），不需要设备归属者本人，也不要求 step-up
//! （管理面的两阶段确认在 adminx 侧，域侧只认 admin 令牌）。撤销规则本体复用
//! `device::revoke`：会话 + 刷新链 + step-up 同一事务作废，幂等命中不产生二次
//! 效果。设备密钥作废是进程内效果，经 [`GovernanceEvent::DeviceRevoked`] 交平台。

use rusqlite::Connection;

use super::{
    append_audit_with, authenticate_operator_with, check_actor, check_reason, check_target,
    reference, AuditDraft, GovernCommand, GovernEffect, GovernanceEvent, PlatformGovernancePort,
};
use crate::sqlport::{SqlExec, SqliteExec};
use crate::{device, IdError, Result};

/// 管理端撤销设备。`cmd.target` 是 device_id。
/// **SQLite 事务适配层（非端口双入口）。** 本函数直接接收 `&Connection`，在内部
/// 开启事务、调用 `revoke_device_tx` 后提交，并在提交后经 `port.dispatch` 派发事件；
/// 多语句、提交/回滚与事件派发边界都在本层，属于 SQLite 装配适配，不是端口面。
/// 端口核心（`SqlExec`/内存实现可注入，事务由调用方持有，事件在提交后由调用方派发）
/// 是 `revoke_device_tx`；跨存储或生产装配应走该端口核心。
pub async fn revoke_device(
    conn: &Connection,
    operator_token: &str,
    cmd: &GovernCommand,
    port: &dyn PlatformGovernancePort,
    now: i64,
) -> Result<GovernEffect> {
    let tx = conn.unchecked_transaction()?;
    let effect = revoke_device_tx(&SqliteExec(&tx), operator_token, cmd, now).await?;
    tx.commit()?;
    port.dispatch(&effect.events);
    Ok(effect)
}

/// 端口版设备撤销：调用方负责事务边界，事件在提交后由调用方派发。
pub async fn revoke_device_tx<E: SqlExec + ?Sized>(
    exec: &E,
    operator_token: &str,
    cmd: &GovernCommand,
    now: i64,
) -> Result<GovernEffect> {
    let device_id = check_target(&cmd.target)?;
    let reason = check_reason(&cmd.reason)?;
    let actor = check_actor(&cmd.actor)?;
    authenticate_operator_with(exec, operator_token, now).await?;

    let row = device::get_with(exec, &device_id)
        .await?
        .ok_or(IdError::NotFound("device"))?;
    let user_id = row.user_id.clone();
    let already = !row.is_active();
    let before = serde_json::json!({
        "device_id": device_id,
        "user_id": user_id,
        "state": if already { "revoked" } else { "active" },
    });

    // 复用域撤销：幂等命中返回 sessions=0；未撤销则同事务作废会话/刷新链/step-up。
    let outcome = device::revoke_with(exec, &user_id, &device_id, now).await?;
    let sessions_revoked = outcome.sessions as u64;
    let after = serde_json::json!({
        "device_id": device_id,
        "user_id": user_id,
        "state": "revoked",
    });

    let seq = append_audit_with(
        exec,
        &revoke_draft(&RevokeDraftInput {
            device_id: &device_id,
            actor: &actor,
            reason: &reason,
            cmd,
            before: &before,
            after: &after,
            sessions_revoked,
            already,
            now,
        }),
    )
    .await?;

    Ok(GovernEffect {
        reference: reference("device.revoke", seq),
        before,
        after,
        sessions_revoked,
        already,
        events: revoke_events(&user_id, &device_id, sessions_revoked),
    })
}

/// 回执要带的三类事件：设备作废 → （可选）会话撤销 → 两级缓存清理。
fn revoke_events(user_id: &str, device_id: &str, sessions_revoked: u64) -> Vec<GovernanceEvent> {
    let mut events = vec![GovernanceEvent::DeviceRevoked {
        user_id: user_id.to_string(),
        device_id: device_id.to_string(),
    }];
    if sessions_revoked > 0 {
        events.push(GovernanceEvent::SessionsRevoked {
            user_id: user_id.to_string(),
            count: sessions_revoked,
        });
    }
    events.push(GovernanceEvent::CacheClear {
        scope: "device".to_string(),
        key: device_id.to_string(),
    });
    events.push(GovernanceEvent::CacheClear {
        scope: "user".to_string(),
        key: user_id.to_string(),
    });
    events
}

/// 构造设备撤销审计回执所需的全部字段。
struct RevokeDraftInput<'a> {
    device_id: &'a str,
    actor: &'a str,
    reason: &'a str,
    cmd: &'a GovernCommand,
    before: &'a serde_json::Value,
    after: &'a serde_json::Value,
    sessions_revoked: u64,
    already: bool,
    now: i64,
}

fn revoke_draft<'a>(input: &RevokeDraftInput<'a>) -> AuditDraft<'a> {
    let RevokeDraftInput {
        device_id,
        actor,
        reason,
        cmd,
        before,
        after,
        sessions_revoked,
        already,
        now,
    } = *input;
    AuditDraft {
        action: "device.revoke",
        target: device_id,
        actor,
        reason,
        trace: &cmd.trace,
        before,
        after,
        sessions_revoked,
        already,
        at: now,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::db;
    use crate::{device::Registration, Audience};
    use async_trait::async_trait;

    struct NoopPort;
    #[async_trait]
    impl PlatformGovernancePort for NoopPort {
        async fn mirror_user_state(
            &self,
            _user_id: &str,
            _suspended: bool,
            _disabled: bool,
            _until_ms: Option<i64>,
        ) -> Result<()> {
            Ok(())
        }
        fn dispatch(&self, _events: &[GovernanceEvent]) {}
    }

    async fn admin_token(conn: &Connection) -> String {
        let reg = Registration {
            platform: "desktop".into(),
            ..Default::default()
        };
        device::register_with(
            &crate::sqlport::SqliteExec(conn),
            "ops",
            "dev-ops00001",
            &reg,
            1_000,
        )
        .await
        .unwrap();
        let grant =
            crate::session::open_default(conn, "ops", "dev-ops00001", Audience::Admin, "", 1_000)
                .await
                .unwrap();
        grant.access_token
    }

    fn cmd(target: &str) -> GovernCommand {
        GovernCommand {
            target: target.into(),
            reason: "设备丢失".into(),
            until_ms: None,
            actor: "ops".into(),
            trace: "t1".into(),
            verb: None,
            new_owner: None,
        }
    }

    #[tokio::test]
    async fn revoke_kills_sessions_and_is_idempotent() {
        let conn = db();
        let token = admin_token(&conn).await;
        let reg = Registration {
            platform: "android".into(),
            ..Default::default()
        };
        device::register_with(
            &crate::sqlport::SqliteExec(&conn),
            "u1",
            "dev-aaaa1111",
            &reg,
            1_000,
        )
        .await
        .unwrap();
        let grant =
            crate::session::open_default(&conn, "u1", "dev-aaaa1111", Audience::User, "", 1_000)
                .await
                .unwrap();

        let effect = revoke_device(&conn, &token, &cmd("dev-aaaa1111"), &NoopPort, 1_100)
            .await
            .unwrap();
        assert_eq!(effect.sessions_revoked, 1);
        assert!(!effect.already);
        assert!(crate::session::authenticate_with(
            &crate::sqlport::SqliteExec(&conn),
            &grant.access_token,
            Audience::User,
            1_200
        )
        .await
        .is_err());

        let again = revoke_device(&conn, &token, &cmd("dev-aaaa1111"), &NoopPort, 1_300)
            .await
            .unwrap();
        assert!(again.already);
        assert_eq!(again.sessions_revoked, 0);
    }

    #[tokio::test]
    async fn user_token_cannot_revoke_device() {
        let conn = db();
        let reg = Registration {
            platform: "android".into(),
            ..Default::default()
        };
        device::register_with(
            &crate::sqlport::SqliteExec(&conn),
            "u1",
            "dev-aaaa1111",
            &reg,
            1_000,
        )
        .await
        .unwrap();
        let user =
            crate::session::open_default(&conn, "u1", "dev-aaaa1111", Audience::User, "", 1_000)
                .await
                .unwrap();
        let err = revoke_device(
            &conn,
            &user.access_token,
            &cmd("dev-aaaa1111"),
            &NoopPort,
            1_100,
        )
        .await
        .unwrap_err();
        assert!(matches!(err, IdError::Unauthorized(_)));
        // 设备仍然活跃（越权没有产生效果）。
        assert!(
            device::get_with(&crate::sqlport::SqliteExec(&conn), "dev-aaaa1111")
                .await
                .unwrap()
                .unwrap()
                .is_active()
        );
    }

    #[tokio::test]
    async fn unknown_device_is_not_found() {
        let conn = db();
        let token = admin_token(&conn).await;
        let err = revoke_device(&conn, &token, &cmd("dev-missing0"), &NoopPort, 1_100)
            .await
            .unwrap_err();
        assert!(matches!(err, IdError::NotFound(_)));
    }
}
