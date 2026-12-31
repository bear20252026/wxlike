//! `wxlike_identity::sqlport::SqlExec` / `QrExec` 的平台实现：把 owned
//! [`StorageConnection`] 适配成文本/整数参数 + 按列类型取一行的最小执行面。
//!
//! 只做参数与行的翻译，不含 SQL；SQL 与状态机留在各自域里。

use std::future::Future;
use std::pin::Pin;

use crate::error::PlatformError;
use crate::storage::port::{Param, Params};
use crate::storage::{StorageConnection, StorageDialect, StorageRow};
use wxlike_identity::qr_login::{QrExec, QrKind, QrParam, QrValue};
use wxlike_relations::exec::{RelExec, RelKind, RelParam, RelValue};

/// 身份域异步执行器的平台后端适配器。持有存储句柄的共享引用；
/// [`StorageConnection`] 本身 owned、Clone、Send + Sync，故引用跨 `.await` 安全。
#[derive(Clone, Copy)]
pub struct StorageSqlExec<'b>(pub &'b StorageConnection);

impl<'b> StorageSqlExec<'b> {
    pub fn new(conn: &'b StorageConnection) -> Self {
        Self(conn)
    }
}

/// relations 域异步 [`RelExec`] 端口的平台后端适配器（RelExec 段专属）。
///
/// 与 identity 段的 [`StorageSqlExec`] 分开命名，避免 relations 调用方继续
/// 引用旧同步桥类型；内部仍委托同一存储执行面。
#[derive(Clone, Copy)]
pub struct RelExecAdapter<'b>(pub &'b StorageConnection);

impl<'b> RelExecAdapter<'b> {
    pub fn new(conn: &'b StorageConnection) -> Self {
        Self(conn)
    }
}

fn param(p: &QrParam) -> Param {
    match p {
        QrParam::Text(v) => Param::Text(v.clone()),
        QrParam::Int(v) => Param::Int(*v),
        QrParam::NullText => Param::NullText,
        QrParam::NullInt => Param::NullInt,
    }
}

/// 平台存储错误 → 身份域错误。
///
/// 旧实现把所有 [`PlatformError`] 压成 `IdError::Storage(String)`，唯一冲突 /
/// NotFound / Forbidden 等可判别语义跨端口后全部退化成 500 Storage 字符串
/// （#652 MEDIUM 8）。这里按 `IdError` **既有变体**保留语义；`IdError` 没有对应
/// 变体的（Io/Mail/Internal/Unavailable 等）才落 `Storage(String)` 兜底，原始
/// Display 文本不丢。`IdError::Conflict`/`NotFound` 只承载 `&'static str`，
/// 故保留变体判别（409/404），动态细节文本不跨端口传递（存储错误详情本不面向客户端）。
fn db_err(e: PlatformError) -> wxlike_identity::IdError {
    use wxlike_identity::IdError as Id;
    match e {
        PlatformError::Sqlite(e) => Id::Db(e),
        PlatformError::Storage(msg) => Id::Storage(msg),
        PlatformError::Codec(e) => Id::Json(e),
        PlatformError::BadInput(msg) => Id::BadInput(msg),
        PlatformError::NotFound => Id::NotFound("not found"),
        PlatformError::Conflict(_) => Id::Conflict("conflict"),
        PlatformError::Unauthorized | PlatformError::RefreshReplayed { .. } => {
            Id::Unauthorized("unauthorized")
        }
        PlatformError::Forbidden
        | PlatformError::AdminRequired
        | PlatformError::CaptchaRequired => Id::Forbidden("forbidden"),
        PlatformError::RateLimited { retry_after_ms } => {
            // u64 -> i64 必须饱和：直接 `as i64` 在 > i64::MAX 时会回绕成负数，
            // 把重试等待变成负的 retry_after_ms（#652 MEDIUM 8 / #657 红线）。
            let retry_after_ms = i64::try_from(retry_after_ms).unwrap_or(i64::MAX);
            Id::RateLimited { retry_after_ms }
        }
        PlatformError::PayloadTooLarge => Id::BadInput("payload too large"),
        // 状态机拒绝（409）在身份端口无独立变体，用 Conflict 保留 409 语义。
        PlatformError::Blocked(_) => Id::Conflict("blocked"),
        // 以下变体 IdError 无对应：保留文本走 Storage 兜底（5xx 语义不变）。
        PlatformError::Io(e) => Id::Storage(e.to_string()),
        PlatformError::Mail(msg) => Id::Storage(msg),
        PlatformError::Internal(msg) => Id::Storage(msg),
        PlatformError::Unavailable(msg) => Id::Storage(msg.to_string()),
    }
}

