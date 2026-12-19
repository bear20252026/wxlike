//! **仓储层**（`account`）：只干 SQL。可见性 `pub(in crate::domain)`——
//! handler 层在编译期看不到这里，绕不过去。

use crate::error::{PlatformError, Result};
use crate::storage::{params, OptionalExt as _, StorageConnection, StorageDialect, StorageRow};
use serde_json::Value;
use std::collections::BTreeMap;
use wxlike_identity::preferences::{Job, JobKind, JobStatus};

/// 注销后 display name 的替换前缀（真名是个人数据，不能留）。
const DELETED_NAME_PREFIX: &str = "deleted-";

/// 已注销标记。`None` = 没注销（或没有这个用户——调用方都得当成"不许清理"）。
pub(in crate::domain) fn deleted_at(
    conn: &StorageConnection<'_>,
    user_id: &str,
) -> Result<Option<i64>> {
    let row = conn
        .query_row(
            "SELECT deleted_at FROM users WHERE id = ?1",
            params![user_id],
            |r: &StorageRow<'_>| r.get::<_, Option<i64>>(0),
        )
        .optional()?;
    Ok(row.flatten())
}

/// 有没有还在排队/执行中的注销作业。用的就是 `preferences::list` 这条
/// 既有查询，不另开一条 SQL——判"是否已在注销"的口径只能有一处。
pub(in crate::domain) fn open_delete_job(
    conn: &StorageConnection<'_>,
    user_id: &str,
) -> Result<Option<Job>> {
    conn.query_row(
        "SELECT id, user_id, status, requested_at, artifact, bytes, error FROM identity_job \
         WHERE user_id = ?1 AND kind = 'delete' AND status IN ('queued', 'running') \
         ORDER BY requested_at DESC LIMIT 1",
        params![user_id],
        |r: &StorageRow<'_>| {
            let status = r.get::<_, String>(2)?;
            Ok(Job {
                id: r.get(0)?,
                user_id: r.get(1)?,
                kind: JobKind::Delete,
                status: if status == "running" {
                    JobStatus::Running
                } else {
                    JobStatus::Queued
                },
                requested_at: r.get(3)?,
                artifact: r.get(4)?,
                bytes: r.get(5)?,
                error: r.get(6)?,
            })
        },
    )
    .optional()
}

/// 钱包余额。用 SQL 的 COALESCE 表达"没有钱包行就是 0"，不在 Rust 里
/// `unwrap_or(0)`——那种写法会把"读库失败"也读成 0（然后真的去删钱包）。
pub(in crate::domain) fn wallet_balance(
    conn: &StorageConnection<'_>,
    user_id: &str,
) -> Result<i64> {
    conn.query_row(
        "SELECT COALESCE((SELECT balance FROM wallets WHERE user_id = ?1), 0)",
        params![user_id],
        |r: &StorageRow<'_>| r.get(0),
    )
}

/// 一条只带一个用户 id 参数的查询 → JSON 数组，列名由调用方给。
fn rows_json(
    conn: &StorageConnection<'_>,
    sql: &str,
    user_id: &str,
    cols: &[&str],
) -> Result<Vec<Value>> {
    let stmt = conn.prepare(sql)?;
    let rows = stmt.query_map(params![user_id], |r: &StorageRow<'_>| {
        let mut obj = serde_json::Map::new();
        for (i, name) in cols.iter().enumerate() {
            obj.insert((*name).to_string(), r.json_value(i)?);
        }
        Ok(Value::Object(obj))
    })?;
    rows.collect::<Result<Vec<_>>>()
}

