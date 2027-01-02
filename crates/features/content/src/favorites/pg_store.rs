//! 原生 PostgreSQL 收藏仓储（issue #682 PR 2.1）。
//!
//! 与 SQLite 版 [`crate::favorites::store`] / 同步 [`crate::favorites::Favorites`] 并存：SQLite 实现继续
//! 服务本地单测与桌面端，本模块只在服务端运行期由 `sqlx::PgPool` 驱动。所有 SQL 都是
//! sqlx 原生异步查询、`$1/$2` 占位符，不做运行时方言字符串改写，不包 `spawn_blocking`，
//! 复用 server 主 tokio runtime（零独立 runtime）。
//!
//! # 与 favorites-v1 契约逐项对齐
//!
//! * 对象收藏部分唯一索引 `(user_id, source_kind, kind, source_id) WHERE source_id<>''`
//!   （kind 进键，#654 HIGH 8）：并发重复收藏由数据库 23505 约束兜底，冲突后幂等返回
//!   既有行（若已撤销则恢复 revoked=FALSE），不做 TOCTOU 先查后插。
//! * 消息收藏按 `(user_id, source_conv, source_msg_id)` 部分唯一索引幂等；消息快照
//!   `source_id=''`，源消息删除不撤（快照语义）。
//! * 笔记 `client_id` 按 `(user_id, client_id)` 部分唯一幂等；显式保存走
//!   `expected_version` 条件 UPDATE（乐观锁），不匹配返回当前版本（conflict）。
//! * 表情包安装 `(user_id, sticker_id)` 主键幂等，卸载只删本人安装行；包创建在同一
//!   事务内写包与贴纸，license 白名单在服务端校验（fail-closed）。
//! * 删帖/删内容撤销对象收藏：[`PgFavoritesStore::revoke_object_favorites_in_tx`]
//!   直接 `SELECT favorites.revoke_object_favorites(...)`（数据库函数内条件 UPDATE，
//!   清空 text/media_id/snapshot_label 三列），由 content 仓储在同一 `PgConnection` 事务内
//!   调用；失败整体回滚。自动提交版本走同一 SQL 函数，无双轨漂移。
//!
//! 本模块**不接 server mount**（PR 2.2 边界）；PR 2.2 可直接 `PgFavoritesStore::from_pool`
//! 注入 `server/src/favorites_mount.rs`。

use sqlx::postgres::{PgConnection, PgPool};
use sqlx::Row;

use crate::error::ContentError;
use crate::favorites::model::{
    AuthoritativeMessage, FavoriteRecord, InstalledSticker, MessageFavoriteInput, Note,
    NoteVersion, Sticker, StickerPack, StickerPackInput, STICKER_LICENSE_WHITELIST,
};
use crate::favorites::ObjectAuthority;

/// PG 仓储错误：sqlx 错误透传，业务冲突/未找到/入参非法显式区分（fail-closed）。
#[derive(Debug, thiserror::Error)]
pub enum PgFavoritesError {
    /// 数据库访问失败（连接、约束、SQL 等）。
    #[error("PostgreSQL favorites storage failure: {0}")]
    Sql(#[from] sqlx::Error),
    /// 收藏/笔记/表情包不存在或不属于当前用户（不确认存在性）。
    #[error("not_found: {0}")]
    NotFound(String),
    /// 唯一约束冲突等并发冲突。
    #[error("conflict: {0}")]
    Conflict(String),
    /// 入参非法（license 不在白名单、visibility 非法等）。
    #[error("bad_input: {0}")]
    BadInput(String),
    /// 权威端口/外部依赖故障：HTTP 500（不得伪装成 not_found 404，#682 PR2.5 §9.3③）。
    #[error("internal: {0}")]
    Internal(String),
    /// 权威裁决明确拒绝（viewer 无权）：HTTP 403。
    #[error("forbidden: {0}")]
    Forbidden(String),
}

/// 收藏权威端口错误 → PG 仓储错误：存储/内部故障保持 500，不被误判成 404。
fn map_authority_error(err: ContentError) -> PgFavoritesError {
    match err {
        ContentError::Internal(m) => PgFavoritesError::Internal(m),
        ContentError::Storage(e) => PgFavoritesError::Internal(e.to_string()),
        ContentError::Forbidden(m) => PgFavoritesError::Forbidden(m),
        ContentError::NotFound(m) => PgFavoritesError::NotFound(m),
        ContentError::BadInput(m) => PgFavoritesError::BadInput(m),
        ContentError::Conflict(m) => PgFavoritesError::Conflict(m),
        ContentError::NotImplemented(m) => {
            PgFavoritesError::Internal(format!("权威裁决未实现: {m}"))
        }
    }
}

/// PG 收藏仓储结果别名。
pub type PgResult<T> = std::result::Result<T, PgFavoritesError>;

/// 原生 PostgreSQL 收藏仓储。内部持有连接池，可廉价 `clone` 给并发任务共享。
#[derive(Clone)]
pub struct PgFavoritesStore {
    pub(crate) pool: PgPool,
    _shared: Option<wxlike_pg_runtime::SharedPg>,
}

impl PgFavoritesStore {
    /// 建立连接池并执行 `SELECT 1` 探活。`url` 为 sqlx 风格 DSN。
    pub async fn open(url: &str) -> PgResult<Self> {
        let shared = wxlike_pg_runtime::SharedPg::connect(url).await?;
        let pool = shared.pool().clone();
        Ok(Self {
            pool,
            _shared: Some(shared),
        })
    }

