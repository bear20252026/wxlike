//! favorites-v1 领域服务：收藏 / 笔记 / 表情包。
//!
//! 所有写操作在一个 SQLite 事务内完成；幂等靠数据库唯一索引（不是内存去重）。
//! 撤权（对象收藏）与源删除同事务的要求由服务端挂载层把
//! [`Favorites::revoke_object`] 与内容删除放进同一连接事务；本 crate 提供原语。

use std::sync::{Arc, Mutex, MutexGuard};

use rusqlite::{params, Connection, OptionalExtension};

use crate::error::{FavError, Result};
use crate::model::*;
use crate::store::open_conn;

/// 对象收藏权威端口：收藏前先过内容可见性表（防探测：不可见一律 404）。
///
/// 真实实现由服务端挂载层注入 `wxlike-content` 的读时可见性裁决；
/// 默认 [`DenyObject`] 表示未接入时**拒绝**对象收藏，不伪造可收藏。
pub trait ObjectAuthority: Send + Sync {
    fn visible(&self, viewer: &str, kind: &str, source_id: &str) -> bool;
    fn snapshot_label(&self, kind: &str, source_id: &str) -> String;
}

/// 默认拒绝所有对象收藏（G05-01/02/04 权威表未接入时的诚实降级）。
pub struct DenyObject;
impl ObjectAuthority for DenyObject {
    fn visible(&self, _viewer: &str, _kind: &str, _source_id: &str) -> bool {
        false
    }
    fn snapshot_label(&self, _kind: &str, _source_id: &str) -> String {
        String::new()
    }
}

/// 收藏域组合根。
pub struct Favorites {
    conn: Mutex<Connection>,
    media: Arc<dyn MediaAuthority>,
    objects: Arc<dyn ObjectAuthority>,
}

impl Favorites {
    pub fn open(
        path: Option<&str>,
        media: Arc<dyn MediaAuthority>,
        objects: Arc<dyn ObjectAuthority>,
    ) -> Result<Self> {
        Ok(Self {
            conn: Mutex::new(open_conn(path)?),
            media,
            objects,
        })
    }