fn opt_text(r: &StorageRow, i: usize) -> Result<QrValue, PlatformError> {
    match r.get::<_, Option<String>>(i)? {
        Some(v) => Ok(QrValue::Text(v)),
        None => Ok(QrValue::Null),
    }
}

fn opt_int(r: &StorageRow, i: usize) -> Result<QrValue, PlatformError> {
    match r.get::<_, Option<i64>>(i)? {
        Some(v) => Ok(QrValue::Int(v)),
        None => Ok(QrValue::Null),
    }
}

fn cell(r: &StorageRow, i: usize, kind: &QrKind) -> Result<QrValue, PlatformError> {
    match kind {
        QrKind::Text => Ok(QrValue::Text(r.get::<_, String>(i)?)),
        QrKind::Int => Ok(QrValue::Int(r.get::<_, i64>(i)?)),
        QrKind::OptText => opt_text(r, i),
        QrKind::OptInt => opt_int(r, i),
    }
}

impl<'b> QrExec for StorageSqlExec<'b> {
    fn exec<'a>(
        &'a self,
        sql: &'a str,
        params: &'a [QrParam],
    ) -> Pin<Box<dyn Future<Output = Result<usize, wxlike_identity::IdError>> + Send + 'a>> {
        Box::pin(async move {
            let bound = Params::new(params.iter().map(param).collect());
            self.0.execute(sql, bound).await.map_err(db_err)
        })
    }

    fn query<'a>(
        &'a self,
        sql: &'a str,
        params: &'a [QrParam],
        kinds: &'a [QrKind],
    ) -> Pin<
        Box<
            dyn Future<Output = Result<Option<Vec<QrValue>>, wxlike_identity::IdError>> + Send + 'a,
        >,
    > {
        Box::pin(async move {
            let bound = Params::new(params.iter().map(param).collect());
            let row = self
                .0
                .query_row(sql, bound, |r: &StorageRow| {
                    let mut out = Vec::with_capacity(kinds.len());
                    for (i, kind) in kinds.iter().enumerate() {
                        out.push(cell(r, i, kind)?);
                    }
                    Ok(out)
                })
                .await;
            match row {
                Ok(values) => Ok(Some(values)),
                Err(PlatformError::NotFound) => Ok(None),
                Err(e) => Err(db_err(e)),
            }
        })
    }

    fn query_many<'a>(
        &'a self,
        sql: &'a str,
        params: &'a [QrParam],
        kinds: &'a [QrKind],
    ) -> Pin<
        Box<dyn Future<Output = Result<Vec<Vec<QrValue>>, wxlike_identity::IdError>> + Send + 'a>,
    > {
        Box::pin(async move {
            let bound = Params::new(params.iter().map(param).collect());
            let stmt = self.0.prepare(sql).map_err(db_err)?;
            let rows = stmt
                .query_map(bound, |r: &StorageRow| {
                    let mut out = Vec::with_capacity(kinds.len());
                    for (i, kind) in kinds.iter().enumerate() {
                        out.push(cell(r, i, kind)?);
                    }
                    Ok(out)
                })
                .await
                .map_err(db_err)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row.map_err(db_err)?);
            }
            Ok(out)
        })
    }

    fn insert_returning<'a>(
        &'a self,
        sql: &'a str,
        params: &'a [QrParam],
        returning_col: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<i64, wxlike_identity::IdError>> + Send + 'a>> {
        Box::pin(async move {
            match self.0.dialect() {
                StorageDialect::Sqlite => {
                    // 单 gate + 单次阻塞任务内完成 INSERT 与 last_insert_rowid，
                    // 避免两次取 gate 之间被插队。
                    let bound = Params::new(params.iter().map(param).collect());
                    self.0.execute_last_rowid(sql, bound).await.map_err(db_err)
                }
                StorageDialect::Postgres => {
                    // 列名由调用方按目标表主键显式给出（当前均为 `seq`），不再硬编码。
                    let sql = format!("{sql} RETURNING {returning_col}");
                    let bound = Params::new(params.iter().map(param).collect());
                    let value = self
                        .0
                        .query_row(&sql, bound, |r: &StorageRow| r.get::<_, i64>(0))
                        .await
                        .map_err(db_err)?;
                    Ok(value)
                }
            }
        })
    }

    fn table_exists<'a>(
        &'a self,
        name: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<bool, wxlike_identity::IdError>> + Send + 'a>> {
        Box::pin(async move {
            match self.0.dialect() {
                StorageDialect::Sqlite => {
                    let value = self
                        .0
                        .query_row(
                            "SELECT COUNT(*) FROM sqlite_master \
                             WHERE type IN ('table', 'view') AND name = ?1",
                            Params::new(vec![Param::Text(name.to_string())]),
                            |r: &StorageRow| r.get::<_, i64>(0),
                        )
                        .await
                        .map_err(db_err)?;
                    Ok(value > 0)
                }
                StorageDialect::Postgres => {
                    // 限定 current_schema()，避免同名表在其它 schema 下被误判存在（#635 P2）。
                    let value = self
                        .0
                        .query_row(
                            "SELECT COUNT(*) FROM information_schema.tables \
                             WHERE table_schema = current_schema() AND table_name = ?1",
                            Params::new(vec![Param::Text(name.to_string())]),
                            |r: &StorageRow| r.get::<_, i64>(0),
                        )
                        .await
                        .map_err(db_err)?;
                    Ok(value > 0)
                }
            }
        })
    }
}

