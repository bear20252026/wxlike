//! G02-07 桌面扫码登录。
//!
//! # 状态机（每一步都能单独失败，且失败是封闭的）
//!
//! ```text
//! pending --scan--> scanned --approve--> approved --exchange--> consumed
//!    |                 |                    |
//!    +--reject/expire--+--------------------+--> rejected / expired
//! ```
//!
//! # 为什么抄不走会话
//!
//! * 二维码里只有**公开 challenge**，没有 session token；
//! * 待登录设备先交 `pkce_challenge = sha256(verifier)`，`verifier` 只在桌面内存里；
//!   轮询与兑换都要出示 `verifier`——**拍到二维码的第三方拿不到它**；
//! * `scanned` 只是"手机看了一眼"，必须用户**明确批准**才到 `approved`；
//! * 兑换用条件 UPDATE 抢占：两台桌面同时兑换只有一台成功；
//! * 刷新二维码会作废旧 challenge，旧码重放直接失败。
//!
//! # 与设备信任的边界
//!
//! 扫码登录**只**建立一条可撤销的设备会话，不改变任何 E2EE 密钥的信任状态
//! （那是 G02-03 的 `verify`）。"这台电脑登录成功了"不等于"它历史密钥可信"。

pub use crate::sqlport::{
    ColKind as QrKind, SqlExec as QrExec, SqlParam as QrParam, SqlValue as QrValue, SqliteExec,
};

use crate::{digest, random_hex, Audience, IdError, Result};

/// 二维码有效期：2 分钟。
pub const QR_TTL_MS: i64 = 2 * 60 * 1000;

/// 轮询建议间隔：2 秒。
pub const POLL_INTERVAL_MS: i64 = 2 * 1000;

/// challenge 随机字节数。
pub const CHALLENGE_BYTES: usize = 24;

/// challenge 行 id 的随机字节数。
pub const CHALLENGE_ID_BYTES: usize = 12;

/// PKCE verifier 长度区间（RFC 7636 §4.1）。
pub const VERIFIER_MIN: usize = 43;

pub const VERIFIER_MAX: usize = 128;

const QR_COLS: &str = "id, state, pkce_hash, device_id, platform, label, ip_hint, expires_at, \
     scanned_by";

const QR_KINDS: [QrKind; 9] = [
    QrKind::Text,
    QrKind::Text,
    QrKind::Text,
    QrKind::Text,
    QrKind::Text,
    QrKind::Text,
    QrKind::Text,
    QrKind::Int,
    QrKind::Text,
];

const EXCHANGE_COLS: &str = "id, state, pkce_hash, device_id, platform, label, ip_hint, \
     expires_at, scanned_by, consumed_at";

const EXCHANGE_KINDS: [QrKind; 10] = [
    QrKind::Text,
    QrKind::Text,
    QrKind::Text,
    QrKind::Text,
    QrKind::Text,
    QrKind::Text,
    QrKind::Text,
    QrKind::Int,
    QrKind::Text,
    QrKind::OptInt,
];

mod exchange;
mod guard;
mod ticket;

pub(super) use guard::*;
pub(super) use ticket::*;

pub use exchange::{
    approve_with, consume_exchange_with, consume_exchange_with_device, exchange_with, poll_with,
    refresh_with, reject_with, scan_with, QrExchangeClaim, QrExchangeConsumeError,
    QrExchangeDevice,
};
pub use guard::{bind_with, bind_with_secret_with, QrBindError, QrBindInput, QrBindOutcome};
pub use ticket::{
    create_with, create_with_ttl, login_qr_content, PollState, QrState, ScanView, Ticket,
};

#[cfg(test)]
mod tests;