    /// 从已有连接池构造（测试共享池 / 服务端注入）。
    pub fn from_pool(pool: PgPool) -> Self {
        Self {
            pool,
            _shared: None,
        }
    }

    /// 暴露底层池，供测试断言与清理。
    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    // ------------------------------------------------------------------ favorites

    /// 消息收藏（快照）：权威消息由服务端 [`crate::favorites::MessageAuthority`] 回查后传入，
    /// 仓储绝不信任客户端请求体。按消息唯一索引幂等。
    pub async fn add_message_favorite(
        &self,
        user_id: &str,
        input: &MessageFavoriteInput,
        authoritative: &AuthoritativeMessage,
    ) -> PgResult<FavoriteRecord> {
        let now = now_ms();
        let id = new_id("fav");
        // source_kind='message'、source_id=''（快照不参与对象部分唯一索引）。
        let inserted = sqlx::query(
            "INSERT INTO favorites.favorites \
             (id, user_id, source_kind, source_conv, source_msg_id, source_id, kind, text, \
              media_id, sender, sent_at_ms, snapshot_label, sort_order, revoked, created_at, updated_at) \
             VALUES ($1,$2,'message',$3,$4,'',$5,$6,$7,$8,$9,$10,0,FALSE,$11,$11) \
             ON CONFLICT DO NOTHING RETURNING id",
        )
        .bind(&id)
        .bind(user_id)
        .bind(&input.source_conv)
        .bind(&input.source_msg_id)
        .bind(&authoritative.kind)
        .bind(&authoritative.text)
        .bind(&authoritative.media_id)
        .bind(&authoritative.sender)
        .bind(authoritative.sent_at_ms)
        .bind(&input.snapshot_label)
        .bind(now)
        .fetch_optional(&self.pool)
        .await?;

        if inserted.is_some() {
            return self
                .get_favorite(user_id, &id)
                .await?
                .ok_or_else(|| PgFavoritesError::NotFound("inserted favorite missing".into()));
        }
        // 并发重复：已存在同 (user, conv, msg) 快照，幂等返回既有行。
        let row = sqlx::query(
            "SELECT * FROM favorites.favorites \
             WHERE user_id=$1 AND source_conv=$2 AND source_msg_id=$3 AND source_kind='message'",
        )
        .bind(user_id)
        .bind(&input.source_conv)
        .bind(&input.source_msg_id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or_else(|| {
            PgFavoritesError::NotFound("message favorite not found after conflict".into())
        })?;
        decode_favorite(&row)
    }

    /// 对象收藏（引用）：按 `(user, source_kind, kind, source_id)` 部分唯一索引幂等；
    /// 若既有行已被撤销（revoked=TRUE），重新收藏时恢复为有效并刷新快照。
    pub async fn add_object_favorite(
        &self,
        user_id: &str,
        kind: &str,
        source_id: &str,
        snapshot_label: &str,
    ) -> PgResult<FavoriteRecord> {
        if source_id.is_empty() {
            return Err(PgFavoritesError::BadInput(
                "object favorite source_id must be non-empty".into(),
            ));
        }
        let now = now_ms();
        let id = new_id("fav");
        let inserted = sqlx::query(
            "INSERT INTO favorites.favorites \
             (id, user_id, source_kind, source_conv, source_msg_id, source_id, kind, text, \
              media_id, sender, sent_at_ms, snapshot_label, sort_order, revoked, created_at, updated_at) \
             VALUES ($1,$2,'object','','',$3,$4,'','','',0,$5,0,FALSE,$6,$6) \
             ON CONFLICT DO NOTHING RETURNING id",
        )
        .bind(&id)
        .bind(user_id)
        .bind(source_id)
        .bind(kind)
        .bind(snapshot_label)
        .bind(now)
        .fetch_optional(&self.pool)
        .await?;

        if inserted.is_some() {
            return self
                .get_favorite(user_id, &id)
                .await?
                .ok_or_else(|| PgFavoritesError::NotFound("inserted favorite missing".into()));
        }

        // 唯一冲突（含已撤销行）：恢复并刷新快照，再回读。
        sqlx::query(
            "UPDATE favorites.favorites SET revoked=FALSE, snapshot_label=$1, updated_at=$2 \
             WHERE user_id=$3 AND source_kind='object' AND kind=$4 AND source_id=$5",
        )
        .bind(snapshot_label)
        .bind(now)
        .bind(user_id)
        .bind(kind)
        .bind(source_id)
        .execute(&self.pool)
        .await?;

        let row = sqlx::query(
            "SELECT * FROM favorites.favorites \
             WHERE user_id=$1 AND source_kind='object' AND kind=$2 AND source_id=$3",
        )
        .bind(user_id)
        .bind(kind)
        .bind(source_id)
        .fetch_one(&self.pool)
        .await?;
        decode_favorite(&row)
    }

    /// 对象收藏（引用）**落库前授权**（#682 PR2.5 §9.3③，fail-closed）。
    ///
    /// 先经 [`ObjectAuthority::visible`] 做 viewer/关系/媒体可见性裁决：
    /// * `Ok(false)`：明确不可见/不存在 → [`PgFavoritesError::NotFound`]（404 防探测）；
    /// * `Err`：权威仓储/依赖故障 → [`PgFavoritesError::Internal`]/[`PgFavoritesError::Forbidden`]
    ///   （500/403），**绝不**被 `.unwrap_or(false)` 吞成 404；
    /// * `Ok(true)`：再取权威快照标签（客户端显式传入非空时沿用，否则查权威表），
    ///   最后走 [`Self::add_object_favorite`] 的幂等落库（部分唯一索引 + 撤销恢复）。
    pub async fn add_object_favorite_authorized(
        &self,
        user_id: &str,
        kind: &str,
        source_id: &str,
        snapshot_label: &str,
        authority: &dyn ObjectAuthority,
    ) -> PgResult<FavoriteRecord> {
        if source_id.is_empty() {
            return Err(PgFavoritesError::BadInput(
                "object favorite source_id must be non-empty".into(),
            ));
        }
        let visible = authority
            .visible(user_id, kind, source_id)
            .await
            .map_err(map_authority_error)?;
        if !visible {
            return Err(PgFavoritesError::NotFound("对象不存在或无权收藏".into()));
        }
        let label = if snapshot_label.trim().is_empty() {
            authority
                .snapshot_label(kind, source_id)
                .await
                .map_err(map_authority_error)?
        } else {
            snapshot_label.to_string()
        };
        self.add_object_favorite(user_id, kind, source_id, &label)
            .await
    }

    /// 列出用户收藏（用户隔离）；`source_kind=Some("message"/"object")` 时过滤。
    pub async fn list_favorites(
        &self,
        user_id: &str,
        limit: i64,
        offset: i64,
        source_kind: Option<&str>,
    ) -> PgResult<Vec<FavoriteRecord>> {
        let limit = limit.clamp(1, 200);
        let rows = match source_kind {
            Some(kind) => {
                sqlx::query(
                    "SELECT * FROM favorites.favorites WHERE user_id=$1 AND source_kind=$2 \
                     ORDER BY sort_order DESC, created_at DESC LIMIT $3 OFFSET $4",
                )
                .bind(user_id)
                .bind(kind)
                .bind(limit)
                .bind(offset)
                .fetch_all(&self.pool)
                .await?
            }
            None => {
                sqlx::query(
                    "SELECT * FROM favorites.favorites WHERE user_id=$1 \
                     ORDER BY sort_order DESC, created_at DESC LIMIT $2 OFFSET $3",
                )
                .bind(user_id)
                .bind(limit)
                .bind(offset)
                .fetch_all(&self.pool)
                .await?
            }
        };
        rows.iter().map(decode_favorite).collect()
    }

    /// 取单条收藏（强制 user_id 归属，跨用户返回 None，不确认存在性）。
    pub async fn get_favorite(&self, user_id: &str, id: &str) -> PgResult<Option<FavoriteRecord>> {
        let row = sqlx::query("SELECT * FROM favorites.favorites WHERE id=$1 AND user_id=$2")
            .bind(id)
            .bind(user_id)
            .fetch_optional(&self.pool)
            .await?;
        row.map(|r| decode_favorite(&r)).transpose()
    }

    /// 删除本人收藏；返回是否实际删除（跨用户/不存在均 false）。
    pub async fn delete_favorite(&self, user_id: &str, id: &str) -> PgResult<bool> {
        let affected = sqlx::query("DELETE FROM favorites.favorites WHERE id=$1 AND user_id=$2")
            .bind(id)
            .bind(user_id)
            .execute(&self.pool)
            .await?
            .rows_affected();
        Ok(affected > 0)
    }

    /// 批量调整收藏排序（单事务，对齐 SQLite `Favorites::reorder`）。
    ///
    /// 逐条 `UPDATE ... WHERE id=$3 AND user_id=$4`；任一 id 不存在/不属于本人则
    /// 返回 [`PgFavoritesError::NotFound`] 并整体回滚（已更新的前序行一并撤销）。
    /// 单次最多 500 条（与 SQLite 一致）。
    pub async fn reorder_favorites_batch(&self, user_id: &str, ids: &[String]) -> PgResult<()> {
        if ids.len() > 500 {
            return Err(PgFavoritesError::BadInput("单次排序最多 500 条".into()));
        }
        let mut tx = self.pool.begin().await?;
        for (order, id) in ids.iter().enumerate() {
            let affected = sqlx::query(
                "UPDATE favorites.favorites SET sort_order=$1, updated_at=$2 WHERE id=$3 AND user_id=$4",
            )
            .bind(order as i64)
            .bind(now_ms())
            .bind(id)
            .bind(user_id)
            .execute(&mut *tx)
            .await?
            .rows_affected();
            if affected == 0 {
                return Err(PgFavoritesError::NotFound(format!(
                    "收藏 {id} 不属于本人或不存在"
                )));
            }
        }
        tx.commit().await?;
        Ok(())
    }

    /// 收藏搜索（本人范围内 ILIKE，转义通配符）。
    pub async fn search_favorites(
        &self,
        user_id: &str,
        query: &str,
        limit: i64,
    ) -> PgResult<Vec<FavoriteRecord>> {
        let limit = limit.clamp(1, 200);
        let escaped = query
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        let like = format!("%{escaped}%");
        let rows = sqlx::query(
            "SELECT * FROM favorites.favorites WHERE user_id=$1 AND revoked=FALSE \
             AND (text ILIKE $2 ESCAPE '\\' OR kind ILIKE $2 ESCAPE '\\' OR snapshot_label ILIKE $2 ESCAPE '\\') \
             ORDER BY created_at DESC LIMIT $3",
        )
        .bind(user_id)
        .bind(like)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(decode_favorite).collect()
    }

    /// 撤销对象收藏（自动提交单语句）。`user_id=""` 表示撤销所有收藏者（作者删帖）；
    /// `kind` 必须显式传入对象类型（如 `"moment"`），与部分唯一索引键一致，避免不同
    /// 对象类型复用同一 `source_id` 时误撤（#654 HIGH 8）。
    ///
    /// 直接调用数据库函数 `favorites.revoke_object_favorites`（同一事实源）：函数内
    /// 条件 UPDATE 仅命中 `revoked=FALSE` 的行，并清空引用快照三列
    /// `text/media_id/snapshot_label`（对齐 SQLite `service.rs` 撤权语义）。
    pub async fn revoke_object_favorites(
        &self,
        user_id: &str,
        source_kind: &str,
        kind: &str,
        source_id: &str,
    ) -> PgResult<u64> {
        let affected = sqlx::query_scalar::<_, i64>(
            "SELECT favorites.revoke_object_favorites($1, $2, $3, $4)",
        )
        .bind(user_id)
        .bind(source_kind)
        .bind(kind)
        .bind(source_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(affected.max(0) as u64)
    }

    /// 撤销对象收藏（在调用方事务内）：content 删帖与撤收藏必须同一事务，失败整体回滚。
    /// `kind` 为对象类型（如 `"moment"`）；`user_id=""` 撤销所有收藏者。
    ///
    /// 与自动提交版本共用同一 SQL 函数 `favorites.revoke_object_favorites`，避免
    /// Rust 内联 UPDATE 与数据库函数双轨漂移；函数在调用方 `PgConnection` 事务内执行，
    /// 任一失败由调用方回滚，已撤销行随事务恢复。
    pub async fn revoke_object_favorites_in_tx(
        conn: &mut PgConnection,
        user_id: &str,
        source_kind: &str,
        kind: &str,
        source_id: &str,
    ) -> PgResult<u64> {
        let affected = sqlx::query_scalar::<_, i64>(
            "SELECT favorites.revoke_object_favorites($1, $2, $3, $4)",
        )
        .bind(user_id)
        .bind(source_kind)
        .bind(kind)
        .bind(source_id)
        .fetch_one(&mut *conn)
        .await?;
        Ok(affected.max(0) as u64)
    }

    // ---------------------------------------------------------------------- notes

    /// 创建笔记；`client_id` 非空时按 (user, client_id) 幂等返回既有笔记。
    pub async fn create_note(
        &self,
        user_id: &str,
        client_id: &str,
        title: &str,
        body: &str,
    ) -> PgResult<Note> {
        let now = now_ms();
        let id = new_id("note");
        let result = sqlx::query(
            "INSERT INTO favorites.notes (id, user_id, client_id, title, body, version, created_at, updated_at) \
             VALUES ($1,$2,$3,$4,$5,1,$6,$6) ON CONFLICT DO NOTHING RETURNING id",
        )
        .bind(&id)
        .bind(user_id)
        .bind(client_id)
        .bind(title)
        .bind(body)
        .bind(now)
        .fetch_optional(&self.pool)
        .await;

        match result {
            Ok(Some(_)) => self
                .get_note(user_id, &id)
                .await?
                .ok_or_else(|| PgFavoritesError::NotFound("inserted note missing".into())),
            Ok(None) => {
                // 唯一冲突（client_id 幂等）：回读既有笔记。
                let row = sqlx::query(
                    "SELECT * FROM favorites.notes WHERE user_id=$1 AND client_id=$2 AND client_id<>''",
                )
                .bind(user_id)
                .bind(client_id)
                .fetch_one(&self.pool)
                .await?;
                decode_note(&row)
            }
            Err(e) if is_unique_violation(&e) => {
                let row = sqlx::query(
                    "SELECT * FROM favorites.notes WHERE user_id=$1 AND client_id=$2 AND client_id<>''",
                )
                .bind(user_id)
                .bind(client_id)
                .fetch_one(&self.pool)
                .await?;
                decode_note(&row)
            }
            Err(e) => Err(e.into()),
        }
    }

    /// 列出用户笔记（按更新时间倒序）。
    pub async fn list_notes(&self, user_id: &str) -> PgResult<Vec<Note>> {
        let rows =
            sqlx::query("SELECT * FROM favorites.notes WHERE user_id=$1 ORDER BY updated_at DESC")
                .bind(user_id)
                .fetch_all(&self.pool)
                .await?;
        rows.iter().map(decode_note).collect()
    }

    /// 取单条笔记（用户隔离）。
    pub async fn get_note(&self, user_id: &str, id: &str) -> PgResult<Option<Note>> {
        let row = sqlx::query("SELECT * FROM favorites.notes WHERE id=$1 AND user_id=$2")
            .bind(id)
            .bind(user_id)
            .fetch_optional(&self.pool)
            .await?;
        row.map(|r| decode_note(&r)).transpose()
    }

    /// 乐观锁更新：`expected_version` 匹配才递增；不匹配返回 `Err(current_version)`。
    pub async fn update_note_optimistic(
        &self,
        user_id: &str,
        id: &str,
        expected_version: i64,
        title: &str,
        body: &str,
    ) -> PgResult<Result<Note, i64>> {
        let now = now_ms();
        let updated = sqlx::query(
            "UPDATE favorites.notes SET title=$1, body=$2, version=version+1, updated_at=$3 \
             WHERE id=$4 AND user_id=$5 AND version=$6 RETURNING id",
        )
        .bind(title)
        .bind(body)
        .bind(now)
        .bind(id)
        .bind(user_id)
        .bind(expected_version)
        .fetch_optional(&self.pool)
        .await?;

        if updated.is_some() {
            let note = self
                .get_note(user_id, id)
                .await?
                .ok_or_else(|| PgFavoritesError::NotFound("updated note missing".into()))?;
            return Ok(Ok(note));
        }

        // 未更新：区分不存在（404）与版本冲突（返回当前版本）。
        let current = sqlx::query("SELECT version FROM favorites.notes WHERE id=$1 AND user_id=$2")
            .bind(id)
            .bind(user_id)
            .fetch_optional(&self.pool)
            .await?;
        match current {
            Some(row) => Ok(Err(row.try_get::<i64, _>("version")?)),
            None => Err(PgFavoritesError::NotFound(format!("note {id}"))),
        }
    }

    /// 显式更新笔记并在**同一事务**内写历史版本（§9.3④ NON-BLOCKING：CAS 成功后才写
    /// 版本快照，失败整体回滚，避免“更新已提交但版本写入失败”的两段自动提交）。
    ///
    /// 返回 `Ok(Note)`；乐观锁冲突返回 `Err(current_version)`；笔记不存在返回 NotFound。
    /// `note.autosave` 不写版本，仍走 [`Self::update_note_optimistic`]。
    pub async fn update_note_and_version(
        &self,
        user_id: &str,
        id: &str,
        expected_version: i64,
        title: &str,
        body: &str,
    ) -> PgResult<Result<Note, i64>> {
        let now = now_ms();
        let mut tx = self.pool.begin().await?;
        let updated = sqlx::query(
            "UPDATE favorites.notes SET title=$1, body=$2, version=version+1, updated_at=$3 \
             WHERE id=$4 AND user_id=$5 AND version=$6 RETURNING *",
        )
        .bind(title)
        .bind(body)
        .bind(now)
        .bind(id)
        .bind(user_id)
        .bind(expected_version)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = updated else {
            // 无更新：先在事务内区分版本冲突（409）与不存在（404），再回滚（无写入）。
            let current =
                sqlx::query("SELECT version FROM favorites.notes WHERE id=$1 AND user_id=$2")
                    .bind(id)
                    .bind(user_id)
                    .fetch_optional(&mut *tx)
                    .await?;
            tx.rollback().await?;
            return match current {
                Some(r) => Ok(Err(r.try_get::<i64, _>("version")?)),
                None => Err(PgFavoritesError::NotFound(format!("note {id}"))),
            };
        };
        let note = decode_note(&row)?;
        sqlx::query(
            "INSERT INTO favorites.note_versions (note_id, user_id, version, title, body, created_at) \
             VALUES ($1,$2,$3,$4,$5,$6) ON CONFLICT (note_id, version) DO NOTHING",
        )
        .bind(&note.id)
        .bind(user_id)
        .bind(note.version)
        .bind(&note.title)
        .bind(&note.body)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(Ok(note))
    }

    /// 删除笔记（仅本人）；同时删除其历史版本（同事务）。
    pub async fn delete_note(&self, user_id: &str, id: &str) -> PgResult<bool> {
        let mut tx = self.pool.begin().await?;
        let affected = sqlx::query("DELETE FROM favorites.notes WHERE id=$1 AND user_id=$2")
            .bind(id)
            .bind(user_id)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        if affected > 0 {
            sqlx::query("DELETE FROM favorites.note_versions WHERE note_id=$1 AND user_id=$2")
                .bind(id)
                .bind(user_id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(affected > 0)
    }

    /// 显式保存笔记历史版本（autosave 不调用）。
    pub async fn add_note_version(
        &self,
        user_id: &str,
        note_id: &str,
        version: i64,
        title: &str,
        body: &str,
    ) -> PgResult<()> {
        sqlx::query(
            "INSERT INTO favorites.note_versions (note_id, user_id, version, title, body, created_at) \
             VALUES ($1,$2,$3,$4,$5,$6) ON CONFLICT (note_id, version) DO NOTHING",
        )
        .bind(note_id)
        .bind(user_id)
        .bind(version)
        .bind(title)
        .bind(body)
        .bind(now_ms())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// 列出笔记历史版本（按版本倒序）。
    pub async fn list_note_versions(
        &self,
        user_id: &str,
        note_id: &str,
    ) -> PgResult<Vec<NoteVersion>> {
        let rows = sqlx::query(
            "SELECT version, title, body, created_at FROM favorites.note_versions \
             WHERE note_id=$1 AND user_id=$2 ORDER BY version DESC",
        )
        .bind(note_id)
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|r| {
                Ok(NoteVersion {
                    version: r.try_get("version")?,
                    title: r.try_get("title")?,
                    body: r.try_get("body")?,
                    created_at: r.try_get("created_at")?,
                })
            })
            .collect()
    }

    // ----------------------------------------------------------------- stickers

    /// 创建表情包（包 + 贴纸同一事务）；license 白名单与 visibility 在服务端校验。
    pub async fn create_sticker_pack(
        &self,
        creator_id: &str,
        input: &StickerPackInput,
    ) -> PgResult<StickerPack> {
        if !STICKER_LICENSE_WHITELIST.contains(&input.license.as_str()) {
            return Err(PgFavoritesError::BadInput(format!(
                "license not allowed: {}",
                input.license
            )));
        }
        let visibility = if input.visibility.is_empty() {
            "public"
        } else {
            input.visibility.as_str()
        };
        if !matches!(visibility, "public" | "private") {
            return Err(PgFavoritesError::BadInput(format!(
                "invalid visibility: {visibility}"
            )));
        }
        if input.stickers.len() > 100 {
            return Err(PgFavoritesError::BadInput(
                "too many stickers per pack".into(),
            ));
        }

        let now = now_ms();
        let pack_id = new_id("pack");
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO favorites.sticker_packs (id, creator_id, name, license, visibility, created_at, deleted) \
             VALUES ($1,$2,$3,$4,$5,$6,FALSE)",
        )
        .bind(&pack_id)
        .bind(creator_id)
        .bind(&input.name)
        .bind(&input.license)
        .bind(visibility)
        .bind(now)
        .execute(&mut *tx)
        .await?;

        let mut stickers = Vec::with_capacity(input.stickers.len());
        for (idx, s) in input.stickers.iter().enumerate() {
            let sticker_id = new_id("stk");
            sqlx::query(
                "INSERT INTO favorites.stickers (id, pack_id, media_id, name, sort_order, created_at) \
                 VALUES ($1,$2,$3,$4,$5,$6)",
            )
            .bind(&sticker_id)
            .bind(&pack_id)
            .bind(&s.media_id)
            .bind(&s.name)
            .bind(idx as i64)
            .bind(now)
            .execute(&mut *tx)
            .await?;
            stickers.push(Sticker {
                id: sticker_id,
                pack_id: pack_id.clone(),
                media_id: s.media_id.clone(),
                name: s.name.clone(),
                sort_order: idx as i64,
            });
        }
        tx.commit().await?;

        Ok(StickerPack {
            id: pack_id,
            creator_id: creator_id.to_string(),
            name: input.name.clone(),
            license: input.license.clone(),
            visibility: visibility.to_string(),
            created_at: now,
            stickers,
        })
    }

    /// 列出可见表情包：公开包 + 本人创建的私有包（用户隔离/可见性闸）。
    pub async fn list_sticker_packs(&self, viewer_id: &str) -> PgResult<Vec<StickerPack>> {
        let rows = sqlx::query(
            "SELECT id, creator_id, name, license, visibility, created_at FROM favorites.sticker_packs \
             WHERE deleted=FALSE AND (visibility='public' OR creator_id=$1) ORDER BY created_at DESC",
        )
        .bind(viewer_id)
        .fetch_all(&self.pool)
        .await?;
        let mut packs = Vec::with_capacity(rows.len());
        for row in &rows {
            let pack_id: String = row.try_get("id")?;
            let sticker_rows = sqlx::query(
                "SELECT id, pack_id, media_id, name, sort_order FROM favorites.stickers \
                 WHERE pack_id=$1 ORDER BY sort_order ASC",
            )
            .bind(&pack_id)
            .fetch_all(&self.pool)
            .await?;
            let stickers = sticker_rows
                .iter()
                .map(|r| {
                    Ok(Sticker {
                        id: r.try_get("id")?,
                        pack_id: r.try_get("pack_id")?,
                        media_id: r.try_get("media_id")?,
                        name: r.try_get("name")?,
                        sort_order: r.try_get("sort_order")?,
                    })
                })
                .collect::<PgResult<Vec<_>>>()?;
            packs.push(StickerPack {
                id: pack_id,
                creator_id: row.try_get("creator_id")?,
                name: row.try_get("name")?,
                license: row.try_get("license")?,
                visibility: row.try_get("visibility")?,
                created_at: row.try_get("created_at")?,
                stickers,
            });
        }
        Ok(packs)
    }

    /// 取单个表情包（公开或本人创建）。
    pub async fn get_sticker_pack(
        &self,
        viewer_id: &str,
        id: &str,
    ) -> PgResult<Option<StickerPack>> {
        let row = sqlx::query(
            "SELECT id, creator_id, name, license, visibility, created_at FROM favorites.sticker_packs \
             WHERE id=$1 AND deleted=FALSE AND (visibility='public' OR creator_id=$2)",
        )
        .bind(id)
        .bind(viewer_id)
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else { return Ok(None) };
        let pack_id: String = row.try_get("id")?;
        let sticker_rows = sqlx::query(
            "SELECT id, pack_id, media_id, name, sort_order FROM favorites.stickers \
             WHERE pack_id=$1 ORDER BY sort_order ASC",
        )
        .bind(&pack_id)
        .fetch_all(&self.pool)
        .await?;
        let stickers = sticker_rows
            .iter()
            .map(|r| {
                Ok(Sticker {
                    id: r.try_get("id")?,
                    pack_id: r.try_get("pack_id")?,
                    media_id: r.try_get("media_id")?,
                    name: r.try_get("name")?,
                    sort_order: r.try_get("sort_order")?,
                })
            })
            .collect::<PgResult<Vec<_>>>()?;
        Ok(Some(StickerPack {
            id: pack_id,
            creator_id: row.try_get("creator_id")?,
            name: row.try_get("name")?,
            license: row.try_get("license")?,
            visibility: row.try_get("visibility")?,
            created_at: row.try_get("created_at")?,
            stickers,
        }))
    }

    /// 删除表情包（仅创建者，软删）。
    pub async fn delete_sticker_pack(&self, creator_id: &str, id: &str) -> PgResult<bool> {
        let affected = sqlx::query(
            "UPDATE favorites.sticker_packs SET deleted=TRUE WHERE id=$1 AND creator_id=$2 AND deleted=FALSE",
        )
        .bind(id)
        .bind(creator_id)
        .execute(&self.pool)
        .await?
        .rows_affected();
        Ok(affected > 0)
    }

    /// 安装表情包（(user, sticker) 主键幂等）。
    pub async fn install_sticker(&self, user_id: &str, sticker_id: &str) -> PgResult<()> {
        sqlx::query(
            "INSERT INTO favorites.user_stickers (user_id, sticker_id, sort_order, installed_at) \
             VALUES ($1,$2,0,$3) ON CONFLICT (user_id, sticker_id) DO NOTHING",
        )
        .bind(user_id)
        .bind(sticker_id)
        .bind(now_ms())
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// 卸载本人表情包安装（只删本人行）。
    pub async fn uninstall_sticker(&self, user_id: &str, sticker_id: &str) -> PgResult<bool> {
        let affected =
            sqlx::query("DELETE FROM favorites.user_stickers WHERE user_id=$1 AND sticker_id=$2")
                .bind(user_id)
                .bind(sticker_id)
                .execute(&self.pool)
                .await?
                .rows_affected();
        Ok(affected > 0)
    }

    /// 列出用户已安装表情包（join 包与贴纸，带 license 与用户排序）。
    pub async fn list_installed_stickers(&self, user_id: &str) -> PgResult<Vec<InstalledSticker>> {
        let rows = sqlx::query(
            "SELECT s.id AS sticker_id, s.pack_id, s.media_id, s.name, p.license, us.sort_order \
             FROM favorites.user_stickers us \
             JOIN favorites.stickers s ON s.id = us.sticker_id \
             JOIN favorites.sticker_packs p ON p.id = s.pack_id \
             WHERE us.user_id=$1 AND p.deleted=FALSE \
             ORDER BY us.sort_order ASC, us.installed_at ASC",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?;
        rows.iter()
            .map(|r| {
                Ok(InstalledSticker {
                    sticker_id: r.try_get("sticker_id")?,
                    pack_id: r.try_get("pack_id")?,
                    media_id: r.try_get("media_id")?,
                    name: r.try_get("name")?,
                    license: r.try_get("license")?,
                    sort_order: r.try_get("sort_order")?,
                })
            })
            .collect()
    }

    /// 调整已安装表情包排序（仅本人）。
    pub async fn reorder_installed(
        &self,
        user_id: &str,
        sticker_id: &str,
        sort_order: i64,
    ) -> PgResult<bool> {
        let affected = sqlx::query(
            "UPDATE favorites.user_stickers SET sort_order=$1 WHERE user_id=$2 AND sticker_id=$3",
        )
        .bind(sort_order)
        .bind(user_id)
        .bind(sticker_id)
        .execute(&self.pool)
        .await?
        .rows_affected();
        Ok(affected > 0)
    }
}

// --------------------------------------------------------------------------- helpers

pub(crate) fn decode_favorite(row: &sqlx::postgres::PgRow) -> PgResult<FavoriteRecord> {
    Ok(FavoriteRecord {
        id: row.try_get("id")?,
        user_id: row.try_get("user_id")?,
        source_kind: row.try_get("source_kind")?,
        source_conv: row.try_get("source_conv")?,
        source_msg_id: row.try_get("source_msg_id")?,
        source_id: row.try_get("source_id")?,
        kind: row.try_get("kind")?,
        text: row.try_get("text")?,
        media_id: row.try_get("media_id")?,
        sender: row.try_get("sender")?,
        sent_at_ms: row.try_get("sent_at_ms")?,
        snapshot_label: row.try_get("snapshot_label")?,
        sort_order: row.try_get("sort_order")?,
        revoked: row.try_get("revoked")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

fn decode_note(row: &sqlx::postgres::PgRow) -> PgResult<Note> {
    Ok(Note {
        id: row.try_get("id")?,
        user_id: row.try_get("user_id")?,
        title: row.try_get("title")?,
        body: row.try_get("body")?,
        version: row.try_get("version")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

/// PG 唯一约束冲突（SQLSTATE 23505）。
fn is_unique_violation(e: &sqlx::Error) -> bool {
    matches!(e, sqlx::Error::Database(db) if db.code().as_deref() == Some("23505"))
}

fn now_ms() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn new_id(prefix: &str) -> String {
    use rand::Rng;
    let mut bytes = [0u8; 8];
    rand::thread_rng().fill(&mut bytes);
    format!("{prefix}_{}", hex::encode(bytes))
}
