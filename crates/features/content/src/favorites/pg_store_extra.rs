//! PG favorites 仓储补充原语（#682 PR2.5 切片 D）：收藏标签更新、表情包安装判定。
//!
//! 落在既有 `favorites.favorites` / `favorites.user_stickers` 表，不新增迁移。

use sqlx::Row;

use crate::favorites::model::FavoriteRecord;
use crate::favorites::pg_store::{decode_favorite, PgFavoritesError, PgFavoritesStore, PgResult};

impl PgFavoritesStore {
    /// 更新收藏标签（仅本人、未撤销）；不存在/越权 → NotFound。
    pub async fn update_favorite_label(
        &self,
        user_id: &str,
        favorite_id: &str,
        label: &str,
    ) -> PgResult<FavoriteRecord> {
        let now = crate::now_ms_global();
        let row = sqlx::query(
            "UPDATE favorites.favorites SET snapshot_label=$1, updated_at=$2 \
             WHERE id=$3 AND user_id=$4 AND revoked=FALSE RETURNING *",
        )
        .bind(label)
        .bind(now)
        .bind(favorite_id)
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Err(PgFavoritesError::NotFound(format!(
                "favorite {favorite_id} for user {user_id}"
            )));
        };
        decode_favorite(&row)
    }

    /// 判定表情包是否已安装（`sticker.send` 前置校验的真实读）。
    pub async fn is_sticker_installed(&self, user_id: &str, sticker_id: &str) -> PgResult<bool> {
        let n: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM favorites.user_stickers WHERE user_id=$1 AND sticker_id=$2",
        )
        .bind(user_id)
        .bind(sticker_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(n > 0)
    }
}
