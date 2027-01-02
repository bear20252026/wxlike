//! favorites-v1 领域服务：收藏 / 笔记 / 表情包。
//!
//! 所有写操作在一个 SQLite 事务内完成；幂等靠数据库唯一索引（不是内存去重）。
//! 撤权（对象收藏）与源删除同事务的要求由服务端挂载层把
//! [`Favorites::revoke_object`] 与内容删除放进同一连接事务；本 crate 提供原语。

use async_trait::async_trait;
use std::sync::{Arc, Mutex, MutexGuard};

use rusqlite::{params, Connection, OptionalExtension};

use crate::error::ContentError;
use crate::favorites::error::{FavError, Result};
use crate::favorites::model::*;
use crate::favorites::store::open_conn;

/// 对象收藏权威端口：收藏前先过内容可见性表（防探测：不可见一律 404）。
///
/// 真实实现由服务端挂载层注入 `wxlike-content` 的读时可见性裁决；
/// 默认 [`DenyObject`] 表示未接入时**拒绝**对象收藏，不伪造可收藏。
///
/// # fail-closed 错误语义（#682 PR2.2）
///
/// 端口方法返回 `Result`：权威存储/裁决故障必须以 `Err` 上抛（服务层映射为
/// HTTP 500），**不得**在适配器里 `.unwrap_or(false)` / `.unwrap_or_default()`
/// 静默吞错把 DB 故障伪装成"不可见"（那会误回 404，掩盖存储事故）。只有明确
/// 裁决为不可见时才返回 `Ok(false)`，由服务层转 404 防探测。
#[async_trait]
pub trait ObjectAuthority: Send + Sync {
    /// 可见性裁决。`Ok(false)` = 明确不可见（→404）；`Err` = 权威故障（→500）。
    async fn visible(
        &self,
        viewer: &str,
        kind: &str,
        source_id: &str,
    ) -> std::result::Result<bool, ContentError>;
    /// 收藏快照标签；权威查询故障返回 `Err`，不得静默吞成空串。
    async fn snapshot_label(
        &self,
        kind: &str,
        source_id: &str,
    ) -> std::result::Result<String, ContentError>;
}

/// 默认拒绝所有对象收藏（G05-01/02/04 权威表未接入时的诚实降级）。
pub struct DenyObject;
#[async_trait]
impl ObjectAuthority for DenyObject {
    async fn visible(
        &self,
        _viewer: &str,
        _kind: &str,
        _source_id: &str,
    ) -> std::result::Result<bool, ContentError> {
        Ok(false)
    }
    async fn snapshot_label(
        &self,
        _kind: &str,
        _source_id: &str,
    ) -> std::result::Result<String, ContentError> {
        Ok(String::new())
    }
}

/// 内容域权威错误 → 收藏域错误：存储故障保持 500（不被误判成 404），
/// 业务语义变体一一对应（不可见/不存在仍走 404 防探测）。
impl From<ContentError> for FavError {
    fn from(err: ContentError) -> Self {
        match err {
            ContentError::Storage(e) => FavError::Storage(e),
            ContentError::NotFound(m) => FavError::NotFound(m),
            ContentError::Forbidden(m) => FavError::Forbidden(m),
            ContentError::BadInput(m) => FavError::BadInput(m),
            ContentError::Conflict(m) => FavError::Conflict(m),
            ContentError::NotImplemented(m) => FavError::NotImplemented(m),
            ContentError::Internal(m) => FavError::Internal(m),
        }
    }
}