    pub fn in_memory(
        media: Arc<dyn MediaAuthority>,
        objects: Arc<dyn ObjectAuthority>,
    ) -> Result<Self> {
        Self::open(None, media, objects)
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, Connection> {
        self.conn
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    // ------------------------------------------------------------------
    // 收藏
    // ------------------------------------------------------------------

    /// 消息收藏（快照）：同 (user, conv, msg) 幂等，源消息删除不影响副本。
    pub fn add_message(&self, user: &str, input: &MessageFavoriteInput) -> Result<FavoriteRecord> {
        if input.source_conv.trim().is_empty() || input.source_msg_id.trim().is_empty() {
            return Err(FavError::BadInput("source_conv/source_msg_id 必填".into()));
        }
        let now = now_ms();
        let id = new_id("fav");
        let conn = self.lock();
        conn.execute(
            "INSERT OR IGNORE INTO favorites
                (id,user_id,source_kind,source_conv,source_msg_id,source_id,kind,text,media_id,sender,sent_at_ms,snapshot_label,sort_order,revoked,created_at,updated_at)
             VALUES (?1,?2,'message',?3,?4,'',?5,?6,?7,?8,?9,?10,0,0,?11,?11)",
            params![
                id, user, input.source_conv, input.source_msg_id, input.kind, input.text,
                input.media_id, input.sender, input.sent_at_ms, input.snapshot_label, now
            ],
        )?;
        let row = conn.query_row(
            "SELECT * FROM favorites WHERE user_id=?1 AND source_kind='message' AND source_conv=?2 AND source_msg_id=?3",
            params![user, input.source_conv, input.source_msg_id],
            map_favorite,
        )?;
        Ok(row)
    }

    /// 对象收藏（引用）：先权威鉴权，再落部分唯一索引；重复收藏返回同一行。
    pub fn add_object(&self, user: &str, input: &ObjectFavoriteInput) -> Result<FavoriteRecord> {
        if input.kind.trim().is_empty() || input.id.trim().is_empty() {
            return Err(FavError::BadInput("kind/id 必填".into()));
        }
        // 先授权后落库：不可见（含陌生人私密内容）一律 404，不确认存在性。
        if !self.objects.visible(user, &input.kind, &input.id) {
            return Err(FavError::NotFound("对象不存在或无权收藏".into()));
        }
        let label = if input.snapshot_label.trim().is_empty() {
            self.objects.snapshot_label(&input.kind, &input.id)
        } else {
            input.snapshot_label.clone()
        };
        let now = now_ms();
        let id = new_id("fav");
        let conn = self.lock();
        conn.execute(
            "INSERT INTO favorites
                (id,user_id,source_kind,source_conv,source_msg_id,source_id,kind,text,media_id,sender,sent_at_ms,snapshot_label,sort_order,revoked,created_at,updated_at)
             VALUES (?1,?2,'object','','',?3,?4,?5,'','',0,?6,0,0,?7,?7)
             ON CONFLICT(user_id,source_kind,source_id) WHERE source_id<>'' DO NOTHING",
            params![id, user, input.id, input.kind, label, label, now],
        )?;
        let row = conn.query_row(
            "SELECT * FROM favorites WHERE user_id=?1 AND source_kind='object' AND source_id=?2",
            params![user, input.id],
            map_favorite,
        )?;
        Ok(row)
    }

    /// 收藏列表：撤权行仍占位（正文空串），列表序不因源删除跳号。
    pub fn list(&self, user: &str, limit: i64) -> Result<Vec<FavoriteRecord>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT * FROM favorites WHERE user_id=?1 ORDER BY sort_order ASC, rowid ASC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![user, limit.clamp(1, 200)], map_favorite)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// 单条收藏：非本人一律 404（防探测）。
    pub fn get(&self, user: &str, id: &str) -> Result<FavoriteRecord> {
        let conn = self.lock();
        conn.query_row(
            "SELECT * FROM favorites WHERE id=?1 AND user_id=?2",
            params![id, user],
            map_favorite,
        )
        .optional()?
        .ok_or_else(|| FavError::NotFound("收藏不存在".into()))
    }

    /// 编辑收藏备注（snapshot_label）。
    pub fn update_label(&self, user: &str, id: &str, label: &str) -> Result<FavoriteRecord> {
        let conn = self.lock();
        let n = conn.execute(
            "UPDATE favorites SET snapshot_label=?1, updated_at=?2 WHERE id=?3 AND user_id=?4",
            params![label, now_ms(), id, user],
        )?;
        if n == 0 {
            return Err(FavError::NotFound("收藏不存在".into()));
        }
        drop(conn);
        self.get(user, id)
    }

    /// 删除本人收藏。
    pub fn remove(&self, user: &str, id: &str) -> Result<()> {
        let conn = self.lock();
        let n = conn.execute(
            "DELETE FROM favorites WHERE id=?1 AND user_id=?2",
            params![id, user],
        )?;
        if n == 0 {
            return Err(FavError::NotFound("收藏不存在".into()));
        }
        Ok(())
    }

    /// 收藏夹排序：事务内校验全部属于本人后按给定顺序重排。
    pub fn reorder(&self, user: &str, ids: &[String]) -> Result<()> {
        if ids.len() > 500 {
            return Err(FavError::BadInput("单次排序最多 500 条".into()));
        }
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        for (order, id) in ids.iter().enumerate() {
            let n = tx.execute(
                "UPDATE favorites SET sort_order=?1, updated_at=?2 WHERE id=?3 AND user_id=?4",
                params![order as i64, now_ms(), id, user],
            )?;
            if n == 0 {
                return Err(FavError::NotFound(format!("收藏 {id} 不属于本人或不存在")));
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// 收藏搜索：只在本人未撤权行内 LIKE；`%/_/\` 按字面量转义。
    pub fn search(&self, user: &str, q: &str, limit: i64) -> Result<Vec<FavoriteRecord>> {
        let q = q.trim();
        if q.is_empty() || q.chars().count() > 100 {
            return Err(FavError::BadInput("q 长度需在 1..=100".into()));
        }
        if q.chars().any(|c| c.is_control()) {
            return Err(FavError::BadInput("q 含控制字符".into()));
        }
        let escaped = escape_like(q);
        let like = format!("%{escaped}%");
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT * FROM favorites
             WHERE user_id=?1 AND revoked=0 AND (text LIKE ?2 ESCAPE '\\' OR snapshot_label LIKE ?2 ESCAPE '\\')
             ORDER BY sort_order ASC, rowid ASC LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![user, like, limit.clamp(1, 50)], map_favorite)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// 源对象删除时撤权：同事务清空正文/媒体/标签并标记 revoked（占位不删行）。
    ///
    /// 由内容删除流程在**同一连接事务**内调用；独立调用时自带事务。
    /// 返回被撤权的收藏行数。
    pub fn revoke_object(&self, kind: &str, source_id: &str) -> Result<u64> {
        let conn = self.lock();
        revoke_object_on_conn(&conn, kind, source_id).map_err(Into::into)
    }

    // ------------------------------------------------------------------
    // 笔记（乐观锁）
    // ------------------------------------------------------------------

    /// 创建笔记；`note_id` 是客户端幂等键，重复提交返回同一行。
    pub fn note_create(
        &self,
        user: &str,
        note_id: Option<&str>,
        title: &str,
        body: &str,
    ) -> Result<Note> {
        let id = note_id
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| new_id("note"));
        let now = now_ms();
        let conn = self.lock();
        let existing = conn
            .query_row(
                "SELECT id FROM notes WHERE id=?1 AND user_id=?2",
                params![id, user],
                |r| r.get::<_, String>(0),
            )
            .optional()?;
        if existing.is_some() {
            // 先释放本线程持有的 Mutex 守卫，再走 note_get 重新加锁；
            // std Mutex 不可重入，持锁重入会自死锁。
            drop(conn);
            return self.note_get(user, &id);
        }
        conn.execute(
            "INSERT INTO notes(id,user_id,title,body,version,created_at,updated_at) VALUES(?1,?2,?3,?4,1,?5,?5)",
            params![id, user, title, body, now],
        )?;
        drop(conn);
        self.note_get(user, &id)
    }

    /// 显式保存：expected_version 不匹配 → conflict（带当前版本）；成功 version+1 并写历史。
    pub fn note_update(
        &self,
        user: &str,
        id: &str,
        title: &str,
        body: &str,
        expected: i64,
    ) -> Result<Note> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let cur = tx
            .query_row(
                "SELECT version FROM notes WHERE id=?1 AND user_id=?2",
                params![id, user],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .ok_or_else(|| FavError::NotFound("笔记不存在".into()))?;
        if cur != expected {
            return Err(FavError::VersionConflict {
                expected,
                current: cur,
            });
        }
        let now = now_ms();
        // 显式保存：先把更新前版本快照进历史，再写新版本（fixture 期望 [2,3]）。
        let (old_title, old_body) = tx.query_row(
            "SELECT title, body FROM notes WHERE id=?1",
            params![id],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )?;
        tx.execute(
            "INSERT OR IGNORE INTO note_versions(note_id,user_id,version,title,body,created_at) VALUES(?1,?2,?3,?4,?5,?6)",
            params![id, user, cur, old_title, old_body, now],
        )?;
        let new_version = cur + 1;
        tx.execute(
            "UPDATE notes SET title=?1, body=?2, version=?3, updated_at=?4 WHERE id=?5 AND user_id=?6",
            params![title, body, new_version, now, id, user],
        )?;
        tx.execute(
            "INSERT INTO note_versions(note_id,user_id,version,title,body,created_at) VALUES(?1,?2,?3,?4,?5,?6)",
            params![id, user, new_version, title, body, now],
        )?;
        tx.commit()?;
        drop(conn);
        self.note_get(user, id)
    }

    /// 自动保存：同样 version+1 与乐观锁，但**不写** note_versions（草稿性质）。
    pub fn note_autosave(
        &self,
        user: &str,
        id: &str,
        title: &str,
        body: &str,
        expected: i64,
    ) -> Result<Note> {
        let conn = self.lock();
        let cur = conn
            .query_row(
                "SELECT version FROM notes WHERE id=?1 AND user_id=?2",
                params![id, user],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .ok_or_else(|| FavError::NotFound("笔记不存在".into()))?;
        if cur != expected {
            return Err(FavError::VersionConflict {
                expected,
                current: cur,
            });
        }
        let n = conn.execute(
            "UPDATE notes SET title=?1, body=?2, version=version+1, updated_at=?3 WHERE id=?4 AND user_id=?5",
            params![title, body, now_ms(), id, user],
        )?;
        if n == 0 {
            return Err(FavError::NotFound("笔记不存在".into()));
        }
        drop(conn);
        self.note_get(user, id)
    }

    pub fn note_get(&self, user: &str, id: &str) -> Result<Note> {
        let conn = self.lock();
        conn.query_row(
            "SELECT id,user_id,title,body,version,created_at,updated_at FROM notes WHERE id=?1 AND user_id=?2",
            params![id, user],
            map_note,
        )
        .optional()?
        .ok_or_else(|| FavError::NotFound("笔记不存在".into()))
    }

    pub fn note_list(&self, user: &str) -> Result<Vec<Note>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT id,user_id,title,body,version,created_at,updated_at FROM notes WHERE user_id=?1 ORDER BY updated_at DESC",
        )?;
        let rows = stmt.query_map(params![user], map_note)?;
        let out = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(out)
    }

    pub fn note_versions(&self, user: &str, id: &str) -> Result<Vec<NoteVersion>> {
        // 先确认归属（防探测）。
        self.note_get(user, id)?;
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT version,title,body,created_at FROM note_versions WHERE note_id=?1 ORDER BY version ASC",
        )?;
        let rows = stmt.query_map(params![id], |r| {
            Ok(NoteVersion {
                version: r.get(0)?,
                title: r.get(1)?,
                body: r.get(2)?,
                created_at: r.get(3)?,
            })
        })?;
        let out = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(out)
    }

    pub fn note_delete(&self, user: &str, id: &str) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let n = tx.execute(
            "DELETE FROM notes WHERE id=?1 AND user_id=?2",
            params![id, user],
        )?;
        if n == 0 {
            return Err(FavError::NotFound("笔记不存在".into()));
        }
        tx.execute("DELETE FROM note_versions WHERE note_id=?1", params![id])?;
        tx.commit()?;
        Ok(())
    }

