//! 上传字段的临时落盘与流式分块：multipart 字段边读边写，超限即中止。

use std::path::{Path, PathBuf};

use anyhow::Context as _;
use axum::extract::multipart::Field;
use tokio::io::AsyncWriteExt as _;

/// Upload cap for the video endpoint: 500 MB, generous for a research VOD
/// service but bounded so a bad client cannot stream forever.
pub const MAX_VIDEO_BYTES: usize = 500 * 1024 * 1024;

/// 上传字段的临时落盘文件。Drop 时尽量删除：成功路径由调用方移交到
/// pending/对象目录，失败路径不能把半个 500 MiB 的 body 留在磁盘上。
pub(crate) struct UploadTemp {
    path: PathBuf,
}

impl UploadTemp {
    /// 在视频根目录下创建一个唯一的新文件。`create_new` 让并发上传不会
    /// 互相覆盖；路径只由服务端生成，不接受客户端文件名。
    pub(crate) fn new_file(root: &Path, prefix: &str) -> anyhow::Result<(Self, std::fs::File)> {
        std::fs::create_dir_all(root)
            .with_context(|| format!("create upload temp root {}", root.display()))?;
        for _ in 0..16 {
            let path = root.join(format!(".{prefix}-{:016x}.part", rand::random::<u64>()));
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(file) => return Ok((Self { path }, file)),
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(err) => {
                    return Err(err)
                        .with_context(|| format!("create upload temp {}", path.display()))
                }
            }
        }
        anyhow::bail!("could not allocate a unique upload temp file")
    }

    pub(crate) fn new(root: &Path, prefix: &str) -> anyhow::Result<Self> {
        let (temp, file) = Self::new_file(root, prefix)?;
        drop(file);
        Ok(temp)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// 兼容旧 `VideoStore::ingest(&[u8])` 的落盘路径。生产 HTTP 面不再走
    /// 这里；保留给测试与调用方传字节的 API。
    pub(crate) fn write_bytes(&self, bytes: &[u8]) -> anyhow::Result<()> {
        std::fs::write(&self.path, bytes)
            .with_context(|| format!("write upload temp {}", self.path.display()))
    }
}

impl Drop for UploadTemp {
    fn drop(&mut self) {
        std::fs::remove_file(&self.path).ok();
    }
}

/// 把 multipart 的 `bytes`/`file` 字段流式写入临时文件。**不把整个字段
/// 读成 `Vec<u8>`**；长度边写边累计，超过 500 MiB 立即中止。
pub(crate) async fn stage_field(
    field: Field<'_>,
    root: &Path,
) -> Result<(UploadTemp, u64), String> {
    let (temp, std_file) =
        UploadTemp::new_file(root, "upload").map_err(|err| format!("create upload temp: {err}"))?;
    let file = tokio::fs::File::from_std(std_file);
    // 有界 channel：读 body 与写盘解耦，但最多积压 4 个 body frame；磁盘慢时
    // `send` 反压到网络读，峰值内存不随文件大小增长。
    let (tx, rx) = tokio::sync::mpsc::channel::<axum::body::Bytes>(4);
    let writer = tokio::spawn(write_upload(file, rx));
    let read_err = pump_upload_field(field, tx).await;
    let written = writer
        .await
        .map_err(|err| format!("upload writer task: {err}"))?;
    if let Some(err) = read_err {
        return Err(err);
    }
    let size = written?;
    if size == 0 {
        return Err("empty upload".into());
    }
    Ok((temp, size))
}

async fn write_upload(
    mut file: tokio::fs::File,
    mut rx: tokio::sync::mpsc::Receiver<axum::body::Bytes>,
) -> Result<u64, String> {
    let mut size = 0u64;
    while let Some(chunk) = rx.recv().await {
        size = size.saturating_add(chunk.len() as u64);
        if size > MAX_VIDEO_BYTES as u64 {
            return Err(format!("upload exceeds {} bytes", MAX_VIDEO_BYTES));
        }
        file.write_all(&chunk)
            .await
            .map_err(|err| format!("write upload temp: {err}"))?;
    }
    file.flush()
        .await
        .map_err(|err| format!("flush upload temp: {err}"))?;
    Ok(size)
}

async fn pump_upload_field(
    mut field: Field<'_>,
    tx: tokio::sync::mpsc::Sender<axum::body::Bytes>,
) -> Option<String> {
    loop {
        let chunk = match field.chunk().await {
            Ok(Some(chunk)) => chunk,
            Ok(None) => return None,
            Err(err) => return Some(format!("read upload chunk: {err}")),
        };
        // writer 已经失败（超限/磁盘错）时接收端关闭，这里停止继续读 body。
        if !forward_chunk(&tx, chunk).await {
            return None;
        }
    }
}

async fn forward_chunk(
    tx: &tokio::sync::mpsc::Sender<axum::body::Bytes>,
    chunk: axum::body::Bytes,
) -> bool {
    tx.send(chunk).await.is_ok()
}

