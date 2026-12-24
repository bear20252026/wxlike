//! 原生 PostgreSQL 关系仓储实现（#684 3B-5）。
//!
//! 内部持有共享 [`PgPool`]，可廉价 `clone` 共享。全部方法在 server 主 tokio
//! runtime 上原生异步执行；不 `block_on`、不持独立 runtime、不 `spawn_blocking`。
//! SQL 谓词、方向、排序与 0 行语义与既有 SQLite 直连 / 平台双后端路径逐字对齐，
//! 占位符由 SQLite `?n` 改写为 PG `$n`。

use sqlx::postgres::{PgPool, PgPoolOptions};
use sqlx::Row;

use crate::friend_read::FriendRequestRow;
use crate::stranger::MessageRequest;

use super::error::{PgRelError, PgRelResult};
use super::port::RelationsPgRepo;

/// 原生 PG 关系仓储。
#[derive(Clone)]
pub struct PgRelationsRepo {
    pool: PgPool,
}

impl PgRelationsRepo {
    /// 建立连接池并 `SELECT 1` 探活。
    pub async fn open(url: &str) -> PgRelResult<Self> {
        let pool = PgPoolOptions::new()
            .max_connections(10)
            .connect(url)
            .await?;
        sqlx::query("SELECT 1").execute(&pool).await?;
        Ok(Self { pool })
    }

    /// 从已有共享连接池构造（组合根注入 / 测试共享池）。
    pub fn from_pool(pool: PgPool) -> Self {
        Self { pool }
    }

    /// 暴露底层池，供测试断言与清理。
    pub fn pool(&self) -> &PgPool {
        &self.pool
    }
}

fn row_request(row: &sqlx::postgres::PgRow) -> PgRelResult<FriendRequestRow> {
    Ok(FriendRequestRow {
        id: row.try_get(0)?,
        from_uid: row.try_get(1)?,
        to_uid: row.try_get(2)?,
        message: row.try_get(3)?,
        status: row.try_get(4)?,
        created_at: row.try_get(5)?,
    })
}

fn row_message_request(row: &sqlx::postgres::PgRow) -> PgRelResult<MessageRequest> {
    Ok(MessageRequest {
        id: row.try_get(0)?,
        from_uid: row.try_get(1)?,
        to_uid: row.try_get(2)?,
        text: row.try_get(3)?,
        status: row.try_get(4)?,
        created_at: row.try_get(5)?,
    })
}

#[async_trait]
impl RelationsPgRepo for PgRelationsRepo {
    // ── 拉黑 ──────────────────────────────────────────────────────────────

    async fn is_blocked(&self, by: &str, target: &str) -> PgRelResult<bool> {
        let n: Option<i64> = sqlx::query_scalar(
            "SELECT COUNT(*) FROM blocks WHERE user_id = $1 AND blocked_id = $2",
        )
        .bind(by)
        .bind(target)
        .fetch_optional(&self.pool)
        .await?;
        Ok(n.map_or(0, |v| v) > 0)
    }

    async fn blocked_either(&self, a: &str, b: &str) -> PgRelResult<bool> {
        let n: Option<i64> = sqlx::query_scalar(
            "SELECT COUNT(*) FROM blocks WHERE (user_id = $1 AND blocked_id = $2) \
             OR (user_id = $2 AND blocked_id = $1)",
        )
        .bind(a)
        .bind(b)
        .fetch_optional(&self.pool)
        .await?;
        Ok(n.map_or(0, |v| v) > 0)
    }

    async fn blocked_ids(&self, user: &str) -> PgRelResult<Vec<String>> {
        let rows =
            sqlx::query("SELECT blocked_id FROM blocks WHERE user_id = $1 ORDER BY created_at")
                .bind(user)
                .fetch_all(&self.pool)
                .await?;
        rows.iter().map(|row| Ok(row.try_get(0)?)).collect()
    }

    async fn insert_block(&self, user: &str, target: &str, now: i64) -> PgRelResult<usize> {
        let affected = sqlx::query(
            "INSERT INTO blocks(user_id, blocked_id, created_at) VALUES($1, $2, $3) \
             ON CONFLICT DO NOTHING",
        )
        .bind(user)
        .bind(target)
        .bind(now)
        .execute(&self.pool)
        .await?
        .rows_affected();
        Ok(affected as usize)
    }

    async fn delete_block(&self, user: &str, target: &str) -> PgRelResult<usize> {
        let affected = sqlx::query("DELETE FROM blocks WHERE user_id = $1 AND blocked_id = $2")
            .bind(user)
            .bind(target)
            .execute(&self.pool)
            .await?
            .rows_affected();
        Ok(affected as usize)
    }