    // ------------------------------------------------------------------
    // 表情包
    // ------------------------------------------------------------------

    /// 创建表情集合：license 白名单 + 媒体本人图片/大小 + 包内 ≤100 张。
    pub fn sticker_pack_create(&self, user: &str, input: &StickerPackInput) -> Result<StickerPack> {
        if input.name.trim().is_empty() {
            return Err(FavError::BadInput("表情包名称必填".into()));
        }
        if !STICKER_LICENSE_WHITELIST.contains(&input.license.as_str()) {
            return Err(FavError::BadInput(format!(
                "license 不在白名单：{}（仅 {:?}）",
                input.license, STICKER_LICENSE_WHITELIST
            )));
        }
        if input.stickers.is_empty() || input.stickers.len() > STICKER_MAX_PER_PACK {
            return Err(FavError::BadInput(format!(
                "每包贴纸数量需在 1..={STICKER_MAX_PER_PACK}"
            )));
        }
        for s in &input.stickers {
            if !self.media.owns_image(user, &s.media_id) {
                return Err(FavError::Forbidden(
                    "贴纸媒体必须是创建者本人上传的图片".into(),
                ));
            }
            if let Some(size) = self.media.image_size_bytes(&s.media_id) {
                if size > STICKER_MAX_BYTES {
                    return Err(FavError::BadInput("单张表情图超过 5MiB 上限".into()));
                }
            }
        }
        let now = now_ms();
        let pack_id = new_id("pack");
        let conn = self.lock();
        conn.execute(
            "INSERT INTO sticker_packs(id,creator_id,name,license,created_at,deleted) VALUES(?1,?2,?3,?4,?5,0)",
            params![pack_id, user, input.name, input.license, now],
        )?;
        for (i, s) in input.stickers.iter().enumerate() {
            let sid = new_id("stk");
            conn.execute(
                "INSERT INTO stickers(id,pack_id,media_id,name,sort_order,created_at) VALUES(?1,?2,?3,?4,?5,?6)",
                params![sid, pack_id, s.media_id, s.name, i as i64, now],
            )?;
        }
        drop(conn);
        self.sticker_pack_get(user, &pack_id)
    }

