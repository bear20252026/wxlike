//! WP-05 media: content-addressed object storage behind a trait, plus HTTP
//! upload/download with `Range`, thumbnails, and hard size/format limits.
//!
//! `media_id` **is** the SHA-256 of the bytes (hex), so storing the same file
//! twice is one write and one row — dedup falls out of the addressing rather
//! than being tracked separately. The id doubles as the lookup key and is
//! validated as 64 hex characters before it is ever joined onto a path, which
//! is what makes `../../etc/passwd` a 404 instead of a directory escape.
//!
//! [`MediaStore`] is the seam: [`LocalDirStore`] serves today, an S3/MinIO
//! implementation would plug in without touching the handlers.
//!
//! **领域层**：本模块只含业务规则与类型，SQL 一律走 [`crate::domain::repo::media`]。

use crate::auth::Authed;
use crate::error::{ApiError, PlatformError, Result};
use crate::Platform;
use async_trait::async_trait;
use axum::extract::multipart::Field;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::io::{Read as _, Seek as _};
use std::path::{Path, PathBuf};
use wxlike_core::secure::constant_time_eq;

use super::repo::media as media_repo;

/// WP-05 A1: uploads larger than this are refused with 413.
pub const MAX_MEDIA_BYTES: usize = 100 * 1024 * 1024;

/// Longest edge of an generated thumbnail.
pub const THUMB_MAX_EDGE: u32 = 256;

/// 触发缩略图解码的源字节上限。超过则跳过缩略图：`image` 解码是 CPU 密集且
/// 会把整幅位图读进内存（解压炸弹可放大数十倍），在 async worker 上同步解码会
/// 阻塞 Tokio；超大图直接不生成缩略图，而不是拖垮执行器/OOM。
pub const THUMB_MAX_SOURCE_BYTES: usize = 32 * 1024 * 1024;

/// One object as read back from storage.
#[derive(Debug)]
pub struct StoredObject {
    pub bytes: Vec<u8>,
    /// Inclusive first byte of this slice.
    pub start: u64,
    /// Inclusive last byte.
    pub end: u64,
    /// Full object length, for `Content-Range`.
    pub total: u64,
    pub content_type: String,
}

#[async_trait]
pub trait MediaStore: Send + Sync + 'static {
    /// Persist the object. `sha_hex` is the content address and the file name.
    async fn put(&self, sha_hex: &str, bytes: &[u8]) -> Result<()>;
    /// Read `bytes[start..=end]` (inclusive), clamped to the object length.
    /// `None` when the object does not exist.
    async fn get(&self, sha_hex: &str, start: u64, end: u64) -> Result<Option<Vec<u8>>>;
    /// Full object length, or `None` when absent.
    async fn size_of(&self, sha_hex: &str) -> Result<Option<u64>>;

    async fn put_thumb(&self, sha_hex: &str, png: &[u8]) -> Result<()>;
    async fn get_thumb(&self, sha_hex: &str) -> Result<Option<Vec<u8>>>;
}

/// Files under `root/{first2}/{sha}`; thumbnail beside it as `{sha}.thumb.png`.
pub struct LocalDirStore {
    root: PathBuf,
}

/// 进程内单调序号，用来给"唯一临时文件名"排队：`pid + seq` 保证同一进程的并发
/// 写者不会共用同一个 `.part` 文件。
static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

impl LocalDirStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// The id is validated *before* any path is built: hex-only, exactly 64
    /// chars. This is the traversal defence, not a filter on top of it.
    fn check_id(sha_hex: &str) -> Result<()> {
        if sha_hex.len() != wxlike_core::limits::SHA256_HEX_LEN
            || !sha_hex.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(PlatformError::BadInput("malformed media id"));
        }
        Ok(())
    }

    fn object_path(&self, sha_hex: &str) -> PathBuf {
        self.root.join(&sha_hex[..2]).join(sha_hex)
    }

    fn thumb_path(&self, sha_hex: &str) -> PathBuf {
        self.root
            .join(&sha_hex[..2])
            .join(format!("{sha_hex}.thumb.png"))
    }
}