/// 逐域执行 DELETE，返回每个域清掉的行数（写进作业的摘要）。
///
/// 关系域两类 DELETE 已收敛到 relations 薄端口（#571 方向 3）：
/// * 规范表（friends/blocks/friend_requests/group_members）的 7 条方向删除：
///   [`wxlike_relations::account_purge::purge_account_relations_via`]；
/// * relations 标签表（group_mutes/group_join_requests/group_invites/
///   community_members/channel_role/publisher_follows/article_reads/
///   article_reactions/video_follows 两方向/video_likes/moment_likes/
///   status_reactions/user_stickers）的 14 条删除：
///   [`wxlike_relations::account_purge::purge_account_relations_labels_via`]。
///
/// 两个端口都在两段平台内联清理之间、按原列表位置执行：语句顺序与 `?1` 参数
/// 逐字保留，合计行数并入 `"relations"` 桶，因此返回的域摘要
/// （`Vec<(domain, n)>`）与作业 artifact 形状和重构前完全一致。
pub(in crate::domain) fn purge_rows(
    conn: &StorageConnection<'_>,
    user_id: &str,
) -> Result<Vec<(&'static str, usize)>> {
    let mut by_domain: BTreeMap<&'static str, usize> = BTreeMap::new();
    for (domain, sql) in PURGE_DELETES_BEFORE_RELATIONS {
        let n = conn.execute(sql, params![user_id])?;
        *by_domain.entry(domain).or_insert(0) += n;
    }
    let exec = crate::storage::sql_port::StorageSqlExec(conn);
    let relations_n = wxlike_relations::account_purge::purge_account_relations_via(&exec, user_id)
        .map_err(PlatformError::from)?;
    // 14 条 relations 标签表 DELETE 紧随规范 7 条、在其余 AFTER 域之前执行，
    // 执行顺序与重构前内联列表完全一致；两段合计并入 "relations" 域桶。
    let labels_n =
        wxlike_relations::account_purge::purge_account_relations_labels_via(&exec, user_id)
            .map_err(PlatformError::from)?;
    *by_domain.entry("relations").or_insert(0) += relations_n + labels_n;
    for (domain, sql) in PURGE_DELETES_AFTER_RELATIONS {
        let n = conn.execute(sql, params![user_id])?;
        *by_domain.entry(domain).or_insert(0) += n;
    }
    // call_session 是 SQLite 专属服务端运行期表，PG 侧无同名落点
    // （见 storage::SERVER_RUNTIME_TABLES），PG profile 下必须跳过（#635 P1-4）。
    if conn.dialect() == StorageDialect::Sqlite {
        for (domain, sql) in PURGE_DELETES_SQLITE_ONLY {
            let n = conn.execute(sql, params![user_id])?;
            *by_domain.entry(domain).or_insert(0) += n;
        }
    }
    Ok(by_domain.into_iter().collect())
}

pub(in crate::domain) fn mask_rows(conn: &StorageConnection<'_>, user_id: &str) -> Result<()> {
    for (_, sql) in PURGE_MASKS {
        conn.execute(sql, params![user_id])?;
    }
    Ok(())
}

/// 匿名化用户行本身：display name、头像、签名都不是"已注销账号"该留的东西，
/// 口令材料全部清零（连摘要都不留，库副本泄露出去也换不回任何凭证）。
///
/// 行留着而不是 DELETE：`groups.owner_uid` / `communities.owner_uid` /
/// `threads.created_by` 三条外键没有 CASCADE，硬删会把无关的域顶坏。
pub(in crate::domain) fn anonymize_user(conn: &StorageConnection<'_>, user_id: &str) -> Result<()> {
    let anon_name = format!("{DELETED_NAME_PREFIX}{user_id}");
    let n = conn.execute(
        "UPDATE users SET name = ?2, avatar = '', signature = '', pw_salt = '', \
         pw_hash = '', pw_rounds = 0, pw_algo = 'deleted', totp_secret = NULL, \
         totp_enabled = 0 WHERE id = ?1",
        params![user_id, anon_name],
    )?;
    if n != 1 {
        // 用户行都不在，这次"清理成功"就是假的。
        return Err(PlatformError::NotFound);
    }
    Ok(())
}

// ── 导出取数 ────────────────────────────────────────────────────────────────
//
/// 导出六个域的取数 SQL。每条只有一个 `?1`（本人 user id）参数，
/// 取不到的列一律不取——口令摘要、TOTP 种子、pre-key 材料都不在导出里。
const SQL_PROFILE: &str = "SELECT id, name, avatar, signature, created_at FROM users \
     WHERE id = ?1 AND deleted_at IS NULL";
const PROFILE_COLS: &[&str] = &["id", "name", "avatar", "signature", "created_at"];

const SQL_CONTACTS: &str = "SELECT f.friend_id, u.name, f.remark, f.source, f.friend_group, \
                            f.created_at FROM friends f JOIN users u ON u.id = f.friend_id \
                            WHERE f.user_id = ?1 ORDER BY f.created_at";
const CONTACTS_COLS: &[&str] = &[
    "friend_id",
    "name",
    "remark",
    "source",
    "friend_group",
    "created_at",
];

/// `messages` 域：本人的收藏快照（原消息被撤回也仍在）。会话信箱本体在
/// `wxlike-message` 的读扩散库里、按会话而非按人归属，不在这里越界删。
const SQL_MESSAGES: &str = "SELECT kind, text, media_id, sender, sent_at_ms, source_kind, \
                            source_id, snapshot_label, created_at FROM favorites \
                            WHERE user_id = ?1 AND revoked = 0 ORDER BY created_at";
