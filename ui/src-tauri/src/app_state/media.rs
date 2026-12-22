//! 媒体上传下载：图片/视频/头像的上传与下载。

use super::*;

impl AppState {
    /// 上传一个对象。`conv_id` 是归属会话（issue #14）：不填就只有上传者能取；
    /// `public` 只给头像这类所有登录用户都要看的资源。
    pub fn upload_media(
        &self,
        bytes: Vec<u8>,
        content_type: &str,
        sha256: Option<&str>,
        conv_id: Option<&str>,
        public: bool,
    ) -> Result<serde_json::Value, String> {
        self.http()
            .upload(&bytes, content_type, sha256, conv_id, public)
    }

    pub fn download_media(&self, media_id: &str, thumb: bool) -> Result<MediaBlob, String> {
        let (bytes, content_type) = self.http().download(media_id, thumb)?;
        Ok(MediaBlob {
            base64: base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &bytes),
            content_type,
        })
    }

    /// Uploads bytes to video-service (P2 minimal: single-res HLS + thumb +
    /// progressive MP4) and returns its ingest reply verbatim.
    pub fn upload_video(&self, bytes: Vec<u8>) -> Result<serde_json::Value, String> {
        let boundary = "wxlike-ui-video-9a2f1";
        let mut body = Vec::with_capacity(bytes.len() + 256);
        let _ = write!(
            body,
            "--{boundary}\r\nContent-Disposition: form-data; name=\"bytes\"; filename=\"video\"\r\nContent-Type: video/mp4\r\n\r\n"
        );
        body.extend_from_slice(&bytes);
        let _ = write!(body, "\r\n--{boundary}--\r\n");

        // ureq 3：`set` → `header`，`send_bytes` → `send`，响应体要显式取 body。
        // 4xx/5xx 不再是错误（`http_status_as_error(false)`），所以自己看 status。
        let mut resp = self
            .http()
            .req_write("POST", "/api/video")
            .header(
                "Content-Type",
                format!("multipart/form-data; boundary={boundary}"),
            )
            .header("Content-Length", body.len().to_string())
            .send(&body)
            .map_err(|e| format!("upload video: {e}"))?;
        if !resp.status().is_success() {
            return Err(wxlike_client::upload_status_error(resp));
        }
        resp.body_mut()
            .read_json::<serde_json::Value>()
            .map_err(|e| format!("upload video decode: {e}"))
    }

    /// Downloads a video-service artifact (`/api/video/{id}/play.mp4` or
    /// `thumb.png`) for the webview. The path allowlist mirrors the server's.
    pub fn download_video(&self, path: &str) -> Result<MediaBlob, String> {
        let ok = path.starts_with("/api/video/")
            && (path.ends_with("/play.mp4") || path.ends_with("/thumb.png"))
            && !path.contains("..");
        if !ok {
            return Err("video path outside /api/video".into());
        }
        let resp = self
            .http()
            .req("GET", path)
            .call()
            .map_err(|e| format!("download video: {e}"))?;
        if resp.status() == http::StatusCode::NOT_FOUND {
            return Err("video not found".to_string());
        }
        if !resp.status().is_success() {
            return Err(wxlike_client::upload_status_error(resp));
        }
        let content_type = wxlike_client::content_type_of(&resp);
        let mut bytes = Vec::new();
        // 3.x 的 BodyReader 没有 read_to_end：先读成 Vec 再展开
        let mut reader = resp.into_body().into_reader();
        let mut chunk = [0u8; 64 * 1024];
        loop {
            match reader.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => bytes.extend_from_slice(&chunk[..n]),
                Err(e) => return Err(format!("video read: {e}")),
            }
        }
        Ok(MediaBlob {
            base64: base64::Engine::encode(&base64::engine::general_purpose::STANDARD, &bytes),
            content_type,
        })
    }

    /// Avatar (P2: 头像接媒体): upload the bytes as media, then point the
    /// profile at the media id. The id is what other clients fetch and render.
    pub fn upload_avatar(&self, bytes: Vec<u8>, content_type: &str) -> Result<String, String> {
        // 头像：所有登录用户都要能看到，所以 purpose 用 avatar。
        let up = self.upload_media(bytes, content_type, None, None, true)?;
        let media_id = up["media_id"]
            .as_str()
            .ok_or("upload returned no media_id")?
            .to_string();
        // #683：必须走 `POST /api/profile/avatar`（domain `set_avatar`）——
        // 这里会校验属主/MIME 并由 media 层登记 Audience::Public 头像引用；
        // 旧的 `PUT /api/profile {avatar}` 只改字符串，不会登记公开引用，
        // 别人拿签名 URL 时会 403。
        self.http().expect_json(
            "POST",
            "/api/profile/avatar",
            Some(&serde_json::json!({ "media_id": media_id })),
        )?;
        Ok(media_id)
    }
}
