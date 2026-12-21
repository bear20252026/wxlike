//! `wxlike-favorites` — G05-03 收藏 / 笔记 / 表情包域（favorites-v1）。
//!
//! 独立 feature crate（G00 纯拆分波次）。当前**未加入**根 workspace members，
//! 注册动作（workspace member、`server/src/favorites_mount.rs`、桥碎片
//! `domains/content.inc` 的 favorite/note/sticker 臂）见
//! `integration-requests/G05/G05-registration-round2.yaml`。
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
pub mod pg_store;
pub mod service;
pub mod store;

pub use error::{FavError, Result};
pub use http::{dispatch, FAVORITES_ACTIONS};
pub use model::{
    AuthoritativeMessage, DenyMedia, DenyMessage, FavoriteKind, FavoriteRecord, InMemoryMedia,
    InMemoryMessage, InstalledSticker, MediaAuthority, MessageAuthority, MessageFavoriteInput,
    Note, NoteVersion, ObjectFavoriteInput, Sticker, StickerInput, StickerPack, StickerPackInput,
    STICKER_LICENSE_WHITELIST, STICKER_MAX_BYTES, STICKER_MAX_PER_PACK,
};
pub use pg_store::{PgFavoritesError, PgFavoritesStore, PgResult as PgFavoritesResult};
pub use service::{revoke_object_on_conn, DenyObject, Favorites, ObjectAuthority};