fn rel_param(p: &RelParam) -> QrParam {
    match p {
        RelParam::Text(v) => QrParam::Text(v.clone()),
        RelParam::Int(v) => QrParam::Int(*v),
        RelParam::NullText => QrParam::NullText,
        RelParam::NullInt => QrParam::NullInt,
    }
}

fn rel_kind(kind: &RelKind) -> QrKind {
    match kind {
        RelKind::Text => QrKind::Text,
        RelKind::Int => QrKind::Int,
        RelKind::OptText => QrKind::OptText,
        RelKind::OptInt => QrKind::OptInt,
    }
}

/// 身份域错误 → 关系域错误。
///
/// [`RelExec`] 复用 [`QrExec`] 的存储执行面，[`db_err`] 已把平台错误保留为
/// `IdError` 语义；这里再按 `RelError` 既有变体搬运，避免二次压成
/// `RelError::Storage(String)`（#652 MEDIUM 8）。`RelError` 没有
/// Unauthorized/RateLimited/Expired 变体：关系域把访问拒绝统一归 `Forbidden`，
/// 其余无对应的落 `Storage` 兜底，不把可判别错误伪装成 500。
fn rel_err(e: wxlike_identity::IdError) -> wxlike_relations::RelError {
    use wxlike_relations::RelError as Rel;
    match e {
        wxlike_identity::IdError::BadInput(msg) => Rel::BadInput(msg),
        wxlike_identity::IdError::Forbidden(msg) => Rel::Forbidden(msg),
        wxlike_identity::IdError::NotFound(msg) => Rel::NotFound(msg),
        wxlike_identity::IdError::Conflict(msg) => Rel::Conflict(msg),
        wxlike_identity::IdError::Corrupt(msg) => Rel::Corrupt(msg),
        wxlike_identity::IdError::Db(e) => Rel::Db(e),
        wxlike_identity::IdError::Storage(msg) => Rel::Storage(msg),
        wxlike_identity::IdError::Json(e) => Rel::Json(e),
        // RelError 无 401/429/过期变体：访问类拒绝归 Forbidden（403），不落成 500。
        wxlike_identity::IdError::Unauthorized(msg) => Rel::Forbidden(msg),
        wxlike_identity::IdError::Expired => Rel::Forbidden("expired"),
        wxlike_identity::IdError::RateLimited { .. } => Rel::Forbidden("rate limited"),
    }
}

