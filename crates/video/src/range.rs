//! E1 之一：`Range` 请求支持。
//!
//! `play.mp4` 之前整文件返回：`<video>` 一拖进度条就得重拉整个文件，或者干脆
//! 不让 seek（媒体元素对没有 `Accept-Ranges` 的响应普遍不做拖动）。这一层把
//! `bytes=a-b` / `bytes=a-` / `bytes=-N` 翻译成闭区间，只读请求那一段。
//!
//! **语义与 `crates/platform/src/media.rs` 的 `parse_range` 对齐**（同仓库参照
//! 重写，不是照搬代码：Zone E 的所有权只到 `crates/video/**`，platform 是热点
//! 文件）。两份应当合并进 `crates/core`，这条已写进 PR 交集成方。

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use anyhow::Context as _;
use axum::body::Body;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_util::io::ReaderStream;
use wxlike_api::ApiError;

/// 流式响应的读盘分块大小：内存占用与文件大小解耦，不再整文件进内存。
pub const STREAM_CHUNK_BYTES: usize = 64 * 1024;
/// 同步 [`read_range`] 单次允许的最大切片字节数（fail-closed 上限）。
/// HTTP 流式路径不受此限——它按 [`STREAM_CHUNK_BYTES`] 分块、用 `take(len)`
/// 严格封顶，不整段缓冲；这个上限只约束仍返回 `Vec<u8>` 的同步辅助函数。
pub const MAX_RANGE_READ_BYTES: u64 = 512 * 1024 * 1024;

/// 闭区间字节范围（保证 `start <= end`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteRange {
    pub start: u64,
    /// 闭区间末尾，含。
    pub end: u64,
}

impl ByteRange {
    /// 区间字节数（合法区间恒 ≥ 1）。
    pub fn byte_count(&self) -> u64 {
        self.end - self.start + 1
    }
}

/// 一个 `Range` 头的处理结论。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Served {
    /// 整体返回（没有 Range 头，或请求恰好覆盖全文件）→ 200。
    Whole { total: u64 },
    /// 部分返回 → 206 + `Content-Range`。
    Partial { range: ByteRange, total: u64 },
    /// 带了 Range 头但不可满足/无法解析 → 416 + `Content-Range: bytes */total`。
    Unsatisfiable { total: u64 },
}

/// 解析 `Range: bytes=a-b` / `bytes=a-` / `bytes=-suffix`，夹到 `[0, total)`。
///
/// `None` = 没有可用单区间（语法错误、不可满足、多区间）。返回的整体区间由
/// [`serve_range`] 折算成 200，这一层只负责"哪些字节"。
pub fn parse_range(value: &str, total: u64) -> Option<ByteRange> {
    let spec = value.strip_prefix("bytes=")?;
    if total == 0 {
        return None;
    }
    // 多区间不实现（与 platform 的媒体下载同一取舍：解析不了就是不可满足）
    if spec.contains(',') {
        return None;
    }
    let last = total - 1;
    let (first_s, last_s) = spec.split_once('-')?;
    let first_s = first_s.trim();
    let last_s = last_s.trim();
    if first_s.is_empty() {
        // 后缀形式：最后 N 个字节
        let n: u64 = last_s.parse().ok()?;
        if n == 0 {
            return None;
        }
        return Some(ByteRange {
            start: last.saturating_sub(n - 1),
            end: last,
        });
    }
    let start: u64 = first_s.parse().ok()?;
    if start > last {
        return None;
    }
    let end = if last_s.is_empty() {
        last
    } else {
        last_s.parse::<u64>().ok()?.min(last)
    };
    if end < start {
        return None;
    }
    Some(ByteRange { start, end })
}

/// 决定该回 200、206 还是 416。
///
/// 空文件永远整体返回：给 0 字节 body 发 206 会让播放器以为拿到了某段，
/// 结果什么都解不出来——那是比 416 更难查的坏。
pub fn serve_range(header_value: Option<&str>, total: u64) -> Served {
    let Some(value) = header_value else {
        return Served::Whole { total };
    };
    if total == 0 {
        return Served::Whole { total };
    }
    match parse_range(value, total) {
        None => Served::Unsatisfiable { total },
        Some(range) if range.start == 0 && range.end + 1 == total => Served::Whole { total },
        Some(range) => Served::Partial { range, total },
    }
}

