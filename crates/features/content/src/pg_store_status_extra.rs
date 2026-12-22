//! PG 内容仓储补充原语（#682 PR2.5 切片 D）：状态背景草稿保存/读取。
//!
//! 落在既有 `content.status_background_drafts` 表（owner_id 唯一），不新增迁移。

use crate::pg_store::{decode_status, PgContentStore, PgResult, PgStatus};

impl PgContentStore {
    /// 列出全部活跃状态（编排层再按关系端口做受众可见性过滤）。
    pub async fn list_all_active_statuses(&self, limit: i64) -> PgResult<Vec<PgStatus>> {
        let limit = limit.clamp(1, 200);
        let rows = sqlx::query(
            "SELECT * FROM content.statuses WHERE state='active' ORDER BY created_at DESC LIMIT $1",
        )
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(decode_status).collect()
    }

    /// 保存状态背景（每用户唯一，upsert 覆盖 media_id）。
    pub async fn save_status_background(&self, owner_id: &str, media_id: &str) -> PgResult<()> {
        let now = crate::now_ms_global();
        let id = crate::new_id("sbg");
        sqlx::query(
            "INSERT INTO content.status_background_drafts (id, owner_id, media_id, updated_at) \
             VALUES ($1,$2,$3,$4) ON CONFLICT (owner_id) \
             DO UPDATE SET media_id=EXCLUDED.media_id, updated_at=EXCLUDED.updated_at",
        )
        .bind(&id)
        .bind(owner_id)
        .bind(media_id)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// 读取状态背景 media_id；未设置返回 `None`。
    pub async fn get_status_background(&self, owner_id: &str) -> PgResult<Option<String>> {
        let media_id: Option<String> = sqlx::query_scalar(
            "SELECT media_id FROM content.status_background_drafts WHERE owner_id=$1",
        )
        .bind(owner_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(media_id)
    }
}