fn rel_value(v: QrValue) -> RelValue {
    match v {
        QrValue::Text(v) => RelValue::Text(v),
        QrValue::Int(v) => RelValue::Int(v),
        QrValue::Null => RelValue::Null,
    }
}

impl<'b> RelExec for RelExecAdapter<'b> {
    fn exec<'a>(
        &'a self,
        sql: &'a str,
        params: &'a [RelParam],
    ) -> Pin<Box<dyn Future<Output = Result<usize, wxlike_relations::RelError>> + Send + 'a>> {
        Box::pin(async move {
            let bound: Vec<QrParam> = params.iter().map(rel_param).collect();
            <StorageSqlExec as QrExec>::exec(&StorageSqlExec(self.0), sql, &bound)
                .await
                .map_err(rel_err)
        })
    }

    fn query<'a>(
        &'a self,
        sql: &'a str,
        params: &'a [RelParam],
        kinds: &'a [RelKind],
    ) -> Pin<
        Box<
            dyn Future<Output = Result<Option<Vec<RelValue>>, wxlike_relations::RelError>>
                + Send
                + 'a,
        >,
    > {
        Box::pin(async move {
            let bound: Vec<QrParam> = params.iter().map(rel_param).collect();
            let kinds: Vec<QrKind> = kinds.iter().map(rel_kind).collect();
            let rows =
                <StorageSqlExec as QrExec>::query(&StorageSqlExec(self.0), sql, &bound, &kinds)
                    .await
                    .map_err(rel_err)?;
            Ok(rows.map(|row| row.into_iter().map(rel_value).collect()))
        })
    }

    fn query_many<'a>(
        &'a self,
        sql: &'a str,
        params: &'a [RelParam],
        kinds: &'a [RelKind],
    ) -> Pin<
        Box<
            dyn Future<Output = Result<Vec<Vec<RelValue>>, wxlike_relations::RelError>> + Send + 'a,
        >,
    > {
        Box::pin(async move {
            let bound: Vec<QrParam> = params.iter().map(rel_param).collect();
            let kinds: Vec<QrKind> = kinds.iter().map(rel_kind).collect();
            let rows = <StorageSqlExec as QrExec>::query_many(
                &StorageSqlExec(self.0),
                sql,
                &bound,
                &kinds,
            )
            .await
            .map_err(rel_err)?;
            Ok(rows
                .into_iter()
                .map(|row| row.into_iter().map(rel_value).collect())
                .collect())
        })
    }

    fn insert_returning<'a>(
        &'a self,
        sql: &'a str,
        params: &'a [RelParam],
        returning_col: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<i64, wxlike_relations::RelError>> + Send + 'a>> {
        Box::pin(async move {
            let bound: Vec<QrParam> = params.iter().map(rel_param).collect();
            <StorageSqlExec as QrExec>::insert_returning(
                &StorageSqlExec(self.0),
                sql,
                &bound,
                returning_col,
            )
            .await
            .map_err(rel_err)
        })
    }
}

#[cfg(test)]
mod null_param_tests {
    //! 纯映射单测：feature 端口的带类型 NULL 必须原样落到平台 [`Param`]，
    //! 防止 PG 侧把文本列 NULL 误绑成 INT8（#635 P0-1 回归）。

    use super::{param, rel_param};
    use crate::storage::port::Param;
    use wxlike_identity::qr_login::QrParam;
    use wxlike_relations::exec::RelParam;

    #[tokio::test]
    async fn qr_null_keeps_text_and_int_types() {
        assert!(matches!(param(&QrParam::NullText), Param::NullText));
        assert!(matches!(param(&QrParam::NullInt), Param::NullInt));
    }