/// 收藏域组合根。
pub struct Favorites {
    conn: Mutex<Connection>,
    media: Arc<dyn MediaAuthority>,
    objects: Arc<dyn ObjectAuthority>,
    messages: Arc<dyn MessageAuthority>,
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
            // 消息权威端口未注入时 fail-closed：拒绝消息收藏，不采信客户端字段。
            messages: Arc::new(DenyMessage),
        })
    }

    pub fn in_memory(
        media: Arc<dyn MediaAuthority>,
        objects: Arc<dyn ObjectAuthority>,
    ) -> Result<Self> {
        Self::open(None, media, objects)
    }

    /// 注入消息权威端口（服务端挂载层接入 history 消息读端口后调用）。
    pub fn with_message_authority(mut self, messages: Arc<dyn MessageAuthority>) -> Self {
        self.messages = messages;
        self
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
    ///
    /// 安全：`text/media_id/sender/sent_at_ms/kind` 等快照字段**全部以服务端权威
    /// 回查为准**，客户端请求体里的同名字段一律不采信；并先校验 `user` 是该会话
    /// 成员（#654 HIGH 8）。权威端口缺失或非成员时 fail-closed 返回 404。
    pub async fn add_message(
        &self,
        user: &str,
        input: &MessageFavoriteInput,
    ) -> Result<FavoriteRecord> {
        if input.source_conv.trim().is_empty() || input.source_msg_id.trim().is_empty() {
            return Err(FavError::BadInput("source_conv/source_msg_id 必填".into()));
        }
        // §9.3⑥：权威端口仓储故障（Err）→ Internal/500，绝不折叠成 404；
        // 仅 Ok(None)（查无/非成员/撤回/过期）才是防探测 404。
        let auth = self
            .messages
            .authoritative_message(user, &input.source_conv, &input.source_msg_id)
            .await
            .map_err(|e| FavError::Internal(format!("消息权威校验失败: {e}")))?
            .ok_or_else(|| FavError::NotFound("消息不存在或无权收藏".into()))?;
        let now = now_ms();
        let id = new_id("fav");
        let conn = self.lock();
        conn.execute(
            "INSERT OR IGNORE INTO favorites
                (id,user_id,source_kind,source_conv,source_msg_id,source_id,kind,text,media_id,sender,sent_at_ms,snapshot_label,sort_order,revoked,created_at,updated_at)
             VALUES (?1,?2,'message',?3,?4,'',?5,?6,?7,?8,?9,?10,0,0,?11,?11)",
            params![
                id, user, input.source_conv, input.source_msg_id, auth.kind, auth.text,
                auth.media_id, auth.sender, auth.sent_at_ms, auth.text, now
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
    pub async fn add_object(
        &self,
        user: &str,
        input: &ObjectFavoriteInput,
    ) -> Result<FavoriteRecord> {
        if input.kind.trim().is_empty() || input.id.trim().is_empty() {
            return Err(FavError::BadInput("kind/id 必填".into()));
        }
        // 先授权后落库：不可见（含陌生人私密内容）一律 404，不确认存在性。
        // 权威端口故障（Err）经 `?` 映射为 FavError::Storage → HTTP 500，
        // 绝不把存储故障误当成"不可见"回 404。
        let visible = self.objects.visible(user, &input.kind, &input.id).await?;
        if !visible {
            return Err(FavError::NotFound("对象不存在或无权收藏".into()));
        }
        let label = if input.snapshot_label.trim().is_empty() {
            self.objects.snapshot_label(&input.kind, &input.id).await?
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
             ON CONFLICT(user_id,source_kind,kind,source_id) WHERE source_id<>'' DO NOTHING",
            params![id, user, input.id, input.kind, label, label, now],
        )?;
        let row = conn.query_row(
            "SELECT * FROM favorites WHERE user_id=?1 AND source_kind='object' AND kind=?2 AND source_id=?3",
            params![user, input.kind, input.id],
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

    /// 创建笔记。
    ///
    /// `note_id` 只是**用户作用域**的客户端幂等键（`notes.client_id`），绝不能当作
    /// 全局主键：否则用户 A 提交一个已被用户 B 占用的 id 会撞主键/抢占他人笔记
    /// （#654 HIGH 8）。服务端始终生成自己的 `id`（UUID）作为主键；同一
    /// `(user, client_id)` 重复提交返回同一行，跨用户同键互不影响。
    pub fn note_create(
        &self,
        user: &str,
        note_id: Option<&str>,
        title: &str,
        body: &str,
    ) -> Result<Note> {
        let client_key = note_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let conn = self.lock();
        if let Some(key) = &client_key {
            if let Some(existing_id) = conn
                .query_row(
                    "SELECT id FROM notes WHERE user_id=?1 AND client_id=?2",
                    params![user, key],
                    |r| r.get::<_, String>(0),
                )
                .optional()?
            {
                // 先释放本线程持有的 Mutex 守卫，再走 note_get 重新加锁；
                // std Mutex 不可重入，持锁重入会自死锁。
                drop(conn);
                return self.note_get(user, &existing_id);
            }
        }
        let server_id = new_id("note");
        let now = now_ms();
        conn.execute(
            "INSERT INTO notes(id,user_id,client_id,title,body,version,created_at,updated_at)
             VALUES(?1,?2,?3,?4,?5,1,?6,?6)",
            // 无客户端幂等键时存空串（列 NOT NULL DEFAULT ''），
            // 与部分唯一索引 `idx_notes_client ... WHERE client_id <> ''` 对齐，
            // 避免多个无键笔记因空串冲突（#654 HIGH 8）。
            params![
                server_id,
                user,
                client_key.as_deref().unwrap_or(""),
                title,
                body,
                now
            ],
        )?;
        drop(conn);
        self.note_get(user, &server_id)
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
    ///
    /// 乐观锁用单条条件 UPDATE 做原子 CAS（`WHERE ... AND version=expected`），
    /// 不再「先 SELECT 版本、再 UPDATE」——后者在跨连接/PG READ COMMITTED 下有
    /// 丢失更新窗口（#654 HIGH 8）。CAS 未命中时再查一次以区分版本冲突与不存在。
    pub fn note_autosave(
        &self,
        user: &str,
        id: &str,
        title: &str,
        body: &str,
        expected: i64,
    ) -> Result<Note> {
        let conn = self.lock();
        let n = conn.execute(
            "UPDATE notes SET title=?1, body=?2, version=version+1, updated_at=?3
             WHERE id=?4 AND user_id=?5 AND version=?6",
            params![title, body, now_ms(), id, user, expected],
        )?;
        if n == 0 {
            let current = conn
                .query_row(
                    "SELECT version FROM notes WHERE id=?1 AND user_id=?2",
                    params![id, user],
                    |r| r.get::<_, i64>(0),
                )
                .optional()?;
            return match current {
                Some(current) => Err(FavError::VersionConflict { expected, current }),
                None => Err(FavError::NotFound("笔记不存在".into())),
            };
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
        let conn = self.lock();
        // 同一连接内先校验归属（防探测），再读历史；不能先 note_get 释放锁、
        // 再重新加锁读版本——两次加锁之间笔记可能被删/越权，形成 TOCTOU（#654 HIGH 8）。
        let owned = conn
            .query_row(
                "SELECT 1 FROM notes WHERE id=?1 AND user_id=?2",
                params![id, user],
                |_| Ok(()),
            )
            .optional()?;
        if owned.is_none() {
            return Err(FavError::NotFound("笔记不存在".into()));
        }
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
    pub async fn sticker_pack_create(
        &self,
        user: &str,
        input: &StickerPackInput,
    ) -> Result<StickerPack> {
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
        let visibility = match input.visibility.trim() {
            "" | "public" => "public",
            "private" => "private",
            other => {
                return Err(FavError::BadInput(format!(
                    "visibility 仅接受 public/private，收到 {other:?}"
                )))
            }
        };
        for s in &input.stickers {
            if !self.media.owns_image(user, &s.media_id).await {
                return Err(FavError::Forbidden(
                    "贴纸媒体必须是创建者本人上传的图片".into(),
                ));
            }
            // 尺寸查不到（None）一律 fail-closed：不能因无法确认大小就跳过 5MiB 上限。
            let size = self
                .media
                .image_size_bytes(&s.media_id)
                .await
                .ok_or_else(|| {
                    FavError::Forbidden("无法确认表情图字节大小，拒绝创建（尺寸未知）".into())
                })?;
            if size > STICKER_MAX_BYTES {
                return Err(FavError::BadInput("单张表情图超过 5MiB 上限".into()));
            }
        }
        let now = now_ms();
        let pack_id = new_id("pack");
        let conn = self.lock();
        conn.execute(
            "INSERT INTO sticker_packs(id,creator_id,name,license,visibility,created_at,deleted)
             VALUES(?1,?2,?3,?4,?5,?6,0)",
            params![pack_id, user, input.name, input.license, visibility, now],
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
                // 修复 #654 HIGH 8：旧 SQL 把 sticker_packs.id 与 user_stickers.sticker_id
                // 直接比较（pack id ≠ sticker id，永远不匹配）。必须经 stickers.pack_id 关联。
                "SELECT id,creator_id,name,license,visibility,created_at FROM sticker_packs
                 WHERE deleted=0 AND (
                     creator_id=?1
                     OR id IN (
                         SELECT s.pack_id FROM user_stickers us
                         JOIN stickers s ON s.id=us.sticker_id
                         WHERE us.user_id=?1
                     )
                 ) ORDER BY created_at DESC",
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
                "SELECT id,creator_id,name,license,visibility,created_at FROM sticker_packs WHERE id=?1 AND deleted=0",
                params![pack_id],
                map_pack_meta,
            )
            .optional()?
            .ok_or_else(|| FavError::NotFound("表情包不存在".into()))?;
        // 非创建者：公开包可读；私密包必须已安装，否则 404（防探测）。
        if pack.creator_id != user && pack.visibility != "public" {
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
    ///
    /// 鉴权（#654 HIGH 8）：包必须存在且未删除；**仅创建者本人或公开包可安装**，
    /// 他人私密包一律 403（旧实现只查存在性，可凭 pack_id 安装任意私密包）。
    pub fn sticker_install(&self, user: &str, pack_id: &str) -> Result<u64> {
        let conn = self.lock();
        let pack = conn
            .query_row(
                "SELECT creator_id, visibility FROM sticker_packs WHERE id=?1 AND deleted=0",
                params![pack_id],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?
            .ok_or_else(|| FavError::NotFound("表情包不存在".into()))?;
        let (creator_id, visibility) = pack;
        if creator_id != user && visibility != "public" {
            return Err(FavError::Forbidden("私密表情包仅创建者可安装".into()));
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
        visibility: r.get(4)?,
        created_at: r.get(5)?,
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
        let mut messages = InMemoryMessage::default();
        messages.messages.insert(
            "c1:m1".into(),
            AuthoritativeMessage {
                kind: "text".into(),
                text: "100%_x".into(),
                media_id: String::new(),
                sender: "b".into(),
                sent_at_ms: 1,
            },
        );
        messages.members.insert("c1".into(), vec!["a".into()]);
        Favorites::in_memory(Arc::new(media), Arc::new(DenyObject))
            .unwrap()
            .with_message_authority(Arc::new(messages))
    }

    #[test]
    fn note_optimistic_lock_and_autosave_history() {
        let s = svc();
        let n = s.note_create("u", Some("n1"), "t", "v1").unwrap();
        assert_eq!(n.version, 1);
        // 服务端生成主键；客户端传入的 "n1" 只是用户作用域幂等键。
        let nid = n.id.clone();
        assert_ne!(nid, "n1");
        let a = s.note_autosave("u", &nid, "t", "autosaved", 1).unwrap();
        assert_eq!(a.version, 2);
        let conflict = s.note_update("u", &nid, "t", "stale", 1).unwrap_err();
        assert!(matches!(
            conflict,
            FavError::VersionConflict { current: 2, .. }
        ));
        let ok = s.note_update("u", &nid, "t", "fresh", 2).unwrap();
        assert_eq!(ok.version, 3);
        let versions = s.note_versions("u", &nid).unwrap();
        assert_eq!(
            versions.iter().map(|v| v.version).collect::<Vec<_>>(),
            vec![2, 3]
        );
    }

    #[test]
    fn note_create_client_key_is_user_scoped_not_global_pk() {
        let s = svc();
        let a = s.note_create("u-a", Some("c1"), "t", "a").unwrap();
        let b = s.note_create("u-b", Some("c1"), "t", "b").unwrap();
        // 跨用户同 client_id 不撞全局主键，各自得到服务端 UUID。
        assert_ne!(a.id, b.id);
        assert_eq!(a.user_id, "u-a");
        assert_eq!(b.user_id, "u-b");
        // 同一用户重复 client_key → 幂等返回同一服务端行。
        let a2 = s.note_create("u-a", Some("c1"), "t", "a2").unwrap();
        assert_eq!(a2.id, a.id);
        // 跨用户不能读对方笔记。
        assert!(s.note_get("u-b", &a.id).is_err());
        assert!(s.note_versions("u-b", &a.id).is_err());
    }

    #[test]
    fn note_autosave_atomic_cas_rejects_stale_version() {
        let s = svc();
        let n = s.note_create("u", None, "t", "v1").unwrap();
        let a = s.note_autosave("u", &n.id, "t", "a", 1).unwrap();
        assert_eq!(a.version, 2);
        let stale = s.note_autosave("u", &n.id, "t", "stale", 1).unwrap_err();
        assert!(matches!(
            stale,
            FavError::VersionConflict { current: 2, .. }
        ));
        let ok = s.note_autosave("u", &n.id, "t", "b", 2).unwrap();
        assert_eq!(ok.version, 3);
    }

    #[test]
    fn note_versions_enforces_ownership_in_one_lock() {
        let s = svc();
        let n = s.note_create("u-a", None, "t", "b").unwrap();
        s.note_update("u-a", &n.id, "t", "b2", 1).unwrap();
        assert!(s.note_versions("u-b", &n.id).is_err());
        let versions = s.note_versions("u-a", &n.id).unwrap();
        assert!(!versions.is_empty());
    }

    #[tokio::test]
    async fn sticker_license_and_ownership_gate() {
        let s = svc();
        let bad = s
            .sticker_pack_create(
                "creator",
                &StickerPackInput {
                    name: "p".into(),
                    license: "proprietary".into(),
                    visibility: "public".into(),
                    stickers: vec![StickerInput {
                        media_id: "m1".into(),
                        name: "c".into(),
                    }],
                },
            )
            .await;
        assert!(matches!(bad, Err(FavError::BadInput(_))));
        let foreign = s
            .sticker_pack_create(
                "creator",
                &StickerPackInput {
                    name: "p".into(),
                    license: "cc0-1.0".into(),
                    visibility: "public".into(),
                    stickers: vec![StickerInput {
                        media_id: "foreign".into(),
                        name: "c".into(),
                    }],
                },
            )
            .await;
        assert!(matches!(foreign, Err(FavError::Forbidden(_))));
        let pack = s
            .sticker_pack_create(
                "creator",
                &StickerPackInput {
                    name: "p".into(),
                    license: "cc0-1.0".into(),
                    visibility: "public".into(),
                    stickers: vec![StickerInput {
                        media_id: "m1".into(),
                        name: "cat".into(),
                    }],
                },
            )
            .await
            .unwrap();
        let added = s.sticker_install("fan", &pack.id).unwrap();
        assert_eq!(added, 1);
        let again = s.sticker_install("fan", &pack.id).unwrap();
        assert_eq!(again, 1, "幂等：仍是同一行");
        s.sticker_send_check("fan", &pack.stickers[0].id).unwrap();
        s.sticker_pack_delete("creator", &pack.id).unwrap();
        assert!(s.sticker_installed("fan").unwrap().is_empty());
    }

    #[tokio::test]
    async fn message_favorite_snapshot_survives_and_search_escapes_wildcards() {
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
            .await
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
            .await
            .unwrap();
        assert_eq!(f.id, dup.id);
        let hits = s.search("a", "100%_x", 10).unwrap();
        assert_eq!(hits.len(), 1);
    }

    #[test]
    fn revoke_object_on_conn_clears_row_in_shared_connection() {
        let conn = crate::favorites::store::open_conn(None).unwrap();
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

    #[tokio::test]
    async fn add_message_uses_authoritative_snapshot_and_checks_membership() {
        let s = svc();
        let forged = MessageFavoriteInput {
            source_conv: "c1".into(),
            source_msg_id: "m1".into(),
            kind: "image".into(),
            text: "FORGED".into(),
            media_id: "evil".into(),
            sender: "evil".into(),
            sent_at_ms: 999,
            snapshot_label: "fake".into(),
        };
        // 非会话成员 → 404（fail-closed，不确认消息存在性）。
        let outsider = s.add_message("x", &forged).await;
        assert!(matches!(outsider, Err(FavError::NotFound(_))));
        // 成员但客户端伪造快照字段 → 落库的是服务端权威回查值。
        let f = s.add_message("a", &forged).await.unwrap();
        assert_eq!(f.text, "100%_x");
        assert_eq!(f.sender, "b");
        assert_eq!(f.media_id, "");
        assert_eq!(f.kind, "text");
        assert_eq!(f.sent_at_ms, 1);
    }

    #[tokio::test]
    async fn sticker_private_pack_cannot_be_installed_by_other_user() {
        let s = svc();
        let pack = s
            .sticker_pack_create(
                "creator",
                &StickerPackInput {
                    name: "p".into(),
                    license: "cc0-1.0".into(),
                    visibility: "private".into(),
                    stickers: vec![StickerInput {
                        media_id: "m1".into(),
                        name: "c".into(),
                    }],
                },
            )
            .await
            .unwrap();
        // 他人不能安装私密包（旧实现只查存在性，可凭 pack_id 安装）。
        let denied = s.sticker_install("fan", &pack.id);
        assert!(matches!(denied, Err(FavError::Forbidden(_))), "{denied:?}");
        // 创建者本人可安装自己的私密包。
        assert_eq!(s.sticker_install("creator", &pack.id).unwrap(), 1);
        // 私密包对未安装的他人不可见（get 404，防探测）。
        assert!(s.sticker_pack_get("fan", &pack.id).is_err());
    }

    #[tokio::test]
    async fn sticker_pack_list_includes_installed_pack_via_sticker_join() {
        let s = svc();
        let pack = s
            .sticker_pack_create(
                "creator",
                &StickerPackInput {
                    name: "p".into(),
                    license: "cc0-1.0".into(),
                    visibility: "public".into(),
                    stickers: vec![StickerInput {
                        media_id: "m1".into(),
                        name: "c".into(),
                    }],
                },
            )
            .await
            .unwrap();
        s.sticker_install("fan", &pack.id).unwrap();
        let list = s.sticker_pack_list("fan").unwrap();
        assert!(
            list.iter().any(|p| p.id == pack.id),
            "已安装的公开包必须经 stickers.pack_id 关联出现在列表：{list:?}"
        );

        // 未安装且非创建者的公开包不应出现在 list（list 只含本人创建/已安装）。
        let other = s
            .sticker_pack_create(
                "creator",
                &StickerPackInput {
                    name: "p2".into(),
                    license: "cc0-1.0".into(),
                    visibility: "public".into(),
                    stickers: vec![StickerInput {
                        media_id: "m1".into(),
                        name: "c2".into(),
                    }],
                },
            )
            .await
            .unwrap();
        let list2 = s.sticker_pack_list("fan").unwrap();
        assert!(
            !list2.iter().any(|p| p.id == other.id),
            "未安装包不应出现在列表：{list2:?}"
        );
    }

    #[tokio::test]
    async fn sticker_create_rejects_when_size_unknown_fail_closed() {
        let mut media = InMemoryMedia::default();
        media.owned.insert("m2".into(), "creator".into());
        // 故意不写 sizes：image_size_bytes 返回 None。
        let s = Favorites::in_memory(Arc::new(media), Arc::new(DenyObject)).unwrap();
        let err = s
            .sticker_pack_create(
                "creator",
                &StickerPackInput {
                    name: "p".into(),
                    license: "cc0-1.0".into(),
                    visibility: String::new(),
                    stickers: vec![StickerInput {
                        media_id: "m2".into(),
                        name: "c".into(),
                    }],
                },
            )
            .await
            .unwrap_err();
        assert!(
            matches!(err, FavError::Forbidden(_)),
            "尺寸未知必须 fail-closed：{err}"
        );
    }

    #[tokio::test]
    async fn sticker_pack_create_rejects_unknown_visibility() {
        let s = svc();
        let err = s
            .sticker_pack_create(
                "creator",
                &StickerPackInput {
                    name: "p".into(),
                    license: "cc0-1.0".into(),
                    visibility: "secret".into(),
                    stickers: vec![StickerInput {
                        media_id: "m1".into(),
                        name: "c".into(),
                    }],
                },
            )
            .await
            .unwrap_err();
        assert!(matches!(err, FavError::BadInput(_)));
    }

    /// 可注入的对象权威 mock：`allow` 控制明确可见性，`fail_storage` 模拟权威存储故障。
    struct MockObjectAuthority {
        allow: bool,
        fail_storage: bool,
        label: String,
    }

    #[async_trait]
    impl ObjectAuthority for MockObjectAuthority {
        async fn visible(
            &self,
            _viewer: &str,
            _kind: &str,
            _source_id: &str,
        ) -> std::result::Result<bool, ContentError> {
            if self.fail_storage {
                Err(storage_content_error())
            } else {
                Ok(self.allow)
            }
        }

        async fn snapshot_label(
            &self,
            _kind: &str,
            _source_id: &str,
        ) -> std::result::Result<String, ContentError> {
            if self.fail_storage {
                Err(storage_content_error())
            } else {
                Ok(self.label.clone())
            }
        }
    }

    /// 用一条必失败的 SQL 构造确定性的 `ContentError::Storage`（不依赖真实磁盘故障）。
    fn storage_content_error() -> ContentError {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        let err = conn
            .execute("SELECT * FROM no_such_table_for_fault_injection", [])
            .unwrap_err();
        ContentError::Storage(err)
    }

    fn object_input() -> ObjectFavoriteInput {
        ObjectFavoriteInput {
            kind: "moment".into(),
            id: "m1".into(),
            snapshot_label: String::new(),
        }
    }

    fn svc_with_objects(objects: Arc<dyn ObjectAuthority>) -> Favorites {
        Favorites::in_memory(Arc::new(InMemoryMedia::default()), objects).unwrap()
    }

    #[tokio::test]
    async fn add_object_visible_false_returns_404_not_success() {
        let s = svc_with_objects(Arc::new(MockObjectAuthority {
            allow: false,
            fail_storage: false,
            label: String::new(),
        }));
        let err = s.add_object("u", &object_input()).await.unwrap_err();
        assert!(matches!(err, FavError::NotFound(_)), "{err:?}");
        assert_eq!(err.status(), 404, "明确不可见必须 404 防探测");
    }

    #[tokio::test]
    async fn add_object_authority_storage_failure_returns_500_not_404() {
        let s = svc_with_objects(Arc::new(MockObjectAuthority {
            allow: false,
            fail_storage: true,
            label: String::new(),
        }));
        let err = s.add_object("u", &object_input()).await.unwrap_err();
        assert!(
            matches!(err, FavError::Storage(_)),
            "权威存储故障必须映射为 Storage(500)，不得被误判成 404: {err:?}"
        );
        assert_eq!(err.status(), 500);
    }

    #[tokio::test]
    async fn add_object_success_uses_authority_snapshot_label() {
        let s = svc_with_objects(Arc::new(MockObjectAuthority {
            allow: true,
            fail_storage: false,
            label: "权威快照标题".into(),
        }));
        let rec = s.add_object("u", &object_input()).await.unwrap();
        assert_eq!(rec.snapshot_label, "权威快照标题");
    }

    #[tokio::test]
    async fn add_object_label_storage_failure_returns_500() {
        let s = svc_with_objects(Arc::new(MockObjectAuthority {
            allow: true,
            fail_storage: true,
            label: String::new(),
        }));
        let err = s.add_object("u", &object_input()).await.unwrap_err();
        assert!(matches!(err, FavError::Storage(_)), "{err:?}");
        assert_eq!(err.status(), 500);
    }
}
