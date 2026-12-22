//! `wxlike_content::favorites` — G05-03 收藏 / 笔记 / 表情包域（favorites-v1）。
//!
//! #682 PR2.2：原独立 `wxlike-favorites` crate 合并进 `wxlike-content` 为本子模块
//! （保留 model/service/http/store/pg_store 文件结构与职责）。服务端挂载仍为
//! `server/src/favorites_mount.rs`（转发 `favorites::http::dispatch`），桥碎片
//! `domains/content.inc` 的 favorite/note/sticker 臂不变。
//!
//! 三条核心不变式（契约 favorites-v1）：
//! 1. 消息收藏是快照（源删不撤）；对象收藏是引用（源删同事务撤权清正文）；
//! 2. 笔记写入带 expected_version，不匹配回 conflict 并附当前版本；autosave 不进历史；
//! 3. 表情包 license 白名单 + 媒体本人上传 + 安装幂等保持用户排序。
//!
//! 所有约束落在 SQLite 唯一索引/事务与服务端权威端口上，不做内存假装。

pub mod error;
pub mod http;
pub mod model;
pub mod pg_dispatch;
pub mod pg_store;
pub mod pg_store_extra;
pub mod service;
pub mod store;

pub use error::{FavError, Result};
pub use http::{dispatch, FAVORITES_ACTIONS};
pub use model::{
    AuthoritativeMessage, DenyMedia, DenyMessage, FavoriteKind, FavoriteRecord, InMemoryMedia,
    InMemoryMessage, InstalledSticker, MediaAuthority, MessageAuthority, MessageAuthorityError,
    MessageFavoriteInput, Note, NoteVersion, ObjectFavoriteInput, Sticker, StickerInput,
    StickerPack, StickerPackInput, STICKER_LICENSE_WHITELIST, STICKER_MAX_BYTES,
    STICKER_MAX_PER_PACK,
};
pub use pg_store::{PgFavoritesError, PgFavoritesStore, PgResult as PgFavoritesResult};
pub use service::{revoke_object_on_conn, DenyObject, Favorites, ObjectAuthority};
