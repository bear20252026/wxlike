//! `wxlike_identity::sqlport::SqlExec` 的平台实现：把 `StorageConnection` 适配成
//! 文本/整数参数 + 按列类型取一行的最小执行面。
//!
//! 只做参数与行的翻译，不含 SQL；SQL 与状态机留在各自域里。

use crate::error::PlatformError;
use crate::storage::port::{Param, Params};
use crate::storage::{StorageConnection, StorageDialect, StorageRow};
use wxlike_identity::qr_login::{QrExec, QrKind, QrParam, QrValue};
use wxlike_relations::exec::{RelExec, RelKind, RelParam, RelValue};

pub(crate) struct StorageSqlExec<'a, 'b>(pub(crate) &'b StorageConnection<'a>);

fn param(p: &QrParam) -> Param {
    match p {
        QrParam::Text(v) => Param::Text(v.clone()),
        QrParam::Int(v) => Param::Int(*v),
        QrParam::NullText => Param::NullText,
        QrParam::NullInt => Param::NullInt,
    }
}

fn db_err(e: PlatformError) -> wxlike_identity::IdError {
    wxlike_identity::IdError::Storage(e.to_string())
}

fn opt_text(r: &StorageRow<'_>, i: usize) -> Result<QrValue, PlatformError> {
    match r.get::<_, Option<String>>(i)? {
        Some(v) => Ok(QrValue::Text(v)),
        None => Ok(QrValue::Null),
    }
}

fn opt_int(r: &StorageRow<'_>, i: usize) -> Result<QrValue, PlatformError> {
    match r.get::<_, Option<i64>>(i)? {
        Some(v) => Ok(QrValue::Int(v)),
        None => Ok(QrValue::Null),
    }
}

fn cell(r: &StorageRow<'_>, i: usize, kind: &QrKind) -> Result<QrValue, PlatformError> {
    match kind {
        QrKind::Text => Ok(QrValue::Text(r.get::<_, String>(i)?)),
        QrKind::Int => Ok(QrValue::Int(r.get::<_, i64>(i)?)),
        QrKind::OptText => opt_text(r, i),
        QrKind::OptInt => opt_int(r, i),
    }
}

impl QrExec for StorageSqlExec<'_, '_> {
    fn exec(&self, sql: &str, params: &[QrParam]) -> Result<usize, wxlike_identity::IdError> {
        let bound = Params::new(params.iter().map(param).collect());
        self.0.execute(sql, bound).map_err(db_err)
    }