#[async_trait]
impl MediaStore for LocalDirStore {
    async fn put(&self, sha_hex: &str, bytes: &[u8]) -> Result<()> {
        Self::check_id(sha_hex)?;
        let path = self.object_path(sha_hex);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // content-addressed: an existing file with this name already holds
        // exactly these bytes, so a rewrite would be pure waste
        if path.exists() {
            return Ok(());
        }
        // 临时文件名必须每写者唯一：内容寻址下同一份字节会被并发上传（两个用户
        // 传同一张图、或同一用户的并发重试）。以前用固定的 `<sha>.part`，两个写者
        // 会互相覆盖同一个临时文件，先 rename 成功、后 rename 撞 ENOENT，接口直接
        // 500 "storage failure"。
        let tmp = path.with_extension(format!(
            "part.{}.{}",
            std::process::id(),
            SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::write(&tmp, bytes)?;
        match std::fs::rename(&tmp, &path) {
            Ok(()) => Ok(()),
            // 并发写者已经把同一份字节搬到最终位置：内容寻址保证内容相同，视作成功。
            Err(_) if path.exists() => {
                let _ = std::fs::remove_file(&tmp);
                Ok(())
            }
            Err(err) => {
                let _ = std::fs::remove_file(&tmp);
                Err(err.into())
            }
        }
    }

    async fn get(&self, sha_hex: &str, start: u64, end: u64) -> Result<Option<Vec<u8>>> {
        Self::check_id(sha_hex)?;
        let path = self.object_path(sha_hex);
        if !path.exists() {
            return Ok(None);
        }
        // **只读请求的那一段**（issue #14）。以前是 `fs::read` 整个文件再切片：
        // 一个 1 KiB 的 Range 会为一个 100 MiB 的对象分配 100 MiB，并发几个
        // 就能把服务端内存打满。这里 seek 到位、按长度读。
        let mut file = std::fs::File::open(&path)?;
        let total = file.metadata()?.len();
        if total == 0 {
            return Ok(Some(Vec::new()));
        }
        let start = start.min(total - 1);
        let end = end.min(total - 1);
        if start > end {
            return Ok(Some(Vec::new()));
        }
        let len = usize::try_from(end - start + 1).unwrap_or(0);
        let mut buf = vec![0u8; len];
        file.seek(std::io::SeekFrom::Start(start))?;
        file.read_exact(&mut buf)?;
        Ok(Some(buf))
    }

    async fn size_of(&self, sha_hex: &str) -> Result<Option<u64>> {
        Self::check_id(sha_hex)?;
        let path = self.object_path(sha_hex);
        match std::fs::metadata(&path) {
            Ok(m) => Ok(Some(m.len())),
            Err(_) => Ok(None),
        }
    }

    async fn put_thumb(&self, sha_hex: &str, png: &[u8]) -> Result<()> {
        Self::check_id(sha_hex)?;
        let path = self.thumb_path(sha_hex);
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // 缩略图同样按内容寻址、同样会被并发写：走同一套"唯一临时名 + 原子 rename"，
        // 避免两个写者互踩半截 PNG。
        let tmp = path.with_extension(format!(
            "thumb.part.{}.{}",
            std::process::id(),
            SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::write(&tmp, png)?;
        match std::fs::rename(&tmp, &path) {
            Ok(()) => Ok(()),
            Err(_) if path.exists() => {
                let _ = std::fs::remove_file(&tmp);
                Ok(())
            }
            Err(err) => {
                let _ = std::fs::remove_file(&tmp);
                Err(err.into())
            }
        }
    }

    async fn get_thumb(&self, sha_hex: &str) -> Result<Option<Vec<u8>>> {
        Self::check_id(sha_hex)?;
        match std::fs::read(self.thumb_path(sha_hex)) {
            Ok(b) => Ok(Some(b)),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err.into()),
        }
    }
}

#[derive(Serialize)]
pub struct UploadReply {
    pub media_id: String,
    pub size: u64,
    pub content_type: String,
    /// False when the object was already present (dedup hit).
    pub newly_stored: bool,
    pub has_thumb: bool,
}

/// PNG / JPEG / GIF / WEBP by magic bytes: the declared part is client input,
/// so it never decides what we serve.
fn sniff(bytes: &[u8]) -> &'static str {
    let head = |n: usize| bytes.get(..n).unwrap_or(&[]);
    if head(8) == b"\x89PNG\r\n\x1a\n" {
        "image/png"
    } else if head(3) == b"\xff\xd8\xff" {
        "image/jpeg"
    } else if head(6) == b"GIF87a" || head(6) == b"GIF89a" {
        "image/gif"
    } else if head(4) == b"RIFF" && bytes.get(8..12) == Some(b"WEBP") {
        "image/webp"
    } else {
        "application/octet-stream"
    }
}

fn is_image(content_type: &str) -> bool {
    content_type.starts_with("image/")
}

/// 缩略图解码的显式资源上限。源字节已被 [`THUMB_MAX_SOURCE_BYTES`] 限制在
/// 32MiB，但解压炸弹可把小文件放大成数十 GB 位图；必须在解码器侧再卡宽/高/
/// 分配字节，超限直接返回 `None`（坏图/炸弹当 opaque object，不崩、不 OOM）。
/// 注意 `image::Limits` 是 `#[non_exhaustive]`，只能从 `default()` 改字段。
const THUMB_DECODE_MAX_WIDTH: u32 = 8192;
const THUMB_DECODE_MAX_HEIGHT: u32 = 8192;
const THUMB_DECODE_MAX_ALLOC: u64 = 256 * 1024 * 1024;

fn thumb_decode_limits() -> image::Limits {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(THUMB_DECODE_MAX_WIDTH);
    limits.max_image_height = Some(THUMB_DECODE_MAX_HEIGHT);
    limits.max_alloc = Some(THUMB_DECODE_MAX_ALLOC);
    limits
}

/// Longest edge scaled down to [`THUMB_MAX_EDGE`]; `None` for anything the
/// decoder cannot read or the resource limits reject (a corrupt/oversized image
/// is an opaque object, not an error).
fn make_thumb(bytes: &[u8]) -> Option<Vec<u8>> {
    // 显式带 Limits 解码：旧实现 `image::load_from_memory` 只走默认 Limits
    // （宽/高无严格上限），解压炸弹可在解码期放大到 OOM。
    let format = image::guess_format(bytes).ok()?;
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), format);
    reader.limits(thumb_decode_limits());
    let img = reader.decode().ok()?;
    let (w, h) = (img.width(), img.height());
    let scaled = if w.max(h) <= THUMB_MAX_EDGE {
        // already small: re-encode as-is so the thumb route still works
        img
    } else {
        img.resize(
            THUMB_MAX_EDGE,
            THUMB_MAX_EDGE,
            image::imageops::FilterType::Triangle,
        )
    };
    let mut out = Vec::new();
    scaled
        .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .ok()?;
    Some(out)
}

