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
    let MediaInsertInput { dialect, id, size, content_type, uploader, conv_id, public, has_thumb, now } =
        *input;
    let sql = match dialect {
        StorageDialect::Sqlite => {
            // 注意：SQL 里不能塞 `--` 行注释。若把 `--` 注释与后续赋值放在同一个
            // SQL 字符串里，第一个 `--` 会把其后全部 SQL 注释掉，`SET size = ... ,`
            // 以尾逗号结束，SQLite prepare 报 "incomplete input"（extended_code=1），
            // 上传接口统一 500。语义说明写在 Rust 注释里，SQL 保持单条可读串。
            //
            // upsert 语义：`public` 一旦公开就不回收（头像会被别的用户引用）；
            // `conv_id` 保留第一次归属、空归属补上（内容寻址下归属是引用关系而非字节属性）。
            "INSERT INTO media(id, size, content_type, uploader, conv_id, public, has_thumb, created_at) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) ON CONFLICT(id) DO UPDATE SET size = excluded.size, public = MAX(media.public, excluded.public), conv_id = CASE WHEN media.conv_id = '' THEN excluded.conv_id ELSE media.conv_id END"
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
