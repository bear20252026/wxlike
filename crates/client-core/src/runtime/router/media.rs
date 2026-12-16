//! 媒体与上传面（video.*/media.*）路由表（从 `runtime/router.rs` 按协议族拆分；条目文本与顺序保持等价）。
//!
//! 路由匹配只按 `id` 查找，族内顺序不影响行为；`ROUTES` 由 `mod.rs` 汇总。

use super::Route;
use crate::ports::HttpMethod;

pub(super) const MEDIA_ROUTES: &[Route] = &[
    Route {
        id: "video.select",
        method: HttpMethod::Get,
        path: "/api/video/{video_id}/select?kbps={kbps}",
        body: &[],
    },
    Route {
        id: "video.stats",
        method: HttpMethod::Get,
        path: "/api/video/{video_id}/stats",
        body: &[],
    },
    Route {
        id: "video.job.get",
        method: HttpMethod::Get,
        path: "/api/video/jobs/{job_id}",
        body: &[],
    },
    Route {
        id: "media.files.list",
        method: HttpMethod::Get,
        path: "/api/v1/files",
        body: &[],
    },
    Route {
        id: "media.upload.get",
        method: HttpMethod::Get,
        path: "/api/v1/uploads/{upload_id}",
        body: &[],
    },
    Route {
        id: "video.job.retry",
        method: HttpMethod::Post,
        path: "/api/video/jobs/{job_id}/retry",
        body: &[],
    },
    Route {
        id: "video.view.report",
        method: HttpMethod::Post,
        path: "/api/video/{video_id}/view",
        body: &[
            "viewer",
            "watched_ms",
            "position_ms",
            "completed",
            "session_id",
        ],
    },
    Route {
        id: "media.upload.start",
        method: HttpMethod::Post,
        path: "/api/v1/uploads",
        body: &["purpose", "name", "size", "mime", "digest"],
    },
    Route {
        id: "media.upload.complete",
        method: HttpMethod::Post,
        path: "/api/v1/uploads/{upload_id}/complete",
        body: &["digest"],
    },
    Route {
        id: "media.upload.cancel",
        method: HttpMethod::Post,
        path: "/api/v1/uploads/{upload_id}/cancel",
        body: &[],
    },
    Route {
        id: "media.object.access",
        method: HttpMethod::Post,
        path: "/api/v1/objects/{object_id}/access",
        body: &[],
    },
    Route {
        id: "media.object.revoke",
        method: HttpMethod::Post,
        path: "/api/v1/objects/{object_id}/revoke",
        body: &[],
    },
];