/// Parse `Range: bytes=a-b` / `bytes=a-` / `bytes=-suffix`.
/// `None` means "whole object". An unsatisfiable or unparseable range is
/// reported so the handler can answer 416.
pub(crate) fn parse_range(value: Option<&str>, total: u64) -> Option<(u64, u64)> {
    let spec = value?.strip_prefix("bytes=")?;
    if total == 0 {
        return Some((0, 0));
    }
    let last = total - 1;
    let (first_s, last_s) = spec.split_once('-')?;
    if first_s.is_empty() {
        // suffix form: last N bytes
        let n: u64 = last_s.trim().parse().ok()?;
        if n == 0 {
            return None;
        }
        let start = last.saturating_sub(n - 1);
        return Some((start, last));
    }
    let start: u64 = first_s.trim().parse().ok()?;
    if start > last {
        return None;
    }
    let end = if last_s.trim().is_empty() {
        last
    } else {
        let e: u64 = last_s.trim().parse().ok()?;
        e.min(last)
    };
    // 显式 `bytes=50-40`（end < start）必须判为不可满足，不能返回倒置区间让
    // 下游 `start..=end` 静默空切片或下溢。
    if end < start {
        return None;
    }
    Some((start, end))
}

impl Platform {
    /// Stores one object, dedup by content address. Validates the client's
    /// declared digest when it supplied one (WP-05 A3).
    pub async fn store_media(
        &self,
        bytes: Vec<u8>,
        declared_sha: Option<&str>,
        uploader: &str,
        conv_id: Option<&str>,
        public: bool,
    ) -> Result<UploadReply> {
        let sha_hex = self.media_digest(&bytes, declared_sha)?;
        let size = bytes.len() as u64;
        let (content_type, existed, has_thumb) = self.put_media_object(&bytes, &sha_hex).await?;

        // ADR-28: 媒体行这条 INSERT 已搬到 blocking 池；前面的 `store.*().await`
        // 仍是真异步 IO，故意不包进来，避免把网络 IO 塞进 SQLite 临界区。
        let conv_id = conv_id.unwrap_or_default().to_owned();
        let uploader = uploader.to_owned();
        let now = wxlike_core::types::now_ms() as i64;
        let media_id = sha_hex.clone();
        let reply_content_type = content_type.clone();
        self.db()
            .offload_port(move |port| {
                media_repo::insert(
                    port,
                    &media_repo::MediaInsertInput {
                        dialect: port.dialect(),
                        id: &sha_hex,
                        size: size as i64,
                        content_type: &content_type,
                        uploader: &uploader,
                        conv_id: &conv_id,
                        public,
                        has_thumb,
                        now,
                    },
                )
            })
            .await?;

        Ok(UploadReply {
            media_id,
            size,
            content_type: reply_content_type,
            newly_stored: !existed,
            has_thumb,
        })
    }