    #[tokio::test]
    async fn rel_null_keeps_text_and_int_types() {
        assert!(matches!(rel_param(&RelParam::NullText), QrParam::NullText));
        assert!(matches!(rel_param(&RelParam::NullInt), QrParam::NullInt));
    }
}

#[cfg(test)]
mod error_mapping_tests {
    //! #652 MEDIUM 8：跨端口错误必须保留可判别变体，不能一律压成 Storage 字符串。
    //! SQLite 必跑；PG 侧的 23505 分类由 `port::pg_error` 单测/PG harness 覆盖。

    use super::{db_err, rel_err, StorageSqlExec};
    use crate::error::PlatformError;
    use crate::storage::StorageProfile;
    use crate::Db;
    use wxlike_identity::qr_login::QrExec;
    use wxlike_identity::IdError;
    use wxlike_relations::RelError;

    #[tokio::test]
    async fn db_err_preserves_client_and_conflict_semantics() {
        assert!(matches!(
            db_err(PlatformError::NotFound),
            IdError::NotFound(_)
        ));
        assert!(matches!(
            db_err(PlatformError::Conflict("dup".into())),
            IdError::Conflict(_)
        ));
        assert!(matches!(
            db_err(PlatformError::Forbidden),
            IdError::Forbidden(_)
        ));
        assert!(matches!(
            db_err(PlatformError::BadInput("bad")),
            IdError::BadInput("bad")
        ));
        assert!(matches!(
            db_err(PlatformError::Unauthorized),
            IdError::Unauthorized(_)
        ));
        assert!(matches!(
            db_err(PlatformError::Blocked("wallet not empty")),
            IdError::Conflict(_)
        ));
        match db_err(PlatformError::RateLimited {
            retry_after_ms: 1234,
        }) {
            IdError::RateLimited { retry_after_ms } => assert_eq!(retry_after_ms, 1234),
            other => panic!("expected RateLimited, got {other:?}"),
        }
        // 超大 u64 不得 `as i64` 回绕成负数，必须饱和到 i64::MAX。
        match db_err(PlatformError::RateLimited {
            retry_after_ms: u64::MAX,
        }) {
            IdError::RateLimited { retry_after_ms } => assert_eq!(retry_after_ms, i64::MAX),
            other => panic!("expected RateLimited, got {other:?}"),
        }
        // 无对应变体的 5xx/外部错误落 Storage 兜底，文本不丢。
        assert!(matches!(
            db_err(PlatformError::Storage("pg down".into())),
            IdError::Storage(_)
        ));
        assert!(matches!(
            db_err(PlatformError::Internal("boom".into())),
            IdError::Storage(_)
        ));
        let json_err = serde_json::from_str::<u8>("not json").unwrap_err();
        assert!(matches!(
            db_err(PlatformError::Codec(json_err)),
            IdError::Json(_)
        ));
    }

    #[tokio::test]
    async fn db_err_round_trips_to_platform_status_variants() {
        // 经 `From<IdError> for PlatformError` 回来后，404/409/403/422/429 不能变成 500。
        assert!(matches!(
            PlatformError::from(db_err(PlatformError::NotFound)),
            PlatformError::NotFound
        ));
        assert!(matches!(
            PlatformError::from(db_err(PlatformError::Conflict("x".into()))),
            PlatformError::Conflict(_)
        ));
        assert!(matches!(
            PlatformError::from(db_err(PlatformError::Forbidden)),
            PlatformError::Forbidden
        ));
        assert!(matches!(
            PlatformError::from(db_err(PlatformError::BadInput("z"))),
            PlatformError::BadInput("z")
        ));
        assert!(matches!(
            PlatformError::from(db_err(PlatformError::RateLimited { retry_after_ms: 7 })),
            PlatformError::RateLimited { .. }
        ));
    }