    // ── 好友申请 ───────────────────────────────────────────────────────────

    async fn friend_request_by_pair(
        &self,
        from_uid: &str,
        to_uid: &str,
    ) -> PgRelResult<Option<(String, String)>> {
        let row = sqlx::query(
            "SELECT id, status FROM friend_requests WHERE from_uid = $1 AND to_uid = $2",
        )
        .bind(from_uid)
        .bind(to_uid)
        .fetch_optional(&self.pool)
        .await?;
        match row {
            Some(row) => Ok(Some((row.try_get(0)?, row.try_get(1)?))),
            None => Ok(None),
        }
    }

    async fn friend_request_by_id(&self, req_id: &str) -> PgRelResult<Option<FriendRequestRow>> {
        let row = sqlx::query(
            "SELECT id, from_uid, to_uid, message, status, created_at FROM friend_requests WHERE id = $1",
        )
        .bind(req_id)
        .fetch_optional(&self.pool)
        .await?;
        row.map(|row| row_request(&row)).transpose()
    }

    async fn incoming_friend_requests(&self, me: &str) -> PgRelResult<Vec<FriendRequestRow>> {
        let rows = sqlx::query(
            "SELECT id, from_uid, to_uid, message, status, created_at FROM friend_requests \
             WHERE to_uid = $1 AND status = 'pending' ORDER BY created_at DESC",
        )
        .bind(me)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(|row| row_request(row)).collect()
    }

    async fn outgoing_friend_requests(&self, me: &str) -> PgRelResult<Vec<FriendRequestRow>> {
        let rows = sqlx::query(
            "SELECT id, from_uid, to_uid, message, status, created_at FROM friend_requests \
             WHERE from_uid = $1 ORDER BY created_at DESC",
        )
        .bind(me)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(|row| row_request(row)).collect()
    }

    async fn insert_friend_request(
        &self,
        id: &str,
        from_uid: &str,
        to_uid: &str,
        message: &str,
        now: i64,
    ) -> PgRelResult<usize> {
        let affected = sqlx::query(
            "INSERT INTO friend_requests(id, from_uid, to_uid, message, status, created_at) \
             VALUES($1, $2, $3, $4, 'pending', $5)",
        )
        .bind(id)
        .bind(from_uid)
        .bind(to_uid)
        .bind(message)
        .bind(now)
        .execute(&self.pool)
        .await?
        .rows_affected();
        Ok(affected as usize)
    }

    async fn reopen_friend_request(&self, id: &str, message: &str, now: i64) -> PgRelResult<usize> {
        let affected = sqlx::query(
            "UPDATE friend_requests SET status = 'pending', message = $2, created_at = $3 WHERE id = $1",
        )
        .bind(id)
        .bind(message)
        .bind(now)
        .execute(&self.pool)
        .await?
        .rows_affected();
        Ok(affected as usize)
    }

    async fn accept_friend_request(&self, req_id: &str) -> PgRelResult<usize> {
        let affected = sqlx::query(
            "UPDATE friend_requests SET status = 'accepted' WHERE id = $1 AND status = 'pending'",
        )
        .bind(req_id)
        .execute(&self.pool)
        .await?
        .rows_affected();
        Ok(affected as usize)
    }

    async fn decline_friend_request(&self, req_id: &str) -> PgRelResult<usize> {
        let affected = sqlx::query(
            "UPDATE friend_requests SET status = 'declined' WHERE id = $1 AND status = 'pending'",
        )
        .bind(req_id)
        .execute(&self.pool)
        .await?
        .rows_affected();
        Ok(affected as usize)
    }

    // ── 好友关系 ───────────────────────────────────────────────────────────

