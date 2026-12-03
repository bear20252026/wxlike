//! JWT 线格式用的 base64url（无 padding）编解码。
//!
//! 从原 `livekit.rs` 按"编码原语"职责原样搬来；手写实现与非法段报错不变。

use super::*;

/// base64url（无 padding），JWT 的线格式。手写以免为一个小函数新增依赖。
const URL_ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// 一个 base64 字符承载的位数；`0x3F` 就是它的掩码。
const B64_BITS: u32 = 6;
/// 一组的长度：3 字节 ↔ 4 字符，两个方向都按这个粒度走。
const B64_GROUP_BYTES: usize = 3;
const B64_GROUP_CHARS: usize = 4;
/// 码表分段偏移：A-Z、a-z 各 26 个，再往后是 10 个数字，最后两位留给
/// URL-safe 的 `-` 与 `_`。
const B64_LETTERS: u32 = 26;
const B64_DIGITS_OFFSET: u32 = 2 * B64_LETTERS;
const B64_DASH_INDEX: u32 = B64_DIGITS_OFFSET + 10;
const B64_UNDERSCORE_INDEX: u32 = B64_DASH_INDEX + 1;
const B64_TOP_SHIFT: u32 = (B64_GROUP_CHARS - 1) as u32 * B64_BITS;

pub(crate) fn b64url_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(B64_GROUP_BYTES) * B64_GROUP_CHARS);
    for chunk in bytes.chunks(B64_GROUP_BYTES) {
        let b0 = chunk[0];
        let b1 = *chunk.get(1).unwrap_or(&0);
        let b2 = *chunk.get(2).unwrap_or(&0);
        let n = (u32::from(b0) << 16) | (u32::from(b1) << 8) | u32::from(b2);
        out.push(URL_ALPHABET[(n >> B64_TOP_SHIFT) as usize & 0x3F] as char);
        out.push(URL_ALPHABET[(n >> (2 * B64_BITS)) as usize & 0x3F] as char);
        if chunk.len() > 1 {
            out.push(URL_ALPHABET[(n >> B64_BITS) as usize & 0x3F] as char);
        }
        if chunk.len() > 2 {
            out.push(URL_ALPHABET[n as usize & 0x3F] as char);
        }
    }
    out
}

fn url_index(c: u8) -> Result<u32, TokenError> {
    match c {
        b'A'..=b'Z' => Ok(u32::from(c - b'A')),
        b'a'..=b'z' => Ok(u32::from(c - b'a') + B64_LETTERS),
        b'0'..=b'9' => Ok(u32::from(c - b'0') + B64_DIGITS_OFFSET),
        b'-' => Ok(B64_DASH_INDEX),
        b'_' => Ok(B64_UNDERSCORE_INDEX),
        _ => Err(TokenError::Malformed),
    }
}

/// 解码 base64url；容忍 padding（有些 SDK 会带上 `=`）。
pub(crate) fn b64url_decode(text: &str) -> Result<Vec<u8>, TokenError> {
    let raw = text.trim_end_matches('=').as_bytes();
    if raw.is_empty() {
        return Ok(Vec::new());
    }
    if raw.len() % B64_GROUP_CHARS == 1 {
        return Err(TokenError::Malformed);
    }
    let mut out = Vec::with_capacity(raw.len() / B64_GROUP_CHARS * B64_GROUP_BYTES + 3);
    for chunk in raw.chunks(B64_GROUP_CHARS) {
        let mut acc: u32 = 0;
        for (i, byte) in chunk.iter().enumerate() {
            let v = url_index(*byte)?;
            acc |= v << (B64_TOP_SHIFT - i as u32 * B64_BITS);
        }
        match chunk.len() {
            2 => out.push((acc >> 16) as u8),
            3 => {
                out.push((acc >> 16) as u8);
                out.push((acc >> 8) as u8);
            }
            4 => {
                out.push((acc >> 16) as u8);
                out.push((acc >> 8) as u8);
                out.push(acc as u8);
            }
            // 1 个字符（以及 0）无法构成完整的 base64 组：不是合法 JWT 段。
            _ => return Err(TokenError::Malformed),
        }
    }
    Ok(out)
}