    #[tokio::test]
    async fn rel_err_preserves_relation_semantics() {
        assert!(matches!(
            rel_err(IdError::NotFound("n")),
            RelError::NotFound("n")
        ));
        assert!(matches!(
            rel_err(IdError::Conflict("c")),
            RelError::Conflict("c")
        ));
        assert!(matches!(
            rel_err(IdError::BadInput("b")),
            RelError::BadInput("b")
        ));
        assert!(matches!(
            rel_err(IdError::Forbidden("f")),
            RelError::Forbidden("f")
        ));
        assert!(matches!(
            rel_err(IdError::Corrupt("x")),
            RelError::Corrupt("x")
        ));
        assert!(matches!(
            rel_err(IdError::Storage("s".into())),
            RelError::Storage(_)
        ));
        // RelError 无 401/429/过期变体：访问类拒绝归 Forbidden，不落成 500。
        assert!(matches!(
            rel_err(IdError::Unauthorized("u")),
            RelError::Forbidden("u")
        ));
        assert!(matches!(rel_err(IdError::Expired), RelError::Forbidden(_)));
        assert!(matches!(
            rel_err(IdError::RateLimited { retry_after_ms: 1 }),
            RelError::Forbidden(_)
        ));
    }

    #[tokio::test]
    async fn rel_err_round_trips_to_platform_status_variants() {
        assert!(matches!(
            PlatformError::from(rel_err(IdError::NotFound("n"))),
            PlatformError::NotFound
        ));
        assert!(matches!(
            PlatformError::from(rel_err(IdError::Conflict("c"))),
            PlatformError::Conflict(_)
        ));
        assert!(matches!(
            PlatformError::from(rel_err(IdError::Forbidden("f"))),
            PlatformError::Forbidden
        ));
    }

    #[tokio::test]
    async fn db_err_passes_sqlite_failure_through_as_db() {
        // 真实坏 SQL 经 StorageConnection → PlatformError::Sqlite → IdError::Db，
        // 证明底层 rusqlite 错误没有被压成 Storage 字符串。
        let db = Db::open_profile(StorageProfile::Sqlite { path: None }, None).expect("sqlite db");
        let conn = db.acquire();
        let exec = StorageSqlExec(&conn);
        let err = exec
            .exec("SELECT * FROM no_such_table_xyz", &[])
            .await
            .expect_err("bad sql must error");
        assert!(matches!(err, IdError::Db(_)), "got {err:?}");
    }
}

#[cfg(test)]
mod pg_identity_tests {
    //! 真实 PostgreSQL 身份仓储往返：经 [`super::StorageSqlExec`] 走 storage 端口，
    //! 验证 identity 域 `*_with` SQL 在 PG 方言下可执行（占位符/RETURNING/ON CONFLICT）。
    //! 无 `WXLIKE_TEST_PG_URL` 时普通 return（不使用 `#[ignore]`）；pg-integration job
    //! 要求至少一个 `postgres_` 测试真正连库执行（见 ci/jobs/build/pg_platform_tests.sh）。

    use super::StorageSqlExec;
    use crate::storage::{PostgresPool, StorageConnection};
    use wxlike_identity::device::{self, Registration};
    use wxlike_identity::refresh;
    use wxlike_identity::session;
    use wxlike_identity::Audience;

    const USER: &str = "pgid-identity-user";
    const DEVICE: &str = "pgid-device-1";
    const SID: &str = "pgid-sid-1";
    const NOW: i64 = 1_700_000_000_000;

    async fn cleanup(pool: &PostgresPool) {
        let mut conn = pool.pool().acquire().await.expect("pg acquire");
        for sql in [
            "DELETE FROM identity_refresh WHERE user_id = $1",
            "DELETE FROM identity_device WHERE user_id = $1",
            "DELETE FROM identity_token_serial WHERE id = 1",
            "DELETE FROM identity_user WHERE user_id = $1",
        ] {
            sqlx::query(sql)
                .bind(USER)
                .execute(&mut *conn)
                .await
                .expect("cleanup");
        }
    }

