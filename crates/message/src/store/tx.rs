//! 信箱事务内共享原语：序列号分配、邮箱插入、投影刷新、变更版本与行解码。

use rusqlite::{params, OptionalExtension as _};

use crate::model::{BodyKind, MailMessage};

/// Column order shared by every mailbox SELECT: `row_to_mail` decodes it.
pub(crate) const MAIL_COLS: &str = "seq, msg_id, sender, type_id, payload, sent_at_ms, \
                                    withdrawn, sender_device, body_kind, edit_version, \
                                    recalled_at_ms, forward_of";

/// One normal-channel insert, shared by `append` and the submit transaction.
pub(crate) struct MailInsert<'a> {
    pub owner_type: &'a str,
    pub owner_id: &'a str,
    pub seq: u64,
    pub msg_id: &'a str,
    pub sender: &'a str,
    pub sender_device: &'a str,
    pub type_id: &'a str,
    pub payload: &'a str,
    pub now_ms: u64,
    pub body_kind: BodyKind,
    pub edit_version: u32,
    pub forward_of: Option<&'a str>,
}

/// Single-point sequence allocation (invariant 2): `UPDATE … RETURNING` shape,
/// expressed with the SQLite version available in the workspace.
pub(crate) fn next_seq_tx(
    tx: &rusqlite::Transaction<'_>,
    ot: &str,
    oid: &str,
) -> rusqlite::Result<u64> {
    tx.execute(
        "INSERT INTO owner_seq(owner_type, owner_id, seq) VALUES(?1, ?2, 1)
         ON CONFLICT(owner_type, owner_id) DO UPDATE SET seq = seq + 1",
        params![ot, oid],
    )?;
    tx.query_row(
        "SELECT seq FROM owner_seq WHERE owner_type = ?1 AND owner_id = ?2",
        params![ot, oid],
        |r| r.get::<_, i64>(0).map(|v| v as u64),
    )
}

/// Returns `false` when the msg_id already exists (at-least-once duplicate).
pub(crate) fn insert_mailbox_tx(
    tx: &rusqlite::Transaction<'_>,
    row: &MailInsert<'_>,
) -> rusqlite::Result<bool> {
    let res = tx.execute(
        "INSERT INTO mailbox(owner_type, owner_id, seq, msg_id, sender, type_id, payload,
                             sent_at_ms, withdrawn, sender_device, body_kind, edit_version,
                             recalled_at_ms, forward_of)
         VALUES(?, ?, ?, ?, ?, ?, ?, ?, 0, ?, ?, ?, NULL, ?)",
        params![
            row.owner_type,
            row.owner_id,
            row.seq as i64,
            row.msg_id,
            row.sender,
            row.type_id,
            row.payload,
            row.now_ms as i64,
            row.sender_device,
            row.body_kind.as_str(),
            row.edit_version as i64,
            row.forward_of
        ],
    );
    match res {
        Ok(_) => Ok(true),
        Err(e) if wxlike_core::sql::is_unique_violation(&e) => Ok(false),
        Err(e) => Err(e),
    }
}

/// Preview text for the conversation list. Sealed bodies never leak plaintext
/// or even ciphertext into the list: `Ciphertext` rows project an empty preview.
/// Preview length cap for the list row: enough to render a line, never the body.
pub(crate) const PREVIEW_MAX_CHARS: usize = 120;

pub(crate) fn preview_of(payload: &str, body_kind: BodyKind) -> String {
    match body_kind {
        BodyKind::Ciphertext => String::new(),
        BodyKind::Plain => payload.chars().take(PREVIEW_MAX_CHARS).collect(),
    }
}

/// 会话投影行写入所需的全部字段（`touch` 与 `apply` 共用）。
#[derive(Clone, Copy)]
pub(crate) struct ProjectionRowInput<'a> {
    pub(crate) ot: &'a str,
    pub(crate) oid: &'a str,
    pub(crate) seq: u64,
    pub(crate) sender: &'a str,
    pub(crate) type_id: &'a str,
    pub(crate) payload: &'a str,
    pub(crate) body_kind: BodyKind,
    pub(crate) withdrawn: bool,
    pub(crate) now: u64,
}

pub(crate) fn touch_projection_tx(
    tx: &rusqlite::Transaction<'_>,
    input: &ProjectionRowInput<'_>,
) -> rusqlite::Result<()> {
    apply_projection_row_tx(
        tx,
        &ProjectionRowInput {
            withdrawn: false,
            ..*input
        },
    )
}