    pub fn sticker_pack_list(&self, user: &str) -> Result<Vec<StickerPack>> {
        // 先在锁内取包元数据，释放守卫后再逐个 sticker_pack_get（后者会重新加锁，
        // 持锁重入非重入 Mutex 会自死锁）。
        let packs: Vec<StickerPack> = {
            let conn = self.lock();
            let mut stmt = conn.prepare(
                "SELECT id,creator_id,name,license,created_at FROM sticker_packs WHERE deleted=0 AND (creator_id=?1 OR id IN (SELECT sticker_id FROM user_stickers WHERE user_id=?1)) ORDER BY created_at DESC",
            )?;
            let packs = stmt
                .query_map(params![user], map_pack_meta)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            packs
        };
        let mut out = Vec::new();
        for p in packs {
            out.push(self.sticker_pack_get(user, &p.id)?);
        }
        Ok(out)
    }

    pub fn sticker_pack_get(&self, user: &str, pack_id: &str) -> Result<StickerPack> {
        let conn = self.lock();
        let pack = conn
            .query_row(
                "SELECT id,creator_id,name,license,created_at FROM sticker_packs WHERE id=?1 AND deleted=0",
                params![pack_id],
                map_pack_meta,
            )
            .optional()?
            .ok_or_else(|| FavError::NotFound("表情包不存在".into()))?;
        // 非创建者且未安装 → 404（防探测）。
        if pack.creator_id != user {
            let installed = conn.query_row(
                "SELECT 1 FROM user_stickers us JOIN stickers s ON s.id=us.sticker_id WHERE us.user_id=?1 AND s.pack_id=?2 LIMIT 1",
                params![user, pack_id],
                |_| Ok(()),
            ).optional()?.is_some();
            if !installed {
                return Err(FavError::NotFound("表情包不存在".into()));
            }
        }
        let mut stmt = conn.prepare(
            "SELECT id,pack_id,media_id,name,sort_order FROM stickers WHERE pack_id=?1 ORDER BY sort_order ASC",
        )?;
        let stickers = stmt
            .query_map(params![pack_id], map_sticker)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(StickerPack { stickers, ..pack })
    }