    #[tokio::test]
    async fn postgres_identity_device_refresh_and_serial_roundtrip() {
        let Ok(url) = std::env::var("WXLIKE_TEST_PG_URL") else {
            return;
        };
        let pg = std::sync::Arc::new(PostgresPool::open(&url).expect("postgres pool"));
        cleanup(&pg).await;

        let mut conn = pg.pool().acquire().await.expect("pg acquire");
        sqlx::query(
            "INSERT INTO identity_user(user_id, name, pw_hash, created_at) \
             VALUES($1, $2, $3, $4)",
        )
        .bind(USER)
        .bind("pgid-identity")
        .bind("phc")
        .bind(NOW)
        .execute(&mut *conn)
        .await
        .expect("seed identity_user");
        drop(conn);

        let conn = StorageConnection::Postgres(std::sync::Arc::clone(&pg));
        let exec = StorageSqlExec(&conn);

        // 1) 设备注册（identity_device INSERT + SELECT 往返）。
        let reg = Registration {
            platform: "desktop".to_string(),
            label: "pg-local".to_string(),
            os_version: "15".to_string(),
            app_version: "2.0.0".to_string(),
            identity_key: "pgid-key-1".to_string(),
        };
        let device = device::register_with(&exec, USER, DEVICE, &reg, NOW)
            .await
            .expect("register device on postgres");
        assert_eq!(device.user_id, USER);
        assert_eq!(device.device_id, DEVICE);
        assert_eq!(device.platform, "desktop");

        // 2) 刷新令牌签发 + 按摘要读回（identity_refresh INSERT/SELECT）。
        let raw = refresh::issue_with(&exec, USER, SID, DEVICE, Audience::User, 0, NOW)
            .await
            .expect("issue refresh on postgres");
        assert!(!raw.is_empty());
        let chain = refresh::find_with(&exec, &raw)
            .await
            .expect("find refresh")
            .expect("refresh row exists");
        assert_eq!(chain.user_id, USER);
        assert_eq!(chain.sid, SID);
        assert_eq!(chain.device_id, DEVICE);
        assert_eq!(chain.generation, 1);
        assert_eq!(chain.audience, Audience::User);

        // 3) 全局令牌序列号轮转（identity_token_serial UPSERT ... RETURNING serial）。
        let serial1 = session::rotate_serial_with(&exec, NOW)
            .await
            .expect("rotate serial 1");
        let serial2 = session::rotate_serial_with(&exec, NOW + 1)
            .await
            .expect("rotate serial 2");
        assert_eq!(serial1, 1);
        assert_eq!(serial2, 2);

        cleanup(&pg).await;
    }

    #[tokio::test]
    async fn postgres_throttle_upsert_returning_and_overflow_saturation() {
        // #652 HIGH 7：throttle 单条 UPSERT ... RETURNING 在 PG 上可执行，
        // 且 now + block_ms 接近 i64 上限时饱和不回绕。
        let Ok(url) = std::env::var("WXLIKE_TEST_PG_URL") else {
            return;
        };
        let pg = std::sync::Arc::new(PostgresPool::open(&url).expect("postgres pool"));
        const BUCKET: &str = "pgid-throttle-bucket";
        let mut conn = pg.pool().acquire().await.expect("pg acquire");
        sqlx::query("DELETE FROM identity_throttle WHERE bucket = $1")
            .bind(BUCKET)
            .execute(&mut *conn)
            .await
            .expect("cleanup identity_throttle");
        drop(conn);

        let conn = StorageConnection::Postgres(std::sync::Arc::clone(&pg));
        let exec = StorageSqlExec(&conn);
        let limit = wxlike_identity::throttle::Limit {
            max_attempts: 1,
            window_ms: 1_000,
            block_ms: i64::MAX,
        };
        let now = i64::MAX - 100;
        let status = wxlike_identity::throttle::record_failure_with(&exec, BUCKET, limit, now)
            .await
            .expect("pg upsert ... returning");
        assert_eq!(status.attempts, 1);
        assert_eq!(status.blocked_until, i64::MAX, "PG 饱和封禁时间");
    }
}