const MESSAGES_COLS: &[&str] = &[
    "kind",
    "text",
    "media_id",
    "sender",
    "sent_at_ms",
    "source_kind",
    "source_id",
    "snapshot_label",
    "created_at",
];

const SQL_MEDIA: &str = "SELECT id, size, content_type, conv_id, public, has_thumb, created_at \
                         FROM media WHERE uploader = ?1 ORDER BY created_at";
const MEDIA_COLS: &[&str] = &[
    "id",
    "size",
    "content_type",
    "conv_id",
    "public",
    "has_thumb",
    "created_at",
];

const SQL_LEDGER: &str = "SELECT kind, amount, counterparty, ref_id, memo, created_at FROM ledger \
                          WHERE user_id = ?1 ORDER BY id";
const LEDGER_COLS: &[&str] = &[
    "kind",
    "amount",
    "counterparty",
    "ref_id",
    "memo",
    "created_at",
];

const SQL_USER_SETTINGS: &str = "SELECT allow_strangers FROM user_settings WHERE user_id = ?1";
const USER_SETTINGS_COLS: &[&str] = &["allow_strangers"];

pub(in crate::domain) fn export_profile(
    conn: &StorageConnection<'_>,
    user_id: &str,
) -> Result<Vec<Value>> {
    rows_json(conn, SQL_PROFILE, user_id, PROFILE_COLS)
}

pub(in crate::domain) fn export_contacts(
    conn: &StorageConnection<'_>,
    user_id: &str,
) -> Result<Vec<Value>> {
    rows_json(conn, SQL_CONTACTS, user_id, CONTACTS_COLS)
}

pub(in crate::domain) fn export_messages(
    conn: &StorageConnection<'_>,
    user_id: &str,
) -> Result<Vec<Value>> {
    rows_json(conn, SQL_MESSAGES, user_id, MESSAGES_COLS)
}

pub(in crate::domain) fn export_media(
    conn: &StorageConnection<'_>,
    user_id: &str,
) -> Result<Vec<Value>> {
    rows_json(conn, SQL_MEDIA, user_id, MEDIA_COLS)
}

pub(in crate::domain) fn export_ledger(
    conn: &StorageConnection<'_>,
    user_id: &str,
) -> Result<Vec<Value>> {
    rows_json(conn, SQL_LEDGER, user_id, LEDGER_COLS)
}

pub(in crate::domain) fn export_user_settings(
    conn: &StorageConnection<'_>,
    user_id: &str,
) -> Result<Vec<Value>> {
    rows_json(conn, SQL_USER_SETTINGS, user_id, USER_SETTINGS_COLS)
}