    async fn friend_exists(&self, user_id: &str, friend_id: &str) -> PgRelResult<bool> {
        let row = sqlx::query("SELECT 1 FROM friends WHERE user_id = $1 AND friend_id = $2")
            .bind(user_id)
            .bind(friend_id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(row.is_some())
    }

    async fn mutual_friends(&self, a: &str, b: &str) -> PgRelResult<bool> {
        let n: Option<i64> = sqlx::query_scalar(
            "SELECT COUNT(*) FROM friends WHERE (user_id = $1 AND friend_id = $2) \
             OR (user_id = $2 AND friend_id = $1)",
        )
        .bind(a)
        .bind(b)
        .fetch_optional(&self.pool)
        .await?;
        Ok(n.map_or(0, |v| v) == 2)
    }

    async fn ensure_friend(
        &self,
        user_id: &str,
        friend_id: &str,
        source: &str,
        now: i64,
    ) -> PgRelResult<usize> {
        let affected = sqlx::query(
            "INSERT INTO friends(user_id, friend_id, remark, source, created_at) \
             VALUES($1, $2, '', $3, $4) ON CONFLICT(user_id, friend_id) DO NOTHING",
        )
        .bind(user_id)
        .bind(friend_id)
        .bind(source)
        .bind(now)
        .execute(&self.pool)
        .await?
        .rows_affected();
        Ok(affected as usize)
    }

    async fn set_friend_remark(
        &self,
        remark: &str,
        me: &str,
        friend_id: &str,
    ) -> PgRelResult<usize> {
        let affected =
            sqlx::query("UPDATE friends SET remark = $1 WHERE user_id = $2 AND friend_id = $3")
                .bind(remark)
                .bind(me)
                .bind(friend_id)
                .execute(&self.pool)
                .await?
                .rows_affected();
        Ok(affected as usize)
    }

    async fn delete_friend(&self, user_id: &str, friend_id: &str) -> PgRelResult<usize> {
        let affected = sqlx::query("DELETE FROM friends WHERE user_id = $1 AND friend_id = $2")
            .bind(user_id)
            .bind(friend_id)
            .execute(&self.pool)
            .await?
            .rows_affected();
        Ok(affected as usize)
    }

    // ── 陌生人请求箱 ────────────────────────────────────────────────────────

    async fn upsert_message_request(
        &self,
        id: &str,
        from_uid: &str,
        to_uid: &str,
        text: &str,
        now: i64,
    ) -> PgRelResult<usize> {
        let affected = sqlx::query(
            "INSERT INTO message_requests(id, from_uid, to_uid, text, status, created_at) \
             VALUES($1, $2, $3, $4, 'pending', $5) \
             ON CONFLICT(from_uid, to_uid, status) DO UPDATE SET \
               text = excluded.text, created_at = excluded.created_at \
             WHERE message_requests.status = 'pending'",
        )
        .bind(id)
        .bind(from_uid)
        .bind(to_uid)
        .bind(text)
        .bind(now)
        .execute(&self.pool)
        .await?
        .rows_affected();
        Ok(affected as usize)
    }

    async fn incoming_message_requests(&self, to: &str) -> PgRelResult<Vec<MessageRequest>> {
        let rows = sqlx::query(
            "SELECT id, from_uid, to_uid, text, status, created_at FROM message_requests \
             WHERE to_uid = $1 AND status = 'pending' ORDER BY created_at DESC",
        )
        .bind(to)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(|row| row_message_request(row)).collect()
    }

    async fn outgoing_message_requests(&self, from: &str) -> PgRelResult<Vec<MessageRequest>> {
        let rows = sqlx::query(
            "SELECT id, from_uid, to_uid, text, status, created_at FROM message_requests \
             WHERE from_uid = $1 ORDER BY created_at DESC LIMIT 50",
        )
        .bind(from)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(|row| row_message_request(row)).collect()
    }

    async fn decide_message_request(
        &self,
        status: &str,
        id: &str,
        user: &str,
    ) -> PgRelResult<usize> {
        let affected = sqlx::query(
            "UPDATE message_requests SET status = $1 \
             WHERE id = $2 AND to_uid = $3 AND status = 'pending'",
        )
        .bind(status)
        .bind(id)
        .bind(user)
        .execute(&self.pool)
        .await?
        .rows_affected();
        Ok(affected as usize)
    }

    async fn accepted_message_request(&self, from_uid: &str, to_uid: &str) -> PgRelResult<bool> {
        let row = sqlx::query(
            "SELECT 1 FROM message_requests WHERE from_uid = $1 AND to_uid = $2 AND status = 'accepted'",
        )
        .bind(from_uid)
        .bind(to_uid)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.is_some())
    }

    async fn allow_strangers(&self, user: &str) -> PgRelResult<Option<i64>> {
        let row = sqlx::query("SELECT allow_strangers FROM user_settings WHERE user_id = $1")
            .bind(user)
            .fetch_optional(&self.pool)
            .await?;
        match row {
            Some(row) => Ok(Some(row.try_get(0)?)),
            None => Ok(None),
        }
    }

    async fn set_allow_strangers(&self, user: &str, allow: bool) -> PgRelResult<usize> {
        let affected = sqlx::query(
            "INSERT INTO user_settings(user_id, allow_strangers) VALUES($1, $2) \
             ON CONFLICT(user_id) DO UPDATE SET allow_strangers = excluded.allow_strangers",
        )
        .bind(user)
        .bind(i64::from(allow))
        .execute(&self.pool)
        .await?
        .rows_affected();
        Ok(affected as usize)
    }
}
