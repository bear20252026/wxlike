//! Length-prefixed framing over QUIC streams: `u32 BE len || bytes`.

use std::io;

pub const MAX_FRAME: u32 = 8 * 1024 * 1024;

pub async fn write_frame<W: tokio::io::AsyncWriteExt + Unpin>(
    w: &mut W,
    payload: &[u8],
) -> io::Result<()> {
    let len = u32::try_from(payload.len())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "frame exceeds u32 length"))?;
    w.write_all(&len.to_be_bytes()).await?;
    w.write_all(payload).await?;
    w.flush().await
}

pub async fn read_frame<R: tokio::io::AsyncReadExt + Unpin>(r: &mut R) -> io::Result<Vec<u8>> {
    let mut len_buf = [0u8; 4];
    r.read_exact(&mut len_buf).await?;
    let len = u32::from_be_bytes(len_buf);
    if len > MAX_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("frame len {len} exceeds cap"),
        ));
    }
    let mut buf = vec![0u8; len as usize];
    r.read_exact(&mut buf).await?;
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncWriteExt;

    #[tokio::test]
    async fn frame_roundtrip() {
        let (mut client, mut server) = tokio::io::duplex(1024);
        let payload = b"hello frame".to_vec();
        let (w, r) = tokio::join!(async { write_frame(&mut client, &payload).await }, async {
            read_frame(&mut server).await
        });
        w.unwrap();
        assert_eq!(r.unwrap(), payload);
    }

    /// 声明长度超过协议上限时必须在 `allocate` 之前 fail-closed：只发 4 字节头、
    /// 不发 body 并关闭写端，若实现越过上限去 `vec![0u8; len]` 并读 body，只会得到
    /// EOF/分配错误，而不是明确的「exceeds cap」拒绝（issue #653 问题 8）。
    #[tokio::test]
    async fn oversized_declared_length_is_rejected_before_allocation() {
        let (mut client, mut server) = tokio::io::duplex(1024);
        let declared = MAX_FRAME + 1;
        client
            .write_all(&declared.to_be_bytes())
            .await
            .expect("write header");
        drop(client);

        let err = read_frame(&mut server)
            .await
            .expect_err("oversized frame must be rejected fail-closed");
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert!(
            err.to_string().contains("exceeds cap"),
            "expected cap error, got: {err}"
        );
    }

    /// u32::MAX 这类极端声明同样不得触发巨量分配，直接按上限拒绝。
    #[tokio::test]
    async fn huge_declared_length_is_rejected_without_allocation() {
        let (mut client, mut server) = tokio::io::duplex(1024);
        client
            .write_all(&u32::MAX.to_be_bytes())
            .await
            .expect("write header");
        drop(client);

        let err = read_frame(&mut server)
            .await
            .expect_err("u32::MAX frame must be rejected");
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }
}