/// 注销清理：八个域落到具体表的 DELETE。
///
/// 口径与 `preferences.rs` 模块头一致——**本人名下的行删掉，法定/业务必需的
/// 记录由对应域自己留着**（见 [`PURGE_MASKS`]）。
///
/// 顺序有意义：子行先于父行（外键不是 DEFERRABLE）。
///
/// 本切片只含 relations 规范表之前的域（sessions/device_keys/messages/media）；
/// relations 规范表的 7 条方向 DELETE 见
/// [`wxlike_relations::account_purge::purge_account_relations_via`]，
/// 其余 relations 平台专属表见 [`PURGE_DELETES_AFTER_RELATIONS`]。
const PURGE_DELETES_BEFORE_RELATIONS: &[(&str, &str)] = &[
    // 会话与一次性凭证。会话在 `request_delete` 里已经撤过，这里是兜底：
    // 任何"清账之后又冒出来的会话行"都必须在这一步消失。
    ("sessions", "DELETE FROM sessions WHERE user_id = ?1"),
    (
        "sessions",
        "DELETE FROM identity_step_up WHERE user_id = ?1",
    ),
    // 导出下载令牌是**凭据**：注销后还能兑换，等于把数据留在门外面。
    (
        "sessions",
        "DELETE FROM identity_export_link WHERE user_id = ?1",
    ),
    (
        "sessions",
        "DELETE FROM identity_reset_token WHERE user_id = ?1",
    ),
    // 刷新令牌链是长期凭据：注销后必须物理删除，不能只靠 revoke 标记残留（#635 P1-4）。
    (
        "sessions",
        "DELETE FROM identity_refresh WHERE user_id = ?1",
    ),
    ("sessions", "DELETE FROM recovery_codes WHERE user_id = ?1"),
    (
        "device_keys",
        "DELETE FROM prekey_bundles WHERE user_id = ?1",
    ),
    ("device_keys", "DELETE FROM devices WHERE user_id = ?1"),
    (
        "device_keys",
        "DELETE FROM identity_device WHERE user_id = ?1",
    ),
    ("messages", "DELETE FROM favorites WHERE user_id = ?1"),
    ("messages", "DELETE FROM contact_log WHERE user_id = ?1"),
    (
        "messages",
        "DELETE FROM notification_settings WHERE user_id = ?1",
    ),
    ("messages", "DELETE FROM notifications WHERE user_id = ?1"),
    (
        "messages",
        "DELETE FROM message_requests WHERE from_uid = ?1",
    ),
    ("messages", "DELETE FROM message_requests WHERE to_uid = ?1"),
    ("messages", "DELETE FROM thread_subs WHERE user_id = ?1"),
    // @提及台账：本人被提及与本人发出的提及都属本人数据，两个方向都清（#635 P1-4）。
    (
        "messages",
        "DELETE FROM group_mentions WHERE mentioned_user_id = ?1",
    ),
    (
        "messages",
        "DELETE FROM group_mentions WHERE sender_id = ?1",
    ),
    (
        "messages",
        "DELETE FROM secret_verifications WHERE user_id = ?1",
    ),
    ("messages", "DELETE FROM live_viewers WHERE user_id = ?1"),
    ("media", "DELETE FROM content_media_refs WHERE owner = ?1"),
    // 表里的媒体行删掉就再也取不到；字节本体由媒体域自己的 GC 回收——
    // 平台的 MediaStore 接口没有 delete，这里不越界造一个。
    ("media", "DELETE FROM media WHERE uploader = ?1"),
];

/// relations 规范表 7 条方向 DELETE 与 relations 标签表 14 条 DELETE 均已下沉到
/// [`wxlike_relations::account_purge`] 的两个薄端口（#571 方向 3），由
/// [`purge_rows`] 在 [`PURGE_DELETES_BEFORE_RELATIONS`] 与本切片之间按原顺序调用，
/// 合计并入 `"relations"` 桶。以下是其余域（commerce/content/search_index/
/// preferences）的平台内联 DELETE，顺序与原列表一致。
const PURGE_DELETES_AFTER_RELATIONS: &[(&str, &str)] = &[
    ("commerce", "DELETE FROM wallet_idem WHERE user_id = ?1"),
    // 余额非零在 `run_delete_job` 里就被拒绝了，走到这里必须是 0。
    ("commerce", "DELETE FROM wallets WHERE user_id = ?1"),
    ("content", "DELETE FROM moment_comments WHERE author = ?1"),
    ("content", "DELETE FROM moments WHERE author = ?1"),
    ("content", "DELETE FROM moment_drafts WHERE author = ?1"),
    ("content", "DELETE FROM video_comments WHERE author = ?1"),
    ("content", "DELETE FROM video_posts WHERE author = ?1"),
    ("content", "DELETE FROM articles WHERE author = ?1"),
    ("content", "DELETE FROM notes WHERE user_id = ?1"),
    ("content", "DELETE FROM sticker_packs WHERE owner = ?1"),
    (
        "content",
        "DELETE FROM status_background_drafts WHERE owner = ?1",
    ),
    ("content", "DELETE FROM statuses WHERE owner = ?1"),
    ("content", "DELETE FROM publishers WHERE owner = ?1"),
    ("search_index", "DELETE FROM content_index WHERE owner = ?1"),
    (
        "preferences",
        "DELETE FROM identity_pref WHERE user_id = ?1",
    ),
    (
        "preferences",
        "DELETE FROM user_settings WHERE user_id = ?1",
    ),
];

/// 仅 SQLite 存在的清理语句：`call_session` 是服务端通话信令运行期状态机，
/// PG 侧无同名落点（`storage::SERVER_RUNTIME_TABLES` 显式豁免），故不能放进
/// 双后端共用的 `PURGE_DELETES_BEFORE_RELATIONS` / `PURGE_DELETES_AFTER_RELATIONS`
/// 列表，否则 PG 注销事务会因表不存在整体回滚（#635 P1-4）。
const PURGE_DELETES_SQLITE_ONLY: &[(&str, &str)] = &[
    ("calls", "DELETE FROM call_session WHERE caller_id = ?1"),
    ("calls", "DELETE FROM call_session WHERE callee_id = ?1"),
];

