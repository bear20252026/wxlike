//! 视频 id / 分片名 / 档位目录的路径校验，以及产物缺失到 404 的错误映射。

use wxlike_api::{ApiError, ApiResult};

/// Ids are content hashes: anything else is a 404-shaped refusal, decided
/// before any path is joined (same rule as the media store).
pub fn check_id(video_id: &str) -> ApiResult<()> {
    if video_id.len() == wxlike_core::limits::SHA256_HEX_LEN
        && video_id.chars().all(|c| c.is_ascii_hexdigit())
    {
        Ok(())
    } else {
        Err(ApiError::not_found("malformed video id"))
    }
}

/// Segment names come from the playlist ffmpeg wrote: `seg_NNN.ts`（单档老对象）
/// or `720/seg_NNN.ts`（多档，由 `segment_in_rendition` 拼出）。其余一律拒绝，
/// 且在碰文件系统之前拒绝。
pub fn check_segment_name(name: &str) -> ApiResult<()> {
    let parts: Vec<&str> = name.split('/').collect();
    let file_ok = |f: &str| {
        !f.is_empty()
            && f.len() <= 64
            && f.ends_with(".ts")
            && !f.contains("..")
            && f.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
    };
    let ok = match parts.as_slice() {
        [file] => file_ok(file),
        [dir, file] => {
            !dir.is_empty()
                && dir.len() <= 4
                && dir.chars().all(|c| c.is_ascii_digit())
                && file_ok(file)
        }
        _ => false,
    };
    if ok {
        Ok(())
    } else {
        Err(ApiError::not_found("malformed segment name"))
    }
}

/// 档位目录：2–4 位数字（360/720/1080）。
pub fn check_rendition(rendition: &str) -> ApiResult<()> {
    let ok = (2..=4).contains(&rendition.len()) && rendition.chars().all(|c| c.is_ascii_digit());
    if ok {
        Ok(())
    } else {
        Err(ApiError::not_found("malformed rendition"))
    }
}

/// Boolean forms of the validators, for tests and callers that only need a
/// gate (the router handlers use the Result forms for their 404 bodies).
pub fn check_id_ok(video_id: &str) -> bool {
    check_id(video_id).is_ok()
}

pub fn check_segment_ok(name: &str) -> bool {
    check_segment_name(name).is_ok()
}

/// 产物缺失 → 404，其余 → 500。
///
/// **不能靠错误文案判断**。原来的实现是
/// `text.contains("No such file") || text.contains("os error 2")`——那是 Unix 的
/// 说法；Windows 上同一条路径报的是「系统找不到指定的路径。(os error 3)」，
/// 于是"视频不存在"在 Windows 上返回 **500**，客户端看到的是"服务端炸了"
/// 而不是"这条还没转完"。这类 bug 只在另一个平台上现形，本地永远绿。
///
/// 改成看 [`std::io::ErrorKind`]：`anyhow` 的 `chain()` 会遍历 context 链，
/// 所以包了 `.context("read meta for {id}")` 也能找到底下那个 `io::Error`。
pub(super) fn not_found_if_missing(err: anyhow::Error) -> ApiError {
    let missing = err
        .chain()
        .filter_map(|cause| cause.downcast_ref::<std::io::Error>())
        .any(|io| io.kind() == std::io::ErrorKind::NotFound);

    // 完整链只进日志：context 文案可能带磁盘布局信息，404/500 的 body
    // 都给固定一句（审计第 5 轮——此前 404 回显 `{err:#}`）。
    if missing {
        tracing::debug!(error = %format!("{err:#}"), "video artifact missing");
        return ApiError::not_found("no such video artifact");
    }

    tracing::error!(error = %format!("{err:#}"), "video artifact read failed");
    ApiError::internal("video storage failure")
}

