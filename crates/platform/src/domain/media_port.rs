//! #683 媒体资产端口：platform 域需要的头像校验与账号导出产物存储。
//!
//! 依赖方向：`wxlike-platform` **不依赖** `wxlike-media`（media 是 feature crate，
//! 由 server 组合根装配）。server 用 `wxlike_media::MediaService` 实现本端口，
//! 经 [`crate::Platform::set_media_asset_port`] 注入；未注入时头像设置与账号
//! 导出产物读写一律 fail-closed（显式错误，不静默降级到本地旧目录）。
//!
//! 旧实现（`domain/media.rs` + `domain/repo/media.rs` + `facade/media.rs` +
//! `platform/src/media.rs` 四条旧 `/api/media` REST 链）已在 #683 删除：
//! * 头像：上传走 `/api/v1/uploads` 会话分片，`set_avatar` 经本端口校验
//!   属主 / MIME，并由 media 管线登记 `Audience::Public` 头像引用（替代旧
//!   `media.public=1` 的全员可读）；
//! * 账号导出产物：内容寻址（sha256）字节经本端口落到统一 media 对象根，
//!   下载授权仍由 platform 单次能力 token（`take_export_download`）把关。

use async_trait::async_trait;

use crate::error::PlatformError;

/// 头像对象校验通过后的元数据。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AvatarAsset {
    pub object_id: String,
    pub mime: String,
    pub size: u64,
}

/// 媒体资产端口的受控错误：映射到稳定的 [`PlatformError`] 分类，
/// 不把底层文件系统 / SQL 细节跨边界回显。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaAssetError {
    /// 对象不存在或已删除（不区分"不存在"与"无权"以外的探测）。
    NotFound,
    /// 对象属主不是当前用户。
    Forbidden,
    /// MIME 不是 `image/*` 等输入不合法。
    BadInput,
    /// 媒体存储依赖暂时不可用（可重试，503）。
    Unavailable,
    /// 端口未装配或内部状态错误（500，不应被当作可重试的依赖故障）。
    NotWired,
}

impl MediaAssetError {
    pub fn into_platform(self) -> PlatformError {
        match self {
            Self::NotFound => PlatformError::NotFound,
            Self::Forbidden => PlatformError::Forbidden,
            Self::BadInput => PlatformError::BadInput("media content type not allowed"),
            Self::Unavailable => PlatformError::Unavailable("media storage unreachable"),
            Self::NotWired => PlatformError::Internal("media asset port not wired".to_string()),
        }
    }
}

/// platform 域对统一 media 管线的窄端口。
///
/// 端口方法全为 async：底层 `wxlike_media::MediaService` 已是原生 async 端口，
/// 调用方（`set_avatar` / 账号作业）直接 `.await`，不再经同步桥或 blocking pool 包装。
#[async_trait]
pub trait MediaAssetPort: Send + Sync {
    /// 校验对象存在且归属 `owner`；`require_image=true` 时额外要求 MIME 为
    /// `image/*`。只读，不写任何引用（状态背景 / 视频状态等场景使用）。
    async fn verify_object(
        &self,
        owner: &str,
        object_id: &str,
        require_image: bool,
    ) -> Result<AvatarAsset, MediaAssetError>;

    /// 只读图片校验（状态背景 / 图片状态）。
    async fn verify_image(
        &self,
        owner: &str,
        object_id: &str,
    ) -> Result<AvatarAsset, MediaAssetError> {
        self.verify_object(owner, object_id, true).await
    }

    /// 校验头像对象：在图片校验基础上，由实现方确保头像公开引用已登记
    /// （好友经 access→签名 URL 可读，替代旧 `media.public=1`）。
    async fn verify_avatar(
        &self,
        owner: &str,
        object_id: &str,
    ) -> Result<AvatarAsset, MediaAssetError>;

    /// 写入内容寻址的账号导出产物（`key` = 产物 zip 的 sha256 hex），返回字节数。
    async fn put_artifact(&self, key: &str, bytes: &[u8]) -> Result<u64, MediaAssetError>;

    /// 读取账号导出产物；对象不存在返回 `Ok(None)`。
    async fn get_artifact(&self, key: &str) -> Result<Option<Vec<u8>>, MediaAssetError>;
}