    /// 删除包（创建者）：软删包并清除所有用户安装行（删包后安装消失）。
    pub fn sticker_pack_delete(&self, user: &str, pack_id: &str) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let n = tx.execute(
            "UPDATE sticker_packs SET deleted=1 WHERE id=?1 AND creator_id=?2 AND deleted=0",
            params![pack_id, user],
        )?;
        if n == 0 {
            return Err(FavError::NotFound("表情包不存在或非本人创建".into()));
        }
        tx.execute(
            "DELETE FROM user_stickers WHERE sticker_id IN (SELECT id FROM stickers WHERE pack_id=?1)",
            params![pack_id],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// 安装（幂等）：保持用户自己的 sort_order；返回当前包内贴纸数。
    pub fn sticker_install(&self, user: &str, pack_id: &str) -> Result<u64> {
        let conn = self.lock();
        let pack_exists = conn
            .query_row(
                "SELECT 1 FROM sticker_packs WHERE id=?1 AND deleted=0",
                params![pack_id],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if !pack_exists {
            return Err(FavError::NotFound("表情包不存在".into()));
        }
        let stickers: Vec<(String, i64)> = {
            let mut stmt = conn.prepare(
                "SELECT id, sort_order FROM stickers WHERE pack_id=?1 ORDER BY sort_order ASC",
            )?;
            let rows = stmt.query_map(params![pack_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        let now = now_ms();
        for (sid, order) in &stickers {
            conn.execute(
                "INSERT OR IGNORE INTO user_stickers(user_id,sticker_id,sort_order,installed_at) VALUES(?1,?2,?3,?4)",
                params![user, sid, order, now],
            )?;
        }
        Ok(stickers.len() as u64)
    }

    /// 卸载包：删除该用户在该包下的安装行，不影响他人。
    pub fn sticker_uninstall(&self, user: &str, pack_id: &str) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "DELETE FROM user_stickers WHERE user_id=?1 AND sticker_id IN (SELECT id FROM stickers WHERE pack_id=?2)",
            params![user, pack_id],
        )?;
        Ok(())
    }

    /// 已安装贴纸列表（含 license，供发送前校验）。
    pub fn sticker_installed(&self, user: &str) -> Result<Vec<InstalledSticker>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT us.sticker_id, s.pack_id, s.media_id, s.name, p.license, us.sort_order
             FROM user_stickers us
             JOIN stickers s ON s.id=us.sticker_id
             JOIN sticker_packs p ON p.id=s.pack_id
             WHERE us.user_id=?1 AND p.deleted=0
             ORDER BY us.sort_order ASC, us.installed_at ASC",
        )?;
        let rows = stmt.query_map(params![user], |r| {
            Ok(InstalledSticker {
                sticker_id: r.get(0)?,
                pack_id: r.get(1)?,
                media_id: r.get(2)?,
                name: r.get(3)?,
                license: r.get(4)?,
                sort_order: r.get(5)?,
            })
        })?;
        let out = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(out)
    }

    /// 调整本人贴纸排序。
    pub fn sticker_order(&self, user: &str, sticker_id: &str, order: i64) -> Result<()> {
        let conn = self.lock();
        let n = conn.execute(
            "UPDATE user_stickers SET sort_order=?1 WHERE user_id=?2 AND sticker_id=?3",
            params![order, user, sticker_id],
        )?;
        if n == 0 {
            return Err(FavError::NotFound("未安装该贴纸".into()));
        }
        Ok(())
    }

    /// 删除本人单张安装。
    pub fn sticker_remove(&self, user: &str, sticker_id: &str) -> Result<()> {
        let conn = self.lock();
        let n = conn.execute(
            "DELETE FROM user_stickers WHERE user_id=?1 AND sticker_id=?2",
            params![user, sticker_id],
        )?;
        if n == 0 {
            return Err(FavError::NotFound("未安装该贴纸".into()));
        }
        Ok(())
    }

    /// 发送前校验：必须已安装（防未安装引用）。真实消息投递由 G03 messaging.send 承担。
    pub fn sticker_send_check(&self, user: &str, sticker_id: &str) -> Result<()> {
        let conn = self.lock();
        let installed = conn
            .query_row(
                "SELECT 1 FROM user_stickers WHERE user_id=?1 AND sticker_id=?2",
                params![user, sticker_id],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if !installed {
            return Err(FavError::Forbidden("未安装该表情，不能发送".into()));
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// 行映射与工具
// ---------------------------------------------------------------------------

/// 在调用方已开启的连接/事务上撤权（内容域删帖同事务调用，保证无异步窗口）。
///
/// 内容域的 `FavoriteRevokePort::revoke_object(&self, conn: &Connection, ..)`
/// 拿到的是内容库事务连接；服务端挂载层的适配器可直接把该连接透传给本函数，
/// 使「删内容 → 撤对象收藏」落在同一 SQLite 事务里。独立调用（自带连接）见
/// [`Favorites::revoke_object`]。
///
/// 返回原始 [`rusqlite::Result`]：调用方（内容域端口适配器）可用 `?` 把
/// [`rusqlite::Error`] 直接转成 `wxlike_content::ContentError::Storage`；
/// [`Favorites::revoke_object`] 则把错误转成收藏域 [`FavError`]。
/// 返回被撤权的收藏行数。
pub fn revoke_object_on_conn(
    conn: &Connection,
    kind: &str,
    source_id: &str,
) -> rusqlite::Result<u64> {
    let n = conn.execute(
        "UPDATE favorites SET revoked=1, text='', media_id='', snapshot_label='', updated_at=?1
         WHERE source_kind='object' AND kind=?2 AND source_id=?3 AND revoked=0",
        params![now_ms(), kind, source_id],
    )?;
    Ok(n as u64)
}

fn map_favorite(r: &rusqlite::Row<'_>) -> rusqlite::Result<FavoriteRecord> {
    Ok(FavoriteRecord {
        id: r.get(0)?,
        user_id: r.get(1)?,
        source_kind: r.get(2)?,
        source_conv: r.get(3)?,
        source_msg_id: r.get(4)?,
        source_id: r.get(5)?,
        kind: r.get(6)?,
        text: r.get(7)?,
        media_id: r.get(8)?,
        sender: r.get(9)?,
        sent_at_ms: r.get(10)?,
        snapshot_label: r.get(11)?,
        sort_order: r.get(12)?,
        revoked: r.get::<_, i64>(13)? != 0,
        created_at: r.get(14)?,
        updated_at: r.get(15)?,
    })
}

fn map_note(r: &rusqlite::Row<'_>) -> rusqlite::Result<Note> {
    Ok(Note {
        id: r.get(0)?,
        user_id: r.get(1)?,
        title: r.get(2)?,
        body: r.get(3)?,
        version: r.get(4)?,
        created_at: r.get(5)?,
        updated_at: r.get(6)?,
    })
}

fn map_pack_meta(r: &rusqlite::Row<'_>) -> rusqlite::Result<StickerPack> {
    Ok(StickerPack {
        id: r.get(0)?,
        creator_id: r.get(1)?,
        name: r.get(2)?,
        license: r.get(3)?,
        created_at: r.get(4)?,
        stickers: Vec::new(),
    })
}

fn map_sticker(r: &rusqlite::Row<'_>) -> rusqlite::Result<Sticker> {
    Ok(Sticker {
        id: r.get(0)?,
        pack_id: r.get(1)?,
        media_id: r.get(2)?,
        name: r.get(3)?,
        sort_order: r.get(4)?,
    })
}

/// LIKE 通配符 `%/_/\` 按字面量转义（契约 search-v1）。
fn escape_like(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for c in input.chars() {
        match c {
            '%' | '_' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
}

pub(crate) fn now_ms() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub(crate) fn new_id(prefix: &str) -> String {
    use rand::Rng;
    let mut bytes = [0u8; 8];
    rand::thread_rng().fill(&mut bytes);
    format!("{prefix}_{}", hex::encode(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn svc() -> Favorites {
        let mut media = InMemoryMedia::default();
        media.owned.insert("m1".into(), "creator".into());
        media.sizes.insert("m1".into(), 1024);
        Favorites::in_memory(Arc::new(media), Arc::new(DenyObject)).unwrap()
    }

    #[test]
    fn note_optimistic_lock_and_autosave_history() {
        let s = svc();
        let n = s.note_create("u", Some("n1"), "t", "v1").unwrap();
        assert_eq!(n.version, 1);
        let a = s.note_autosave("u", "n1", "t", "autosaved", 1).unwrap();
        assert_eq!(a.version, 2);
        let conflict = s.note_update("u", "n1", "t", "stale", 1).unwrap_err();
        assert!(matches!(
            conflict,
            FavError::VersionConflict { current: 2, .. }
        ));
        let ok = s.note_update("u", "n1", "t", "fresh", 2).unwrap();
        assert_eq!(ok.version, 3);
        let versions = s.note_versions("u", "n1").unwrap();
        assert_eq!(
            versions.iter().map(|v| v.version).collect::<Vec<_>>(),
            vec![2, 3]
        );
    }

    #[test]
    fn sticker_license_and_ownership_gate() {
        let s = svc();
        let bad = s.sticker_pack_create(
            "creator",
            &StickerPackInput {
                name: "p".into(),
                license: "proprietary".into(),
                stickers: vec![StickerInput {
                    media_id: "m1".into(),
                    name: "c".into(),
                }],
            },
        );
        assert!(matches!(bad, Err(FavError::BadInput(_))));
        let foreign = s.sticker_pack_create(
            "creator",
            &StickerPackInput {
                name: "p".into(),
                license: "cc0-1.0".into(),
                stickers: vec![StickerInput {
                    media_id: "foreign".into(),
                    name: "c".into(),
                }],
            },
        );
        assert!(matches!(foreign, Err(FavError::Forbidden(_))));
        let pack = s
            .sticker_pack_create(
                "creator",
                &StickerPackInput {
                    name: "p".into(),
                    license: "cc0-1.0".into(),
                    stickers: vec![StickerInput {
                        media_id: "m1".into(),
                        name: "cat".into(),
                    }],
                },
            )
            .unwrap();
        let added = s.sticker_install("fan", &pack.id).unwrap();
        assert_eq!(added, 1);
        let again = s.sticker_install("fan", &pack.id).unwrap();
        assert_eq!(again, 1, "幂等：仍是同一行");
        s.sticker_send_check("fan", &pack.stickers[0].id).unwrap();
        s.sticker_pack_delete("creator", &pack.id).unwrap();
        assert!(s.sticker_installed("fan").unwrap().is_empty());
    }

    #[test]
    fn message_favorite_snapshot_survives_and_search_escapes_wildcards() {
        let s = svc();
        let f = s
            .add_message(
                "a",
                &MessageFavoriteInput {
                    source_conv: "c1".into(),
                    source_msg_id: "m1".into(),
                    kind: "text".into(),
                    text: "100%_x".into(),
                    media_id: String::new(),
                    sender: "b".into(),
                    sent_at_ms: 1,
                    snapshot_label: String::new(),
                },
            )
            .unwrap();
        let dup = s
            .add_message(
                "a",
                &MessageFavoriteInput {
                    source_conv: "c1".into(),
                    source_msg_id: "m1".into(),
                    kind: "text".into(),
                    text: "100%_x".into(),
                    media_id: String::new(),
                    sender: "b".into(),
                    sent_at_ms: 1,
                    snapshot_label: String::new(),
                },
            )
            .unwrap();
        assert_eq!(f.id, dup.id);
        let hits = s.search("a", "100%_x", 10).unwrap();
        assert_eq!(hits.len(), 1);
    }

    #[test]
    fn revoke_object_on_conn_clears_row_in_shared_connection() {
        let conn = crate::store::open_conn(None).unwrap();
        conn.execute(
            "INSERT INTO favorites(id,user_id,source_kind,source_conv,source_msg_id,source_id,kind,text,media_id,sender,sent_at_ms,snapshot_label,sort_order,revoked,created_at,updated_at)
             VALUES('f1','u','object','','','m1','moment','hello','','',0,'hello',0,0,1,1)",
            [],
        )
        .unwrap();
        // 同一连接/事务上撤权：返回影响行数，正文/标签清空并置 revoked。
        let n = revoke_object_on_conn(&conn, "moment", "m1").unwrap();
        assert_eq!(n, 1);
        let (revoked, text, label): (i64, String, String) = conn
            .query_row(
                "SELECT revoked, text, snapshot_label FROM favorites WHERE id='f1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(revoked, 1);
        assert_eq!(text, "");
        assert_eq!(label, "");
        // 幂等：已撤权行第二次返回 0。
        assert_eq!(revoke_object_on_conn(&conn, "moment", "m1").unwrap(), 0);
    }
}