/// 只读 `[start..=end]`，分块读取且有硬上限，不做无界 `read_to_end`。
///
/// 这是返回 `Vec<u8>` 的同步辅助（单测/非 HTTP 调用方用）；HTTP 响应面走
/// `respond_with_range` 的 `ReaderStream` 真流式路径，不经过这里。超过
/// [`MAX_RANGE_READ_BYTES`] 的切片在打开文件/分配前直接拒绝，避免一次性分配
/// 超大缓冲。
pub fn read_range(path: &Path, range: ByteRange) -> anyhow::Result<Vec<u8>> {
    let want = range.byte_count();
    anyhow::ensure!(
        want <= MAX_RANGE_READ_BYTES,
        "range {want} bytes exceeds bounded read limit {MAX_RANGE_READ_BYTES}"
    );
    let mut file = std::fs::File::open(path).with_context(|| format!("open {}", path.display()))?;
    file.seek(SeekFrom::Start(range.start))?;
    let mut buf = Vec::with_capacity(want.min(STREAM_CHUNK_BYTES as u64) as usize);
    let mut chunk = vec![0u8; STREAM_CHUNK_BYTES];
    let mut remaining = want;
    while remaining > 0 {
        let to_read = remaining.min(STREAM_CHUNK_BYTES as u64) as usize;
        let n = file.read(&mut chunk[..to_read])?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        remaining = remaining.saturating_sub(n as u64);
    }
    anyhow::ensure!(
        remaining == 0,
        "short read on {}: asked {want} at {}, got {}",
        path.display(),
        range.start,
        want - remaining
    );
    Ok(buf)
}

/// 带 `Range` 的文件响应：200/206/416/404 都在这一处决定。
///
/// 真流式：`tokio_util::io::ReaderStream` 按 [`STREAM_CHUNK_BYTES`] 分块读盘，
/// `file.take(len)` 把单次响应严格封顶在请求区间内，整文件/大切片都不会一次性
/// 进内存。handler 直接 `.await`（`serve_file` 不再包 `spawn_blocking`）。
pub async fn respond_with_range(
    path: &Path,
    content_type: &'static str,
    headers: &HeaderMap,
) -> Response {
    let total = match tokio::fs::metadata(path).await {
        Ok(meta) => meta.len(),
        Err(_) => return missing(),
    };
    let range_header = headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    match serve_range(range_header.as_deref(), total) {
        Served::Unsatisfiable { total } => unsatisfiable_response(total),
        Served::Whole { total } => {
            stream_file(path, content_type, 0, total, total, StatusCode::OK, None).await
        }
        Served::Partial { range, total } => {
            stream_file(
                path,
                content_type,
                range.start,
                range.byte_count(),
                total,
                StatusCode::PARTIAL_CONTENT,
                Some(range),
            )
            .await
        }
    }
}

/// 打开文件、seek 到起点、按 `len` 封顶并以分块流返回 200/206。
///
/// 打开/seek 失败统一 404（与旧实现"读不到就 missing"一致）；响应头在流开始前
/// 一次性写好，`Content-Length` 取精确区间长度，`Content-Range` 仅 206 携带。
async fn stream_file(
    path: &Path,
    content_type: &'static str,
    start: u64,
    len: u64,
    total: u64,
    status: StatusCode,
    range: Option<ByteRange>,
) -> Response {
    let mut file = match tokio::fs::File::open(path).await {
        Ok(file) => file,
        Err(_) => return missing(),
    };
    if start > 0 && file.seek(SeekFrom::Start(start)).await.is_err() {
        return missing();
    }
    // take(len)：metadata 之后文件即使增长，也最多读出请求的 len 字节。
    let reader = file.take(len);
    let stream = ReaderStream::with_capacity(reader, STREAM_CHUNK_BYTES);
    let mut builder = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, len);
    if let Some(range) = range {
        builder = builder.header(
            header::CONTENT_RANGE,
            format!("bytes {}-{}/{}", range.start, range.end, total),
        );
    }
    match builder.body(Body::from_stream(stream)) {
        Ok(response) => response,
        Err(_) => missing(),
    }
}

fn unsatisfiable_response(total: u64) -> Response {
    (
        StatusCode::RANGE_NOT_SATISFIABLE,
        [(header::CONTENT_RANGE, format!("bytes */{total}"))],
    )
        .into_response()
}

/// 缺失对象一律 404（与媒体下载同一个形状）。
///
/// 以前这里手拼 `r#"{"error":"..."}"#`：形状对，但**契约是硬编码字符串**——
/// 改一个键名就得回来改字面量，而且没人保证它和平台的错误体一致。
/// 现在走 `ApiError`，一份定义。
fn missing() -> Response {
    ApiError::not_found("no such video artifact").into_response()
}
