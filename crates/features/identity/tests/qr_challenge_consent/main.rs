//! 扫码登录、验证码登录与协议同意（#115 / #112 的失败面与越权面）。
//!
//! 三组共同的主张是**失败封闭**：任何"看起来像授权"的中间态（已扫码、已绑定、
//! 已下发验证码）都不等于会话；越权尝试一律拿不到比"不行"更多的信息。

// 根文件位于 tests/qr_challenge_consent/main.rs；由 crates/features/identity/tests/qr_challenge_consent.rs 机械拆分（只搬代码，未改断言）。
// 共享 use 与夹具保留在本入口，子模块经 `use super::*;` 引用；外部共享模块用 #[path] 指回。

use wxlike_identity::{
    consent, device, login_challenge as lc, qr_login, session, step_up, throttle, Audience, IdError,
};

#[path = "../common/mod.rs"]
mod common;

#[path = "../common/pg.rs"]
mod pg;

use common::db;

const DEV: &str = "device-qr0001";

const PEPPER: &[u8] = b"test-pepper-value";

const VERIFIER: &str = "verifier-abcdefghijklmnopqrstuvwxyzABCDEFGHIJ0123456789";

/// 走完"手机已批准"之前的全部步骤，返回 (challenge id, secret)。
///
/// 桌面在扫码之前**没有账号**，所以这里故意不注册设备行：设备归属是兑换时才
/// 对齐到批准者的（见 `qr_login::adopt_device`）。提前用别的账号注册同一台设备，
/// 属于下面 `another_accounts_device_id_is_not_hijacked` 那条攻击用例。
async fn to_approved(conn: &rusqlite::Connection, scanner: &str) -> (String, String) {
    let t = qr_login::create_with(&wxlike_identity::sqlport::SqliteExec(conn), 1_000)
        .await
        .expect("create");
    qr_login::bind_with(
        &wxlike_identity::sqlport::SqliteExec(conn),
        &qr_login::QrBindInput {
            id: &t.id,
            secret: "",
            verifier: VERIFIER,
            device_id: DEV,
            platform: "desktop",
            label: "本机",
            ip_hint: "1.2.3.4",
            now: 1_000,
        },
    )
    .await
    .expect("bind");
    qr_login::scan_with(
        &wxlike_identity::sqlport::SqliteExec(conn),
        &t.secret,
        scanner,
        1_100,
    )
    .await
    .expect("scan");
    qr_login::approve_with(
        &wxlike_identity::sqlport::SqliteExec(conn),
        &t.id,
        scanner,
        1_200,
    )
    .await
    .expect("approve");
    (t.id, t.secret)
}

mod challenge_lifecycle;
mod consent_throttle;
mod exchange_session;
