//! **仓储层**（`media`）：只干 SQL。可见性 `pub(in crate::domain)`——
//! handler 层在编译期看不到这里，绕不过去。

use crate::error::Result;
use crate::storage::{params, OptionalExt as _, StorageConnection, StorageDialect};

/// 内容寻址媒体行写入所需的全部字段。
pub(in crate::domain) struct MediaInsertInput<'a> {
    pub dialect: StorageDialect,
    pub id: &'a str,
    pub size: i64,
    pub content_type: &'a str,
    pub uploader: &'a str,
    pub conv_id: &'a str,
    pub public: bool,
    pub has_thumb: bool,
    pub now: i64,
}

/// 内容寻址行的幂等写入。SQLite 用 `ON CONFLICT` 保留首次归属；PostgreSQL
/// 兼容视图没有唯一约束，由 `media_insert_trg` 在 `media_object` 上做 upsert。
pub(in crate::domain) fn insert(
    conn: &StorageConnection<'_>,
    input: &MediaInsertInput<'_>,
) -> Result<()> {
    let MediaInsertInput {
        dialect,
        id,
        size,
        content_type,
        uploader,
        conv_id,
        public,
        has_thumb,
        now,
    } = *input;
    let sql = match dialect {
        StorageDialect::Sqlite => {
            // 注意：SQL 里不能塞 `--` 行注释。若把 `--` 注释与后续赋值放在同一个
            // SQL 字符串里，第一个 `--` 会把其后全部 SQL 注释掉，`SET size = ... ,`
            // 以尾逗号结束，SQLite prepare 报 "incomplete input"（extended_code=1），
            // 上传接口统一 500。语义说明写在 Rust 注释里，SQL 保持单条可读串。
            //
            // upsert 语义（ACL 同语句校验）：
            // - `public` 只允许**同一属主**重复上传时提升（头像闭环）；后上传的他人
            //   不能借 `MAX(media.public, excluded.public)` 把别人的私密对象改成公开。
            // - `conv_id` 保留第一次归属、空归属补上（内容寻址下归属是引用关系而非
            //   字节属性），后上传者不能把既有对象挂到自己的另一个会话/群。
            // 属主判定在 SQL 内完成；会话/群成员资格由上层 handler 授权后才会走到这里。
            "INSERT INTO media(id, size, content_type, uploader, conv_id, public, has_thumb, created_at) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) ON CONFLICT(id) DO UPDATE SET size = excluded.size, public = CASE WHEN media.uploader = excluded.uploader THEN MAX(media.public, excluded.public) ELSE media.public END, conv_id = CASE WHEN media.conv_id = '' THEN excluded.conv_id ELSE media.conv_id END"
        }
        StorageDialect::Postgres => {
            "INSERT INTO media(id, size, content_type, uploader, conv_id, public, has_thumb, created_at) VALUES($1, $2, $3, $4, $5, $6, $7, $8)"
        }
    };
    conn.execute(
        sql,
        params![
            id,
            size,
            content_type,
            uploader,
            conv_id,
            public as i64,
            has_thumb as i64,
            now
        ],
    )?;
    Ok(())
}

pub(in crate::domain) fn owner(
    conn: &StorageConnection<'_>,
    media_id: &str,
) -> Result<Option<(String, String, bool)>> {
    conn.query_row(
        "SELECT uploader, conv_id, public FROM media WHERE id = ?1",
        params![media_id],
        |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)? != 0,
            ))
        },
    )
    .optional()
}

pub(in crate::domain) fn meta(
    conn: &StorageConnection<'_>,
    media_id: &str,
) -> Result<Option<(u64, String, bool)>> {
    conn.query_row(
        "SELECT size, content_type, has_thumb FROM media WHERE id = ?1",
        params![media_id],
        |r| {
            Ok((
                r.get::<_, i64>(0)? as u64,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)? != 0,
            ))
        },
    )
    .optional()
}