    fn query(
        &self,
        sql: &str,
        params: &[QrParam],
        kinds: &[QrKind],
    ) -> Result<Option<Vec<QrValue>>, wxlike_identity::IdError> {
        let bound = Params::new(params.iter().map(param).collect());
        let row = self.0.query_row(sql, bound, |r: &StorageRow<'_>| {
            let mut out = Vec::with_capacity(kinds.len());
            for (i, kind) in kinds.iter().enumerate() {
                out.push(cell(r, i, kind)?);
            }
            Ok(out)
        });
        match row {
            Ok(values) => Ok(Some(values)),
            Err(PlatformError::NotFound) => Ok(None),
            Err(e) => Err(db_err(e)),
        }
    }

    fn query_many(
        &self,
        sql: &str,
        params: &[QrParam],
        kinds: &[QrKind],
    ) -> Result<Vec<Vec<QrValue>>, wxlike_identity::IdError> {
        let bound = Params::new(params.iter().map(param).collect());
        let stmt = self.0.prepare(sql).map_err(db_err)?;
        let rows = stmt.query_map(bound, |r: &StorageRow<'_>| {
            let mut out = Vec::with_capacity(kinds.len());
            for (i, kind) in kinds.iter().enumerate() {
                out.push(cell(r, i, kind)?);
            }
            Ok(out)
        });
        let mut out = Vec::new();
        for row in rows.map_err(db_err)? {
            out.push(row.map_err(db_err)?);
        }
        Ok(out)
    }

    fn insert_returning(
        &self,
        sql: &str,
        params: &[QrParam],
        returning_col: &str,
    ) -> Result<i64, wxlike_identity::IdError> {
        match self.0.dialect() {
            StorageDialect::Sqlite => {
                <Self as QrExec>::exec(self, sql, params)?;
                let value = <Self as QrExec>::query(
                    self,
                    "SELECT last_insert_rowid()",
                    &[],
                    &[QrKind::Int],
                )?
                .and_then(|mut row| row.pop())
                .ok_or_else(|| wxlike_identity::IdError::Corrupt("insert id missing"))?;
                match value {
                    QrValue::Int(v) => Ok(v),
                    _ => Err(wxlike_identity::IdError::Corrupt("insert id type")),
                }
            }
            StorageDialect::Postgres => {
                // 列名由调用方按目标表主键显式给出（当前均为 `seq`），不再硬编码。
                let sql = format!("{sql} RETURNING {returning_col}");
                let value = <Self as QrExec>::query(self, &sql, params, &[QrKind::Int])?
                    .and_then(|mut row| row.pop())
                    .ok_or_else(|| wxlike_identity::IdError::Corrupt("insert id missing"))?;
                match value {
                    QrValue::Int(v) => Ok(v),
                    _ => Err(wxlike_identity::IdError::Corrupt("insert id type")),
                }
            }
        }
    }

    fn table_exists(&self, name: &str) -> Result<bool, wxlike_identity::IdError> {
        match self.0.dialect() {
            StorageDialect::Sqlite => {
                let value = <Self as QrExec>::query(
                    self,
                    "SELECT COUNT(*) FROM sqlite_master \
                     WHERE type IN ('table', 'view') AND name = ?1",
                    &[QrParam::Text(name.to_string())],
                    &[QrKind::Int],
                )?
                .and_then(|mut row| row.pop())
                .ok_or_else(|| wxlike_identity::IdError::Corrupt("table probe missing"))?;
                match value {
                    QrValue::Int(v) => Ok(v > 0),
                    _ => Err(wxlike_identity::IdError::Corrupt("table probe type")),
                }
            }
            StorageDialect::Postgres => {
                // 限定 current_schema()，避免同名表在其它 schema 下被误判存在（#635 P2）。
                let value = <Self as QrExec>::query(
                    self,
                    "SELECT COUNT(*) FROM information_schema.tables \
                     WHERE table_schema = current_schema() AND table_name = ?1",
                    &[QrParam::Text(name.to_string())],
                    &[QrKind::Int],
                )?
                .and_then(|mut row| row.pop())
                .ok_or_else(|| wxlike_identity::IdError::Corrupt("table probe missing"))?;
                match value {
                    QrValue::Int(v) => Ok(v > 0),
                    _ => Err(wxlike_identity::IdError::Corrupt("table probe type")),
                }
            }
        }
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

fn rel_err(e: wxlike_identity::IdError) -> wxlike_relations::RelError {
    wxlike_relations::RelError::Storage(e.to_string())
}

fn rel_value(v: QrValue) -> RelValue {
    match v {
        QrValue::Text(v) => RelValue::Text(v),
        QrValue::Int(v) => RelValue::Int(v),
        QrValue::Null => RelValue::Null,
    }
}

impl RelExec for StorageSqlExec<'_, '_> {
    fn exec(&self, sql: &str, params: &[RelParam]) -> Result<usize, wxlike_relations::RelError> {
        let bound: Vec<QrParam> = params.iter().map(rel_param).collect();
        <Self as QrExec>::exec(self, sql, &bound).map_err(rel_err)
    }

    fn query(
        &self,
        sql: &str,
        params: &[RelParam],
        kinds: &[RelKind],
    ) -> Result<Option<Vec<RelValue>>, wxlike_relations::RelError> {
        let bound: Vec<QrParam> = params.iter().map(rel_param).collect();
        let kinds: Vec<QrKind> = kinds.iter().map(rel_kind).collect();
        let rows = <Self as QrExec>::query(self, sql, &bound, &kinds).map_err(rel_err)?;
        Ok(rows.map(|row| row.into_iter().map(rel_value).collect()))
    }

    fn query_many(
        &self,
        sql: &str,
        params: &[RelParam],
        kinds: &[RelKind],
    ) -> Result<Vec<Vec<RelValue>>, wxlike_relations::RelError> {
        let bound: Vec<QrParam> = params.iter().map(rel_param).collect();
        let kinds: Vec<QrKind> = kinds.iter().map(rel_kind).collect();
        let rows = <Self as QrExec>::query_many(self, sql, &bound, &kinds).map_err(rel_err)?;
        Ok(rows
            .into_iter()
            .map(|row| row.into_iter().map(rel_value).collect())
            .collect())
    }

    fn insert_returning(
        &self,
        sql: &str,
        params: &[RelParam],
        returning_col: &str,
    ) -> Result<i64, wxlike_relations::RelError> {
        let bound: Vec<QrParam> = params.iter().map(rel_param).collect();
        <Self as QrExec>::insert_returning(self, sql, &bound, returning_col).map_err(rel_err)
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

    #[test]
    fn qr_null_keeps_text_and_int_types() {
        assert!(matches!(param(&QrParam::NullText), Param::NullText));
        assert!(matches!(param(&QrParam::NullInt), Param::NullInt));
    }

    #[test]
    fn rel_null_keeps_text_and_int_types() {
        assert!(matches!(rel_param(&RelParam::NullText), QrParam::NullText));
        assert!(matches!(rel_param(&RelParam::NullInt), QrParam::NullInt));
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

    #[test]
    fn postgres_identity_device_refresh_and_serial_roundtrip() {
        let Ok(url) = std::env::var("WXLIKE_TEST_PG_URL") else {
            return;
        };
        let pg = PostgresPool::open(&url).expect("postgres pool");

        let cleanup = || {
            pg.block_on(
                sqlx::query("DELETE FROM identity_refresh WHERE user_id = $1")
                    .bind(USER)
                    .execute(pg.pool()),
            )
            .expect("cleanup identity_refresh");
            pg.block_on(
                sqlx::query("DELETE FROM identity_device WHERE user_id = $1")
                    .bind(USER)
                    .execute(pg.pool()),
            )
            .expect("cleanup identity_device");
            pg.block_on(
                sqlx::query("DELETE FROM identity_token_serial WHERE id = 1").execute(pg.pool()),
            )
            .expect("cleanup identity_token_serial");
            pg.block_on(
                sqlx::query("DELETE FROM identity_user WHERE user_id = $1")
                    .bind(USER)
                    .execute(pg.pool()),
            )
            .expect("cleanup identity_user");
        };
        cleanup();

        // identity_refresh 外键指向 identity_user，先种账户根行。
        pg.block_on(
            sqlx::query(
                "INSERT INTO identity_user(user_id, name, pw_hash, created_at) \
                 VALUES($1, $2, $3, $4)",
            )
            .bind(USER)
            .bind("pgid-identity")
            .bind("phc")
            .bind(NOW)
            .execute(pg.pool()),
        )
        .expect("seed identity_user");

        let conn = StorageConnection::Postgres(&pg);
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
            .expect("register device on postgres");
        assert_eq!(device.user_id, USER);
        assert_eq!(device.device_id, DEVICE);
        assert_eq!(device.platform, "desktop");

        // 2) 刷新令牌签发 + 按摘要读回（identity_refresh INSERT/SELECT）。
        let raw = refresh::issue_with(&exec, USER, SID, DEVICE, Audience::User, 0, NOW)
            .expect("issue refresh on postgres");
        assert!(!raw.is_empty());
        let chain = refresh::find_with(&exec, &raw)
            .expect("find refresh")
            .expect("refresh row exists");
        assert_eq!(chain.user_id, USER);
        assert_eq!(chain.sid, SID);
        assert_eq!(chain.device_id, DEVICE);
        assert_eq!(chain.generation, 1);
        assert_eq!(chain.audience, Audience::User);

        // 3) 全局令牌序列号轮转（identity_token_serial UPSERT ... RETURNING serial）。
        let serial1 = session::rotate_serial_with(&exec, NOW).expect("rotate serial 1");
        let serial2 = session::rotate_serial_with(&exec, NOW + 1).expect("rotate serial 2");
        assert_eq!(serial1, 1);
        assert_eq!(serial2, 2);

        cleanup();
    }
}