pub(crate) fn apply_projection_row_tx(
    tx: &rusqlite::Transaction<'_>,
    input: &ProjectionRowInput<'_>,
) -> rusqlite::Result<()> {
    let ProjectionRowInput {
        ot,
        oid,
        seq,
        sender,
        type_id,
        payload,
        body_kind,
        withdrawn,
        now,
    } = *input;
    // A recalled head projects no body: the client renders the "message
    // recalled" placeholder from `last_withdrawn`, and the old text stops being
    // served from the list.
    let preview = if withdrawn {
        String::new()
    } else {
        preview_of(payload, body_kind)
    };
    // `WHERE excluded.last_seq >= last_seq` keeps an out-of-order backfill from
    // rewinding the list; equal seq is the recall-refresh path.
    tx.execute(
        "INSERT INTO conversation_projection(
             conv_id, owner_type, last_seq, last_at_ms, last_sender, last_type, preview,
             deleted, last_withdrawn, updated_at)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, ?8, ?4)
         ON CONFLICT(conv_id) DO UPDATE SET
             owner_type = excluded.owner_type,
             last_seq = excluded.last_seq,
             last_at_ms = excluded.last_at_ms,
             last_sender = excluded.last_sender,
             last_type = excluded.last_type,
             preview = excluded.preview,
             last_withdrawn = excluded.last_withdrawn,
             deleted = 0,
             updated_at = excluded.updated_at
         WHERE excluded.last_seq >= conversation_projection.last_seq",
        params![
            oid,
            ot,
            seq as i64,
            now as i64,
            sender,
            type_id,
            preview,
            withdrawn as i64
        ],
    )?;
    Ok(())
}

/// A recall only changes the list when the recalled row is the newest one;
/// older recalls are already represented by the newer preview.
pub(crate) fn refresh_projection_after_recall_tx(
    tx: &rusqlite::Transaction<'_>,
    ot: &str,
    oid: &str,
    msg_id: &str,
    now: u64,
) -> rusqlite::Result<()> {
    let latest = tx
        .query_row(
            "SELECT seq, msg_id, sender, type_id, payload, body_kind, withdrawn
               FROM mailbox
              WHERE owner_type = ?1 AND owner_id = ?2
              ORDER BY seq DESC LIMIT 1",
            params![ot, oid],
            |r| {
                Ok((
                    r.get::<_, i64>(0)? as u64,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, i64>(6)? != 0,
                ))
            },
        )
        .optional()?;
    let Some((seq, latest_id, sender, type_id, payload, kind, withdrawn)) = latest else {
        return Ok(());
    };
    if latest_id != msg_id {
        return Ok(());
    }
    apply_projection_row_tx(
        tx,
        &ProjectionRowInput {
            ot,
            oid,
            seq,
            sender: &sender,
            type_id: &type_id,
            payload: &payload,
            body_kind: BodyKind::parse(&kind).unwrap_or(BodyKind::Plain),
            withdrawn,
            now,
        },
    )
}

/// 变更事件的 version 也走单点原子分配（与消息 seq 同机制、独立空间）。
pub(crate) fn bump_change(
    tx: &rusqlite::Transaction<'_>,
    ot: &str,
    oid: &str,
    msg_id: &str,
    kind: &str,
    actor: &str,
) -> rusqlite::Result<i64> {
    // change version 使用独立的 owner_seq 行（owner_id 加 '#change' 后缀）
    tx.execute(
        "INSERT INTO owner_seq(owner_type, owner_id, seq) VALUES(?1, ?2 || '#change', 1)
         ON CONFLICT(owner_type, owner_id) DO UPDATE SET seq = seq + 1",
        params![ot, oid],
    )?;
    let version: i64 = tx.query_row(
        "SELECT seq FROM owner_seq WHERE owner_type = ?1 AND owner_id = ?2 || '#change'",
        params![ot, oid],
        |r| r.get(0),
    )?;
    tx.execute(
        "INSERT INTO mailbox_change(owner_type, owner_id, version, msg_id, kind, actor, at_ms)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            ot,
            oid,
            version,
            msg_id,
            kind,
            actor,
            wxlike_core::types::now_ms() as i64
        ],
    )?;
    Ok(version)
}

/// Tail columns of [`MAIL_COLS`] (the rest are below ten and read in place).
const C_MAIL_RECALLED: usize = 10;
const C_MAIL_FORWARD_OF: usize = 11;

pub(crate) fn row_to_mail(r: &rusqlite::Row<'_>) -> rusqlite::Result<MailMessage> {
    Ok(MailMessage {
        seq: r.get::<_, i64>(0)? as u64,
        msg_id: r.get(1)?,
        sender: r.get(2)?,
        type_id: r.get(3)?,
        payload: r.get(4)?,
        sent_at_ms: r.get::<_, i64>(5)? as u64,
        withdrawn: r.get::<_, i64>(6)? != 0,
        sender_device: r.get(7)?,
        body_kind: BodyKind::parse(&r.get::<_, String>(8)?).unwrap_or(BodyKind::Plain),
        edit_version: r.get::<_, i64>(9)? as u32,
        recalled_at_ms: r.get::<_, Option<i64>>(C_MAIL_RECALLED)?.map(|v| v as u64),
        forward_of: r.get(C_MAIL_FORWARD_OF)?,
    })
}