    /// 上传前置校验 + 内容摘要。放在一处，避免“先校验后计算”的顺序在
    /// 调用点分叉。
    fn media_digest(&self, bytes: &[u8], declared_sha: Option<&str>) -> Result<String> {
        if bytes.is_empty() {
            return Err(PlatformError::BadInput("empty upload"));
        }
        if bytes.len() > self.options().max_media_bytes {
            return Err(PlatformError::PayloadTooLarge);
        }
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        let sha_hex = hex::encode(hasher.finalize());
        if let Some(declared) = declared_sha {
            let declared = declared.trim().to_ascii_lowercase();
            if declared != sha_hex {
                return Err(PlatformError::BadInput("sha256 does not match content"));
            }
        }
        Ok(sha_hex)
    }

    /// 内容寻址写对象仓：去重检查、原图、类型嗅探、缩略图。返回值里的
    /// `existed` 是“写之前已在仓里”，供 `newly_stored` 判定。
    async fn put_media_object(&self, bytes: &[u8], sha_hex: &str) -> Result<(String, bool, bool)> {
        let store = self.media_store();
        let existed = store.size_of(sha_hex).await?.is_some();
        store.put(sha_hex, bytes).await?;
        let content_type = sniff(bytes).to_string();
        let has_thumb = if is_image(&content_type) && bytes.len() <= THUMB_MAX_SOURCE_BYTES {
            // 解码/缩放/PNG 编码是 CPU 密集且整幅进内存：丢到 blocking 池，
            // 不阻塞 Tokio worker；输入已按阈值有界（见 THUMB_MAX_SOURCE_BYTES）。
            let owned = bytes.to_vec();
            let thumb = tokio::task::spawn_blocking(move || make_thumb(&owned))
                .await
                .map_err(|err| PlatformError::Storage(format!("thumbnail task panicked: {err}")))?;
            match thumb {
                Some(png) => {
                    store.put_thumb(sha_hex, &png).await?;
                    true
                }
                None => false,
            }
        } else {
            false
        };
        Ok((content_type, existed, has_thumb))
    }

    /// 这个用户能不能读这个会话（直聊看 id 两半，群看成员表）。
    ///
    /// 与 `server::authorize_conv` 同一条规则，放在这里是因为媒体下载也要用；
    /// 两份实现迟早会漂移，所以 server 那边改成调它。
    pub(crate) fn may_read_conv(&self, user_id: &str, conv_id: &str) -> bool {
        if let Some(rest) = conv_id.strip_prefix("d-") {
            let mut parts = rest.split('~');
            let (Some(a), Some(b), None) = (parts.next(), parts.next(), parts.next()) else {
                return false;
            };
            return a == user_id || b == user_id;
        }
        self.is_member(conv_id, user_id).unwrap_or(false)
    }

