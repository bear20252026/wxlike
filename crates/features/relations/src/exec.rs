//! 关系域的存储执行端口：只提供治理需要的三种动作。
//!
//! 与 identity 的 `SqlExec` 分开定义，是为了不让 relations 依赖 identity；
//! 两边形状一致（参数/列类型/值），平台适配器分别实现即可。
//!
//! 端口为**原生 async**：PG 后端由平台适配器在 `sqlx::PgPool` 上 `.await`；
//! SQLite 后端把 rusqlite 调用放进适配器内部的 `spawn_blocking` 边界。本 crate
//! 自带的 [`Connection`] 适配器仅用于域内 SQLite 直连测试，同步调用在 async
//! 方法体内就地返回 ready future，不跨 `.await` 持有连接。

use async_trait::async_trait;
use rusqlite::Connection;

use crate::{RelError, Result};

/// SQL 参数。
#[derive(Clone, Debug)]
pub enum RelParam {
    Text(String),
    Int(i64),
    /// 文本列的显式 NULL（PG 下绑定为 `TEXT` 类型空值，避免无类型 NULL
    /// 进入 `COALESCE` 时被推断成 `INT8` 而报类型不匹配）。
    NullText,
    /// 整数列的显式 NULL（`group_meta` 的冻结/解散时间）。
    NullInt,
}

impl From<RelParam> for rusqlite::types::Value {
    fn from(p: RelParam) -> Self {
        match p {
            RelParam::Text(v) => Self::Text(v),
            RelParam::Int(v) => Self::Integer(v),
            RelParam::NullText | RelParam::NullInt => Self::Null,
        }
    }
}

/// 期望的列类型。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelKind {
    Text,
    Int,
    OptText,
    OptInt,
}

/// 从端口读回的值。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RelValue {
    Text(String),
    Int(i64),
    Null,
}

impl RelValue {
    pub fn into_text(self) -> Result<String> {
        match self {
            Self::Text(v) => Ok(v),
            _ => Err(RelError::Corrupt("relations row type")),
        }
    }

    pub fn into_int(self) -> Result<i64> {
        match self {
            Self::Int(v) => Ok(v),
            _ => Err(RelError::Corrupt("relations row type")),
        }
    }

    pub fn opt_text(self) -> Result<Option<String>> {
        match self {
            Self::Text(v) => Ok(Some(v)),
            Self::Null => Ok(None),
            Self::Int(_) => Err(RelError::Corrupt("relations row type")),
        }
    }

    pub fn opt_int(self) -> Result<Option<i64>> {
        match self {
            Self::Int(v) => Ok(Some(v)),
            Self::Null => Ok(None),
            Self::Text(_) => Err(RelError::Corrupt("relations row type")),
        }
    }
}

/// 异步 SQL 端口：关系治理的全部 SQL 都走这里。
///
/// 不设 `Send + Sync` 超界：域内 SQLite 直连测试适配器持有 `&Connection`，
/// 而 rusqlite `Connection` 不是 `Sync`；平台生产适配器按需自身满足跨线程语义。
#[async_trait(?Send)]
pub trait RelExec {
    async fn exec(&self, sql: &str, params: &[RelParam]) -> Result<usize>;
    async fn query(
        &self,
        sql: &str,
        params: &[RelParam],
        kinds: &[RelKind],
    ) -> Result<Option<Vec<RelValue>>>;
    async fn query_many(
        &self,
        sql: &str,
        params: &[RelParam],
        kinds: &[RelKind],
    ) -> Result<Vec<Vec<RelValue>>>;
    /// INSERT 一行并返回自增 id（审计 seq）。`returning_col` 为该表自增主键列名，
    /// 由调用方显式给出，PG 适配器据此补 `RETURNING`（#635 P2）。
    async fn insert_returning(
        &self,
        sql: &str,
        params: &[RelParam],
        returning_col: &str,
    ) -> Result<i64>;
}

#[async_trait(?Send)]
impl RelExec for Connection {
    async fn exec(&self, sql: &str, params: &[RelParam]) -> Result<usize> {
        let values: Vec<rusqlite::types::Value> = params.iter().cloned().map(Into::into).collect();
        Ok(Connection::execute(
            self,
            sql,
            rusqlite::params_from_iter(values.iter()),
        )?)
    }

    async fn query(
        &self,
        sql: &str,
        params: &[RelParam],
        kinds: &[RelKind],
    ) -> Result<Option<Vec<RelValue>>> {
        let values: Vec<rusqlite::types::Value> = params.iter().cloned().map(Into::into).collect();
        let mut stmt = self.prepare(sql)?;
        let mut rows = stmt.query(rusqlite::params_from_iter(values.iter()))?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        Ok(Some(read_row(row, kinds)?))
    }

    async fn query_many(
        &self,
        sql: &str,
        params: &[RelParam],
        kinds: &[RelKind],
    ) -> Result<Vec<Vec<RelValue>>> {
        let values: Vec<rusqlite::types::Value> = params.iter().cloned().map(Into::into).collect();
        let mut stmt = self.prepare(sql)?;
        let mut rows = stmt.query(rusqlite::params_from_iter(values.iter()))?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(read_row(row, kinds)?);
        }
        Ok(out)
    }

    async fn insert_returning(
        &self,
        sql: &str,
        params: &[RelParam],
        _returning_col: &str,
    ) -> Result<i64> {
        self.exec(sql, params).await?;
        Ok(self.last_insert_rowid())
    }
}

fn read_row(row: &rusqlite::Row<'_>, kinds: &[RelKind]) -> Result<Vec<RelValue>> {
    let mut out = Vec::with_capacity(kinds.len());
    for (i, kind) in kinds.iter().enumerate() {
        let raw: rusqlite::types::Value = row.get(i)?;
        let value = match raw {
            rusqlite::types::Value::Text(v) => RelValue::Text(v),
            rusqlite::types::Value::Integer(v) => RelValue::Int(v),
            rusqlite::types::Value::Null => RelValue::Null,
            _ => return Err(RelError::Corrupt("relations row type")),
        };
        match (kind, &value) {
            (RelKind::Text, RelValue::Text(_))
            | (RelKind::Int, RelValue::Int(_))
            | (RelKind::OptText, RelValue::Text(_) | RelValue::Null)
            | (RelKind::OptInt, RelValue::Int(_) | RelValue::Null)
            | (RelKind::Text | RelKind::Int, RelValue::Null) => {}
            _ => return Err(RelError::Corrupt("relations row type")),
        }
        out.push(value);
    }
    Ok(out)
}