/// 留下的记录做**脱敏**而不是删：账目是资金守恒的证据（审计要能对上），
/// 红包的领取关系是**别人**账目的凭证——删掉会让另一个用户的账说不清。
const PURGE_MASKS: &[(&str, &str)] = &[
    (
        "commerce",
        "UPDATE ledger SET memo = '', counterparty = '', ref_id = '' WHERE user_id = ?1",
    ),
    (
        "commerce",
        "UPDATE redpackets SET memo = '', claimers = '[]' WHERE from_uid = ?1",
    ),
];

/// step-up / 登录限速桶：检查是否已封。
pub(in crate::domain) fn throttle_check(
    conn: &StorageConnection<'_>,
    bucket: &str,
    limit: wxlike_identity::throttle::Limit,
    now: i64,
) -> Result<()> {
    Ok(wxlike_identity::throttle::check_with(
        &crate::storage::sql_port::StorageSqlExec(conn),
        bucket,
        limit,
        now,
    )?)
}

/// 记一次限速失败（调用方用 `with_tx` 保证窗口读写原子）。
pub(in crate::domain) fn throttle_record(
    conn: &StorageConnection<'_>,
    bucket: &str,
    limit: wxlike_identity::throttle::Limit,
    now: i64,
) -> Result<wxlike_identity::throttle::Status> {
    Ok(wxlike_identity::throttle::record_failure_with(
        &crate::storage::sql_port::StorageSqlExec(conn),
        bucket,
        limit,
        now,
    )?)
}

/// 成功一次即清零。
pub(in crate::domain) fn throttle_reset(conn: &StorageConnection<'_>, bucket: &str) -> Result<()> {
    Ok(wxlike_identity::throttle::reset_with(
        &crate::storage::sql_port::StorageSqlExec(conn),
        bucket,
    )?)
}

#[cfg(test)]
mod pg_tests {
    use super::{
        deleted_at, open_delete_job, purge_rows, throttle_check, throttle_record, wallet_balance,
    };
    use crate::storage::params;
    use crate::storage::StorageProfile;
    use crate::Db;

    #[test]
    fn postgres_account_jobs_and_wallet_are_readable() {
        let Ok(url) = std::env::var("WXLIKE_TEST_PG_URL") else {
            return;
        };
        let db = Db::open_profile(StorageProfile::Postgres { url }, None).expect("pg db");
        let user = "pg-account-user";
        db.with_tx(|conn| {
            conn.execute("DELETE FROM identity_job WHERE user_id = ?1", params![user])?;
            conn.execute(
                "INSERT INTO identity_job(id, user_id, kind, status, requested_at) \
                 VALUES(?1, ?2, 'delete', 'queued', ?3)",
                params!["pg-job-1", user, 7_i64],
            )?;
            let job = open_delete_job(conn, user)?.expect("job exists");
            assert_eq!(job.id, "pg-job-1");
            assert!(matches!(
                job.status,
                wxlike_identity::preferences::JobStatus::Queued
            ));
            Ok(())
        })
        .expect("tx commit");
        let conn = db.acquire();
        assert_eq!(wallet_balance(&conn, user).expect("wallet"), 0);
        assert_eq!(deleted_at(&conn, user).expect("deleted"), None);
        let counts = purge_rows(&conn, user).expect("purge");
        assert!(counts.iter().all(|(_, n)| *n == 0));
    }

    #[test]
    fn postgres_step_up_throttle_blocks_after_one_failure() {
        let Ok(url) = std::env::var("WXLIKE_TEST_PG_URL") else {
            return;
        };
        let db = Db::open_profile(StorageProfile::Postgres { url }, None).expect("pg db");
        let bucket = "pg-throttle-bucket";
        let limit = wxlike_identity::throttle::Limit {
            max_attempts: 1,
            window_ms: 1_000,
            block_ms: 5_000,
        };
        db.with_tx(|conn| {
            conn.execute(
                "DELETE FROM identity_throttle WHERE bucket = ?1",
                params![bucket],
            )?;
            throttle_record(conn, bucket, limit, 1_000)?;
            Ok(())
        })
        .expect("record failure");
        assert!(db
            .with_tx(|conn| throttle_check(conn, bucket, limit, 1_100))
            .is_err());
    }
}