    /// 媒体归属：`(uploader, conv_id)`。`None` = 没这条记录。
    fn media_owner(&self, media_id: &str) -> Result<Option<(String, String, bool)>> {
        let c = self.db().acquire();
        media_repo::owner(&c, media_id)
    }

    /// 这个用户能不能下载这条媒体（issue #14）。
    ///
    /// **内容地址不是权限**：`media_id` 是 SHA-256，知道文件就能算出来，
    /// 日志/转发也会泄露它。所以判据只有两条：
    /// 1. 上传者本人；
    /// 2. 媒体挂着的会话的成员（没挂会话 = 只有上传者）。
    pub fn may_read_media(&self, media_id: &str, user_id: &str) -> Result<bool> {
        let Some((uploader, conv_id, public)) = self.media_owner(media_id)? else {
            return Ok(false);
        };
        // 公开资源（头像）：登录用户都能看，但**仍要登录**——匿名枚举不做
        if public {
            return Ok(true);
        }
        if uploader == user_id {
            return Ok(true);
        }
        if conv_id.is_empty() {
            return Ok(false);
        }
        Ok(self.may_read_conv(user_id, &conv_id))
    }

    /// 签一条短期下载链接（给带不了 `Authorization` 的消费者）。
    pub fn sign_media_url(&self, media_id: &str, ttl_ms: u64) -> (String, u64) {
        let exp = wxlike_core::types::now_ms() + ttl_ms;
        let sig = self.media_sig(media_id, exp);
        (format!("/api/media/{media_id}?exp={exp}&sig={sig}"), exp)
    }

    /// 校验签名。过期或签名不对都返回 `false`（不区分，别给探测者信息）。
    pub fn verify_media_sig(&self, media_id: &str, exp: u64, sig: &str) -> bool {
        if exp < wxlike_core::types::now_ms() {
            return false;
        }
        constant_time_eq(sig.as_bytes(), self.media_sig(media_id, exp).as_bytes())
    }

    fn media_sig(&self, media_id: &str, exp: u64) -> String {
        use hmac::Mac as _;
        let Ok(mut mac) =
            hmac::Hmac::<Sha256>::new_from_slice(self.options().media_signing_key.as_bytes())
        else {
            // HMAC 接受任意长度密钥；不可达错误按空签名 fail-closed。
            return String::new();
        };
        mac.update(format!("{media_id}:{exp}").as_bytes());
        hex::encode(mac.finalize().into_bytes())
    }

    pub(crate) fn media_meta(&self, media_id: &str) -> Result<Option<(u64, String, bool)>> {
        let c = self.db().acquire();
        media_repo::meta(&c, media_id)
    }