/// 置公开/私有（头像闭环：本人把图片设为头像时置 public，好友才能下载）。
/// SQLite 直接更新 `media` 表；PG 侧 `media` 是兼容视图，若部署了
/// INSTEAD OF UPDATE 触发器则同样生效，否则需在 PG 迁移补触发器（见报告）。
pub(in crate::domain) fn set_public(
    conn: &StorageConnection<'_>,
    media_id: &str,
    public: bool,
) -> Result<usize> {
    conn.execute(
        "UPDATE media SET public = ?1 WHERE id = ?2",
        params![public as i64, media_id],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    fn mem_db() -> Connection {
        let db = Connection::open_in_memory().expect("in-memory sqlite");
        db.execute_batch(
            "CREATE TABLE media (
                id TEXT PRIMARY KEY,
                size INTEGER NOT NULL,
                content_type TEXT NOT NULL DEFAULT 'application/octet-stream',
                uploader TEXT NOT NULL DEFAULT '',
                conv_id TEXT NOT NULL DEFAULT '',
                public INTEGER NOT NULL DEFAULT 0,
                has_thumb INTEGER NOT NULL DEFAULT 0,
                created_at INTEGER NOT NULL
            );",
        )
        .expect("create media table");
        db
    }

    fn input<'a>(
        dialect: StorageDialect,
        id: &'a str,
        uploader: &'a str,
        conv_id: &'a str,
        public: bool,
    ) -> MediaInsertInput<'a> {
        MediaInsertInput {
            dialect,
            id,
            size: 128,
            content_type: "application/octet-stream",
            uploader,
            conv_id,
            public,
            has_thumb: false,
            now: 1_700_000_000_000,
        }
    }

    /// 后上传的他人不能把首个上传者的私密对象提升为公开，也不能把它挂到自己的
    /// 另一个会话/群（SQLite `ON CONFLICT` 同语句属主校验）。
    #[test]
    fn foreign_uploader_cannot_raise_public_or_rewrite_conv() {
        let db = mem_db();
        let conn = StorageConnection::sqlite_borrow(&db);

        insert(
            &conn,
            &input(StorageDialect::Sqlite, "h1", "u1", "conv-c1", false),
        )
        .expect("u1 first insert");
        // u2 上传同一内容寻址 id，声明公开并挂到他的群 conv-c2。
        insert(
            &conn,
            &input(StorageDialect::Sqlite, "h1", "u2", "conv-c2", true),
        )
        .expect("u2 conflicting insert");

        let (uploader, conv_id, public) = owner(&conn, "h1").expect("query").expect("row exists");
        assert_eq!(uploader, "u1", "对象属主不得被后上传者改写");
        assert_eq!(conv_id, "conv-c1", "首个会话归属不得被他群覆盖");
        assert!(!public, "他人不得把 u1 的私密对象提升为公开");
    }

    /// 同一属主重复上传时可以提升公开（头像闭环），并补上首次为空的 conv_id。
    #[test]
    fn owner_can_raise_public_and_fill_empty_conv() {
        let db = mem_db();
        let conn = StorageConnection::sqlite_borrow(&db);

        insert(&conn, &input(StorageDialect::Sqlite, "h2", "u1", "", false))
            .expect("first private insert");
        insert(
            &conn,
            &input(StorageDialect::Sqlite, "h2", "u1", "conv-c1", true),
        )
        .expect("owner re-insert");

        let (uploader, conv_id, public) = owner(&conn, "h2").expect("query").expect("row exists");
        assert_eq!(uploader, "u1");
        assert_eq!(conv_id, "conv-c1", "属主可补挂首次为空的会话");
        assert!(public, "属主本人可把自己的对象置公开");
    }

    /// PG 侧 `media_insert_fn` 必须与 SQLite 对齐：仅首次插入或同一属主重复上传
    /// 才允许写 public/conv ref；后上传他人不得借触发器把他人私密对象公开或挂群。
    /// 本机无 PG 服务，这里对随仓迁移文件做真实 SQL 断言（不是孤儿测试：它校验
    /// 生产迁移产物本身的属主闸门）。
    #[test]
    fn pg_insert_fn_gates_public_and_conv_on_owner() {
        let sql = include_str!("../../../../../schema/proposals/G04/0002_media_pg_compat.sql");
        assert!(
            sql.contains("v_existing_owner"),
            "media_insert_fn 必须先读取既有对象属主"
        );
        assert!(
            sql.contains("v_existing_owner IS NULL OR v_existing_owner = NEW.uploader"),
            "public/conv ref 写入必须被属主闸门保护（首次或同属主）"
        );
        // 闸门必须同时包住 conv 与 public 两段 ref 写入。
        let fn_start = sql
            .find("CREATE OR REPLACE FUNCTION media_insert_fn")
            .unwrap();
        let fn_end = sql.find("DROP TRIGGER IF EXISTS media_insert_trg").unwrap();
        let body = &sql[fn_start..fn_end];
        let gate_pos = body
            .find("v_existing_owner IS NULL OR v_existing_owner = NEW.uploader")
            .unwrap();
        let conv_pos = body
            .find("ref_type, ref_id_ext, owner, audience, purpose, created_at")
            .unwrap();
        let public_pos = body.rfind("'public'").unwrap();
        assert!(
            gate_pos < conv_pos && conv_pos < public_pos,
            "conv/public 写入都必须在属主闸门之后"
        );
    }
}