#[cfg(test)]
mod sqlite_purge_tests {
    //! 平台侧接线测试：14 条 relations 标签 DELETE 经 relations 薄端口执行并并入
    //! `"relations"` 域桶；逐表方向/隔离/幂等的等价覆盖在 relations crate 的
    //! `account_purge` 单测里，这里只守平台 `purge_rows` 的端口接线与桶汇总。
    use super::purge_rows;
    use crate::storage::{params, StorageProfile};
    use crate::Db;

    fn count(conn: &crate::storage::StorageConnection<'_>, sql: &str, arg: &str) -> i64 {
        conn.query_row(sql, params![arg], |r| r.get::<_, i64>(0))
            .unwrap_or_else(|e| panic!("{sql} 读不出来: {e}"))
    }

    #[test]
    fn purge_rows_runs_relations_labels_port_buckets_and_is_idempotent() {
        let db = Db::open_profile(StorageProfile::Sqlite { path: None }, None).expect("sqlite db");
        // 接线测试只验证 DELETE 端口与域桶；关闭外键以便只种标签子行（父表不参与）。
        db.lock()
            .expect("db lock")
            .execute_batch("PRAGMA foreign_keys = OFF")
            .expect("fk off");

        let seeds: &[&str] = &[
            "INSERT INTO group_mutes(group_id,user_id,until_ms) VALUES('g1','u1',1000)",
            "INSERT INTO group_join_requests(group_id,user_id,status,requested_at) \
             VALUES('g1','u1','pending',1000)",
            "INSERT INTO group_invites(token,group_id,created_by,expires_at) \
             VALUES('tok1','g1','u1',2000)",
            "INSERT INTO community_members(community_id,user_id,role,joined_at) \
             VALUES('c1','u1',0,1000)",
            "INSERT INTO channel_role(channel_id,user_id,role,granted_by,created_at) \
             VALUES('ch1','u1','member','',1000)",
            "INSERT INTO publisher_follows(user_id,publisher_id,read_cursor,created_at) \
             VALUES('u1','p1',0,1000)",
            "INSERT INTO article_reads(user_id,article_id,read_at) VALUES('u1','a1',1000)",
            "INSERT INTO article_reactions(article_id,user_id,kind,created_at) \
             VALUES('a1','u1','like',1000)",
            "INSERT INTO video_follows(user_id,creator,created_at) VALUES('u1','creator1',1000)",
            "INSERT INTO video_follows(user_id,creator,created_at) VALUES('fan1','u1',1000)",
            "INSERT INTO video_likes(video_id,user_id,created_at) VALUES('v1','u1',1000)",
            "INSERT INTO moment_likes(moment_id,user_id,created_at) VALUES('m1','u1',1000)",
            "INSERT INTO status_reactions(status_id,user_id,created_at) VALUES('s1','u1',1000)",
            "INSERT INTO user_stickers(user_id,sticker_id,sort_order,installed_at) \
             VALUES('u1','st1',0,1000)",
        ];
        let conn = db.acquire();
        for sql in seeds {
            conn.execute(sql, params![]).expect("seed label row");
        }
        // 第三方 u2 隔离行（含 video_follows 两个方向）。
        conn.execute(
            "INSERT INTO group_mutes(group_id,user_id,until_ms) VALUES('g1','u2',1000)",
            params![],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO video_follows(user_id,creator,created_at) VALUES('u2','u3',1000)",
            params![],
        )
        .unwrap();

        let counts = purge_rows(&conn, "u1").expect("purge");
        let relations = counts
            .iter()
            .find(|(domain, _)| *domain == "relations")
            .map(|(_, n)| *n)
            .unwrap_or(0);
        assert_eq!(relations, 14, "14 条标签语句合计并入 relations 桶");

        // u1 标签行清空（抽 group_mutes 与 video_follows 双向代表）。
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM group_mutes WHERE user_id = ?1",
                "u1"
            ),
            0
        );
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM video_follows WHERE user_id = ?1 OR creator = ?1",
                "u1"
            ),
            0
        );
        // 第三方行保留（用户隔离）。
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM group_mutes WHERE user_id = ?1",
                "u2"
            ),
            1
        );
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM video_follows WHERE user_id = ?1 OR creator = ?1",
                "u2"
            ),
            1
        );

        // 幂等：第二次清理 relations 桶为 0，不报错。
        let counts2 = purge_rows(&conn, "u1").expect("purge again");
        let relations2 = counts2
            .iter()
            .find(|(domain, _)| *domain == "relations")
            .map(|(_, n)| *n)
            .unwrap_or(0);
        assert_eq!(relations2, 0);
    }
}