    /// The object store this platform writes through.
    pub fn media_store(&self) -> std::sync::Arc<dyn MediaStore> {
        self.media
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Swap the backing store (tests use a temp dir; MinIO/S3 later).
    pub fn set_media_store(&self, store: std::sync::Arc<dyn MediaStore>) {
        let mut guard = self
            .media
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = store;
    }
}

pub(crate) async fn read_field(field: Field<'_>) -> std::result::Result<Vec<u8>, ApiError> {
    field.bytes().await.map(|b| b.to_vec()).map_err(|err| {
        let text = format!("{err}");
        if text.contains("length") || text.contains("limit") {
            ApiError::new(StatusCode::PAYLOAD_TOO_LARGE, "media too large")
        } else {
            ApiError::new(StatusCode::BAD_REQUEST, format!("unreadable field: {err}"))
        }
    })
}

#[derive(Serialize)]
pub struct SignedUrl {
    pub url: String,
    /// 过期时间（ms，epoch）。
    pub expires_at: u64,
}

/// 签名链接默认有效期：5 分钟。够浏览器把一张图画出来，不够被转发收藏。
pub const MEDIA_URL_DEFAULT_TTL_SECS: u64 = 5 * 60;

/// 上限 1 小时：再长就接近"永久公开链接"了。
pub const MEDIA_URL_MAX_TTL_SECS: u64 = 60 * 60;

/// 下载授权：签名 URL 或"登录 + 归属"。返回 `Some(Response)` = 已经决定拒绝。
///
/// 两条凭据二选一：
/// 1. **短期签名**——浏览器 `<img>` 带不了 `Authorization`；
/// 2. **会话令牌 + 归属**——上传者本人，或媒体所属会话的成员。
///
/// 内容地址（SHA-256）不是权限：知道文件就能算出 id，日志与转发也会泄露它。
pub(crate) fn authorize_download(
    platform: &Platform,
    media_id: &str,
    headers: &axum::http::HeaderMap,
    q: &DownloadQuery,
) -> Option<Response> {
    let signed = match (q.exp, q.sig.as_deref()) {
        (Some(exp), Some(sig)) => platform.verify_media_sig(media_id, exp, sig),
        _ => false,
    };
    if signed {
        return None;
    }
    let caller =
        Authed::bearer_from(headers).and_then(|token| platform.lookup_token(token).ok().flatten());
    let Some(caller) = caller else {
        return Some(
            ApiError::new(StatusCode::UNAUTHORIZED, "需要登录或有效的签名链接").into_response(),
        );
    };
    match platform.may_read_media(media_id, &caller) {
        Ok(true) => None,
        // 别人的附件一律 404：403 等于确认"这个 id 存在"
        Ok(false) => Some(StatusCode::NOT_FOUND.into_response()),
        Err(err) => Some(ApiError::from(err).into_response()),
    }
}

/// Where media files live by default (`WXLIKE_MEDIA_DIR`).
pub fn default_media_dir() -> PathBuf {
    std::env::var("WXLIKE_MEDIA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| Path::new("data").join("media"))
}

#[derive(serde::Deserialize, Default)]
pub struct DownloadQuery {
    #[serde(default)]
    pub(crate) thumb: Option<u8>,
    /// 签名 URL 的过期时间（ms，epoch）。与 `sig` 成对出现。
    #[serde(default)]
    pub(crate) exp: Option<u64>,
    /// `hex(HMAC-SHA256(key, "<media_id>:<exp>"))`
    #[serde(default)]
    pub(crate) sig: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// 同一份字节被并发上传（两个用户传同一张图、或客户端并发重试）时，
    /// `put` 不能让任何一个写者失败：临时文件必须每写者唯一，rename 撞到
    /// 已存在的最终对象时按"内容寻址、字节相同"视作成功。
    ///
    /// 回归的是 CI coverage 里 `friends_list_is_enriched_and_never_includes_phone`
    /// 的 `storage failure`：多个测试进程共用 `data/media` 且写同一 sha，
    /// 固定 `<sha>.part` 会被互相截断，先 rename 成功、后 rename ENOENT。
    #[tokio::test]
    async fn concurrent_put_of_the_same_bytes_never_fails() {
        let dir = std::env::temp_dir().join(format!("wxlike-media-race-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Arc::new(LocalDirStore::new(&dir));
        let bytes = vec![0xAB_u8; 4096];
        let mut hasher = Sha256::new();
        hasher.update(&bytes);
        let sha = format!("{:x}", hasher.finalize());

        let mut tasks = Vec::new();
        for _ in 0..16 {
            let store = Arc::clone(&store);
            let sha = sha.clone();
            let bytes = bytes.clone();
            tasks.push(tokio::spawn(async move { store.put(&sha, &bytes).await }));
        }
        for task in tasks {
            task.await
                .expect("join")
                .expect("concurrent put of identical bytes must not fail");
        }

        let read = store
            .get(&sha, 0, u64::MAX)
            .await
            .expect("get")
            .expect("object must exist");
        assert_eq!(read, bytes, "最终对象必须是完整字节，不能是被截断的半截");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parse_range_rejects_inverted_and_overflowing_spans() {
        // 正常区间
        assert_eq!(parse_range(Some("bytes=0-99"), 100), Some((0, 99)));
        assert_eq!(parse_range(Some("bytes=50-"), 100), Some((50, 99)));
        assert_eq!(parse_range(Some("bytes=-20"), 100), Some((80, 99)));
        // 末端超过 total 时截断到 last，不溢出
        assert_eq!(
            parse_range(Some("bytes=0-18446744073709551615"), 100),
            Some((0, 99))
        );
        // 后缀长度超过 total 时饱和到 0，不发生减法下溢
        assert_eq!(
            parse_range(Some("bytes=-18446744073709551615"), 100),
            Some((0, 99))
        );
        // start 越界
        assert_eq!(parse_range(Some("bytes=100-"), 100), None);
        assert_eq!(parse_range(Some("bytes=18446744073709551615-"), 100), None);
        // 倒置区间（start > end）必须判不可满足，不能返回 (50,40)
        assert_eq!(parse_range(Some("bytes=50-40"), 100), None);
        assert_eq!(parse_range(Some("bytes=10-5"), 100), None);
        // 非法/空后缀
        assert_eq!(parse_range(Some("bytes=-0"), 100), None);
        assert_eq!(parse_range(Some("bytes=abc"), 100), None);
        assert_eq!(parse_range(Some("bytes=0-"), 0), Some((0, 0)));
        assert_eq!(parse_range(None, 100), None);
    }

    #[test]
    fn make_thumb_small_png_returns_encoded_png() {
        let img = image::RgbaImage::from_pixel(8, 8, image::Rgba([255, 0, 0, 255]));
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let thumb = make_thumb(&png).expect("小图必须正常生成缩略图");
        let decoded = image::load_from_memory(&thumb).expect("缩略图必须是合法 PNG");
        assert!(
            decoded.width() <= THUMB_MAX_EDGE && decoded.height() <= THUMB_MAX_EDGE,
            "缩略图长边不得超过 {THUMB_MAX_EDGE}"
        );
    }

    #[test]
    fn make_thumb_rejects_oversized_declared_dimensions() {
        // 只构造 PNG 签名 + IHDR（声明 100000x100000）+ 正确 CRC，不含真实像素
        // 数据：解码器必须在分配位图前被显式 limits 拒绝，返回 None 而不是 OOM/panic。
        let png = crafted_png_with_dimensions(100_000, 100_000);
        assert!(
            make_thumb(&png).is_none(),
            "超大声明尺寸的解压炸弹必须被拒绝"
        );
    }

    #[test]
    fn thumb_decode_limits_are_explicit_and_stricter_than_default() {
        let limits = thumb_decode_limits();
        assert_eq!(limits.max_image_width, Some(THUMB_DECODE_MAX_WIDTH));
        assert_eq!(limits.max_image_height, Some(THUMB_DECODE_MAX_HEIGHT));
        assert_eq!(limits.max_alloc, Some(THUMB_DECODE_MAX_ALLOC));
        // 配置函数本身必须在分配前拒绝超大尺寸、放行合法尺寸。
        assert!(limits.check_dimensions(100_000, 100_000).is_err());
        assert!(limits
            .check_dimensions(THUMB_DECODE_MAX_WIDTH, THUMB_DECODE_MAX_HEIGHT)
            .is_ok());
        // 旧实现 `image::load_from_memory` 走 `Limits::default()`：宽/高没有严格
        // 上限（仅 512MiB 分配），本修复显式补上宽高与更紧的分配上限。
        let default = image::Limits::default();
        assert!(default.max_image_width.is_none());
        assert!(default.max_image_height.is_none());
        assert!(limits.max_alloc.unwrap() < default.max_alloc.unwrap());
    }

    /// 构造仅含 IHDR/IEND 的最小 PNG（CRC 正确），用于声明超大尺寸而不分配像素。
    fn crafted_png_with_dimensions(width: u32, height: u32) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&width.to_be_bytes());
        ihdr.extend_from_slice(&height.to_be_bytes());
        ihdr.extend_from_slice(&[8u8, 6, 0, 0, 0]); // 8-bit RGBA
        out.extend_from_slice(&png_chunk(b"IHDR", &ihdr));
        out.extend_from_slice(&png_chunk(b"IEND", &[]));
        out
    }

    fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut chunk = Vec::new();
        chunk.extend_from_slice(&(data.len() as u32).to_be_bytes());
        chunk.extend_from_slice(kind);
        chunk.extend_from_slice(data);
        chunk.extend_from_slice(&png_crc32(kind, data).to_be_bytes());
        chunk
    }

    fn png_crc32(kind: &[u8], data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFFu32;
        for byte in kind.iter().chain(data) {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = if crc & 1 != 0 {
                    0xEDB8_8320 ^ (crc >> 1)
                } else {
                    crc >> 1
                };
            }
        }
        !crc
    }
}
