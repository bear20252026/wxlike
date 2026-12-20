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
            // - 所有可变列（size/content_type/has_thumb/public/conv_id）都只允许
            //   **同一属主**重复上传时刷新；后上传的他人不能借 ON CONFLICT 改写
            //   别人内容寻址对象的任何字段（内容寻址下同 id 字节必然相同，属主闸门
            //   是防越权写而非防数据漂移）。
            // - `public` 只允许同一属主提升（头像闭环）；他人不能借
            //   `MAX(media.public, excluded.public)` 把别人的私密对象改成公开。
            // - `conv_id` 仅在**同一属主**且既有值为空时补上（内容寻址下归属是引用
            //   关系而非字节属性）；他人先传空 conv_id 时，后上传者不能把它挂到自己
            //   的会话/群，也不能覆盖既有会话归属。
            // 属主判定在 SQL 内完成；会话/群成员资格由上层 handler 授权后才会走到这里。
            "INSERT INTO media(id, size, content_type, uploader, conv_id, public, has_thumb, created_at) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) ON CONFLICT(id) DO UPDATE SET size = CASE WHEN media.uploader = excluded.uploader THEN excluded.size ELSE media.size END, content_type = CASE WHEN media.uploader = excluded.uploader THEN excluded.content_type ELSE media.content_type END, has_thumb = CASE WHEN media.uploader = excluded.uploader THEN excluded.has_thumb ELSE media.has_thumb END, public = CASE WHEN media.uploader = excluded.uploader THEN MAX(media.public, excluded.public) ELSE media.public END, conv_id = CASE WHEN media.uploader = excluded.uploader AND media.conv_id = '' THEN excluded.conv_id ELSE media.conv_id END"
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
    /// 另一个会话/群，更不能改写 size/mime/has_thumb 等内容寻址字段
    /// （SQLite `ON CONFLICT` 同语句属主校验）。
    #[test]
    fn foreign_uploader_cannot_raise_public_or_rewrite_conv() {
        let db = mem_db();
        let conn = StorageConnection::sqlite_borrow(&db);

        insert(
            &conn,
            &input(StorageDialect::Sqlite, "h1", "u1", "conv-c1", false),
        )
        .expect("u1 first insert");
        // u2 上传同一内容寻址 id，声明公开、挂到他的群 conv-c2，并试图改写
        // size/mime/has_thumb（内容寻址下这些值本应与首传一致，这里故意给异值）。
        let mut foreign = input(StorageDialect::Sqlite, "h1", "u2", "conv-c2", true);
        foreign.size = 999;
        foreign.content_type = "image/png";
        foreign.has_thumb = true;
        insert(&conn, &foreign).expect("u2 conflicting insert");

        let (uploader, conv_id, public) = owner(&conn, "h1").expect("query").expect("row exists");
        assert_eq!(uploader, "u1", "对象属主不得被后上传者改写");
        assert_eq!(conv_id, "conv-c1", "首个会话归属不得被他群覆盖");
        assert!(!public, "他人不得把 u1 的私密对象提升为公开");
        let (size, content_type, has_thumb) = meta(&conn, "h1").expect("query").expect("row exists");
        assert_eq!(size, 128, "他人不得改写 size");
        assert_eq!(content_type, "application/octet-stream", "他人不得改写 mime");
        assert!(!has_thumb, "他人不得改写 has_thumb");
    }

    /// 他人先传空 conv_id 时，后上传者不能把它挂到自己的会话/群（空归属补全
    /// 只允许同一属主）；公开标记同样不得被外人提升。
    #[test]
    fn foreign_uploader_cannot_fill_empty_conv() {
        let db = mem_db();
        let conn = StorageConnection::sqlite_borrow(&db);

        insert(
            &conn,
            &input(StorageDialect::Sqlite, "h3", "u1", "", false),
        )
        .expect("u1 first insert with empty conv");
        insert(
            &conn,
            &input(StorageDialect::Sqlite, "h3", "u2", "conv-c2", true),
        )
        .expect("u2 conflicting insert");

        let (uploader, conv_id, public) = owner(&conn, "h3").expect("query").expect("row exists");
        assert_eq!(uploader, "u1");
        assert_eq!(conv_id, "", "他人不得补挂 u1 首次为空的 conv_id");
        assert!(!public, "他人不得借补空 conv 把对象提升为公开");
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
    ///
    /// READ COMMITTED 下旧实现"先 `SELECT owner` 再 upsert"存在 TOCTOU：两个不同
    /// uploader 并发同 id 时可能都按首次插入挂 conv。这里对随仓迁移文件做真实 SQL
    /// 断言（不是孤儿测试：它校验生产迁移产物本身的原子属主闸门）：
    /// 1. 物理表写入必须是 `INSERT ... ON CONFLICT DO UPDATE` 原子语句，且 owner
    ///    列不被 SET 改写（属主永不被后上传者覆盖）；
    /// 2. 属主判定必须在 upsert 之后 `SELECT ... FOR UPDATE` 取行锁，串行化并发
    ///    同 id 写入；
    /// 3. conv/public 两段 ref 写入都在属主闸门之后；
    /// 4. 触发器正确 `RETURN NEW`。
    #[test]
    fn pg_insert_fn_gates_public_and_conv_on_owner() {
        let sql = include_str!("../../../../../schema/proposals/G04/0002_media_pg_compat.sql");
        let fn_start = sql
            .find("CREATE OR REPLACE FUNCTION media_insert_fn")
            .unwrap();
        let fn_end = sql.find("DROP TRIGGER IF EXISTS media_insert_trg").unwrap();
        let body = &sql[fn_start..fn_end];

        // 原子 upsert：ON CONFLICT DO UPDATE 必须作用在物理表 media_object 上。
        let upsert_pos = body
            .find("INSERT INTO media_object")
            .expect("media_insert_fn 必须写 media_object");
        let conflict_pos = body
            .find("ON CONFLICT (object_id) DO UPDATE SET")
            .expect("必须使用 ON CONFLICT (object_id) DO UPDATE 原子 upsert");
        let set_end = body[conflict_pos..].find(';').unwrap();
        let set_clause = &body[conflict_pos..conflict_pos + set_end];
        assert!(
            set_clause.contains("size = CASE"),
            "size 刷新必须带属主条件"
        );
        assert!(
            set_clause.contains("mime = CASE"),
            "mime 刷新必须带属主条件"
        );
        assert_eq!(
            set_clause
                .matches("media_object.owner = EXCLUDED.owner")
                .count(),
            2,
            "size/mime 两个 CASE 都必须带属主判定条件"
        );
        assert!(
            !set_clause
                .lines()
                .any(|line| line.trim_start().starts_with("owner =")),
            "owner 只能出现在属主判定 WHEN 条件里，不能作为 SET 赋值改写属主"
        );

        // 属主判定：upsert 之后 SELECT ... FOR UPDATE，消除先查后写竞态。
        let select_pos = body
            .find("SELECT owner INTO v_existing_owner")
            .expect("必须读取既有对象属主");
        let for_update_rel = body[select_pos..]
            .find("FOR UPDATE")
            .expect("属主读取必须 FOR UPDATE 加行锁");
        assert!(for_update_rel > 0, "FOR UPDATE 必须位于属主 SELECT 之后");
        assert!(
            upsert_pos < conflict_pos && conflict_pos < select_pos,
            "必须先原子 upsert，再 FOR UPDATE 判定属主（不能回到先 SELECT 后写）"
        );

        assert!(
            body.contains("v_existing_owner IS NULL OR v_existing_owner = NEW.uploader"),
            "public/conv ref 写入必须被属主闸门保护（首次或同属主）"
        );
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
        assert!(body.contains("RETURN NEW"), "触发器必须返回 NEW");
    }
}
