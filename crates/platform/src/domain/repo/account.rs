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
pub(in crate::domain) async fn deleted_at(
    conn: &StorageConnection,
    user_id: &str,
) -> Result<Option<i64>> {
    let row = conn
        .query_row(
            "SELECT deleted_at FROM users WHERE id = ?1",
            params![user_id],
            |r: &StorageRow| r.get::<_, Option<i64>>(0),
        )
        .await
        .optional()?;
    Ok(row.flatten())
}

/// 有没有还在排队/执行中的注销作业。用的就是 `preferences::list` 这条
/// 既有查询，不另开一条 SQL——判"是否已在注销"的口径只能有一处。
pub(in crate::domain) async fn open_delete_job(
    conn: &StorageConnection,
    user_id: &str,
) -> Result<Option<Job>> {
    conn.query_row(
        "SELECT id, user_id, status, requested_at, artifact, bytes, error FROM identity_job \
         WHERE user_id = ?1 AND kind = 'delete' AND status IN ('queued', 'running') \
         ORDER BY requested_at DESC LIMIT 1",
        params![user_id],
        |r: &StorageRow| {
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
    .await
    .optional()
}

/// 一条只带一个用户 id 参数的查询 → JSON 数组，列名由调用方给。
async fn rows_json(
    conn: &StorageConnection,
    sql: &str,
    user_id: &str,
    cols: &[&str],
) -> Result<Vec<Value>> {
    let stmt = conn.prepare(sql)?;
    let rows = stmt
        .query_map(params![user_id], |r: &StorageRow| {
            let mut obj = serde_json::Map::new();
            for (i, name) in cols.iter().enumerate() {
                obj.insert((*name).to_string(), r.json_value(i)?);
            }
            Ok(Value::Object(obj))
        })
        .await?;
    rows.collect::<Result<Vec<_>>>()
}

/// 用户注销前所在的群 id 列表（用于清理后重置信箱成员快照）。
pub(in crate::domain) async fn group_ids_of_user(
    conn: &StorageConnection,
    user_id: &str,
) -> Result<Vec<String>> {
    let stmt =
        conn.prepare("SELECT group_id FROM group_members WHERE user_id = ?1 ORDER BY group_id")?;
    let rows = stmt
        .query_map(params![user_id], |r: &StorageRow| r.get::<_, String>(0))
        .await?;
    rows.collect::<Result<Vec<_>>>()
}

/// 用户注销前所在的社区 id 列表（用于清理后重置频道信箱成员快照）。
pub(in crate::domain) async fn community_ids_of_user(
    conn: &StorageConnection,
    user_id: &str,
) -> Result<Vec<String>> {
    let stmt = conn.prepare(
        "SELECT community_id FROM community_members WHERE user_id = ?1 ORDER BY community_id",
    )?;
    let rows = stmt
        .query_map(params![user_id], |r: &StorageRow| r.get::<_, String>(0))
        .await?;
    rows.collect::<Result<Vec<_>>>()
}

/// 群里当前成员 id 列表（注销清理后在同一个事务里读取，保证快照不含已删成员）。
pub(in crate::domain) async fn group_member_ids(
    conn: &StorageConnection,
    group_id: &str,
) -> Result<Vec<String>> {
    let stmt =
        conn.prepare("SELECT user_id FROM group_members WHERE group_id = ?1 ORDER BY user_id")?;
    let rows = stmt
        .query_map(params![group_id], |r: &StorageRow| r.get::<_, String>(0))
        .await?;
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
pub(in crate::domain) async fn purge_rows(
    conn: &StorageConnection,
    user_id: &str,
) -> Result<Vec<(&'static str, usize)>> {
    let mut by_domain: BTreeMap<&'static str, usize> = BTreeMap::new();
    for (domain, sql) in PURGE_DELETES_BEFORE_RELATIONS {
        let n = conn.execute(sql, params![user_id]).await?;
        *by_domain.entry(domain).or_insert(0) += n;
    }
    let exec = conn;
    let relations_n = wxlike_relations::account_purge::purge_account_relations_via(exec, user_id)
        .await
        .map_err(PlatformError::from)?;
    // 14 条 relations 标签表 DELETE 紧随规范 7 条、在其余 AFTER 域之前执行，
    // 执行顺序与重构前内联列表完全一致；两段合计并入 "relations" 域桶。
    let labels_n =
        wxlike_relations::account_purge::purge_account_relations_labels_via(exec, user_id)
            .await
            .map_err(PlatformError::from)?;
    *by_domain.entry("relations").or_insert(0) += relations_n + labels_n;
    for (domain, sql) in PURGE_DELETES_AFTER_RELATIONS {
        let n = conn.execute(sql, params![user_id]).await?;
        *by_domain.entry(domain).or_insert(0) += n;
    }
    // call_session 是 SQLite 专属服务端运行期表，PG 侧无同名落点
    // （见 storage::SERVER_RUNTIME_TABLES），PG profile 下必须跳过（#635 P1-4）。
    if conn.dialect() == StorageDialect::Sqlite {
        for (domain, sql) in PURGE_DELETES_SQLITE_ONLY {
            let n = conn.execute(sql, params![user_id]).await?;
            *by_domain.entry(domain).or_insert(0) += n;
        }
    }
    Ok(by_domain.into_iter().collect())
}

/// 匿名化用户行本身：display name、头像、签名都不是"已注销账号"该留的东西，
/// 口令材料全部清零（连摘要都不留，库副本泄露出去也换不回任何凭证）。
///
/// 行留着而不是 DELETE：`groups.owner_uid` / `communities.owner_uid` /
/// `threads.created_by` 三条外键没有 CASCADE，硬删会把无关的域顶坏。
pub(in crate::domain) async fn anonymize_user(
    conn: &StorageConnection,
    user_id: &str,
) -> Result<()> {
    let anon_name = format!("{DELETED_NAME_PREFIX}{user_id}");
    let n = conn
        .execute(
            "UPDATE users SET name = ?2, avatar = '', signature = '', pw_salt = '', \
         pw_hash = '', pw_rounds = 0, pw_algo = 'deleted', totp_secret = NULL, \
         totp_enabled = 0 WHERE id = ?1",
            params![user_id, anon_name],
        )
        .await?;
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

// #683：旧 platform `media` 表已删除；媒体元数据由 wxlike-media 的
// `media_object`/`media_ref` 承载（同一 SQLite 文件，`MediaDb::open` 幂等建表）。
// 导出清单保持既有 7 列形状：conv_id/has_thumb 在新管线无对应单列，诚实置空/0；
// public 由是否存在 `Audience::Public` 引用推导（`Audience::Public.key()` 即
// `{"kind":"public"}`）。
const SQL_MEDIA: &str = "SELECT o.object_id AS id, o.size AS size, o.mime AS content_type, \
                         '' AS conv_id, \
                         CASE WHEN EXISTS (SELECT 1 FROM media_ref r \
                             WHERE r.object_id = o.object_id AND r.deleted_at IS NULL \
                             AND r.audience = '{\"kind\":\"public\"}') THEN 1 ELSE 0 END AS public, \
                         0 AS has_thumb, o.created_at AS created_at \
                         FROM media_object o WHERE o.owner = ?1 AND o.status = 'ready' \
                         ORDER BY o.created_at";
const MEDIA_COLS: &[&str] = &[
    "id",
    "size",
    "content_type",
    "conv_id",
    "public",
    "has_thumb",
    "created_at",
];

const SQL_USER_SETTINGS: &str = "SELECT allow_strangers FROM user_settings WHERE user_id = ?1";
const USER_SETTINGS_COLS: &[&str] = &["allow_strangers"];

pub(in crate::domain) async fn export_profile(
    conn: &StorageConnection,
    user_id: &str,
) -> Result<Vec<Value>> {
    rows_json(conn, SQL_PROFILE, user_id, PROFILE_COLS).await
}

pub(in crate::domain) async fn export_contacts(
    conn: &StorageConnection,
    user_id: &str,
) -> Result<Vec<Value>> {
    rows_json(conn, SQL_CONTACTS, user_id, CONTACTS_COLS).await
}

pub(in crate::domain) async fn export_messages(
    conn: &StorageConnection,
    user_id: &str,
) -> Result<Vec<Value>> {
    rows_json(conn, SQL_MESSAGES, user_id, MESSAGES_COLS).await
}

pub(in crate::domain) async fn export_media(
    conn: &StorageConnection,
    user_id: &str,
) -> Result<Vec<Value>> {
    // 媒体运行时表 media_object/media_ref 由 wxlike-media 特性 crate 拥有（SQLite
    // MediaDb::open 幂等建表）；platform 独立测试与 PG 部署未打开该库时表不存在。
    // 这里按方言显式探表——StorageConnection 是 SQLite/PG 双方言抽象，prepare 可能
    // 延迟到执行期才报错，不能用 `prepare().is_err()` 当缺表守卫。缺表时清单诚实返回
    // 空数组，不把"表缺失"伪装成导出失败；生产 server 起栈必开 MediaDb（media_mount）。
    // 导出 zip 产物本身经 MediaAssetPort 落到统一 media 对象根（见 domain/account.rs）。
    let media_table_exists = match conn.dialect() {
        StorageDialect::Sqlite => conn
            .query_row(
                "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'media_object'",
                params![],
                |_| Ok(true),
            )
            .await
            .optional()?
            .unwrap_or(false),
        StorageDialect::Postgres => conn
            .query_row(
                "SELECT 1 FROM information_schema.tables WHERE table_name = 'media_object'",
                params![],
                |_| Ok(true),
            )
            .await
            .optional()?
            .unwrap_or(false),
    };
    if !media_table_exists {
        return Ok(Vec::new());
    }
    rows_json(conn, SQL_MEDIA, user_id, MEDIA_COLS).await
}

pub(in crate::domain) async fn export_user_settings(
    conn: &StorageConnection,
    user_id: &str,
) -> Result<Vec<Value>> {
    rows_json(conn, SQL_USER_SETTINGS, user_id, USER_SETTINGS_COLS).await
}

/// 注销清理：八个域落到具体表的 DELETE。
///
/// 口径与 `preferences.rs` 模块头一致——**本人名下的行删掉，法定/业务必需的
/// 记录由对应域自己留着**（旧钱包/红包表已随 #684 删除，资金证据归 commerce/ledger）。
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
    // #683：旧 platform `media` 表已删除；媒体对象/引用由 wxlike-media 域按
    // owner 与逻辑引用自行 GC，平台注销清理不越界删 media_object 字节。
];

/// relations 规范表 7 条方向 DELETE 与 relations 标签表 14 条 DELETE 均已下沉到
/// [`wxlike_relations::account_purge`] 的两个薄端口（#571 方向 3），由
/// [`purge_rows`] 在 [`PURGE_DELETES_BEFORE_RELATIONS`] 与本切片之间按原顺序调用，
/// 合计并入 `"relations"` 桶。以下是其余域（commerce/content/search_index/
/// preferences）的平台内联 DELETE，顺序与原列表一致。
const PURGE_DELETES_AFTER_RELATIONS: &[(&str, &str)] = &[
    // ── 关系域 ACL / 好友标签残余（#652 子域 C）────────────────────────────
    // 规范 7 条与 14 张标签表已由 relations 薄端口覆盖；ACS 与好友私有标签不在
    // 其中，这里补齐，避免注销后残留可被用来推断关系的访问位/标签。
    // friend_acs 两个方向：本人对他人的授权位，以及他人对本人的授权位。
    ("relations", "DELETE FROM friend_acs WHERE user_id = ?1"),
    ("relations", "DELETE FROM friend_acs WHERE peer_id = ?1"),
    // friend_policy 是本人的默认访问位（无 peer 列，只删本人行）。
    ("relations", "DELETE FROM friend_policy WHERE user_id = ?1"),
    // 群成员细粒度位：按成员归属删除（群本身保留，群成员行已在规范端口删除）。
    (
        "relations",
        "DELETE FROM group_member_acs WHERE user_id = ?1",
    ),
    // 好友私有标签：本人打的标签（user_id）与他人打在本人身上的标签（friend_id）
    // 两个方向都清——好友关系已双向物理删除，标签是该关系的派生数据，无法定保留。
    ("relations", "DELETE FROM friend_tag WHERE user_id = ?1"),
    ("relations", "DELETE FROM friend_tag WHERE friend_id = ?1"),
    // ── 身份域会话/扫码/幂等残余（#652 子域 C）────────────────────────────
    // 会话侧车（auth_level/features/serial）：访问会话已在 BEFORE 段删除，
    // 侧车按 user_id 显式清，避免 PG 上 identity_session_meta 残留。
    (
        "sessions",
        "DELETE FROM identity_session_meta WHERE user_id = ?1",
    ),
    // 扫码登录票归属：哪张票是谁建的，属登录凭据派生数据，注销即清。
    (
        "sessions",
        "DELETE FROM qr_ticket_creator WHERE creator = ?1",
    ),
    // 通用幂等回执：按 (user_id, key) 归属，注销后重放历史不应保留。
    ("commerce", "DELETE FROM idempotency WHERE user_id = ?1"),
    // 余额非零在 `run_delete_job` 里就被拒绝了，走到这里必须是 0。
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

/// step-up / 登录限速桶：检查是否已封。
pub(in crate::domain) async fn throttle_check(
    conn: &StorageConnection,
    bucket: &str,
    limit: wxlike_identity::throttle::Limit,
    now: i64,
) -> Result<()> {
    Ok(wxlike_identity::throttle::check_with(conn, bucket, limit, now).await?)
}

/// 记一次限速失败（调用方用 `with_tx` 保证窗口读写原子）。
pub(in crate::domain) async fn throttle_record(
    conn: &StorageConnection,
    bucket: &str,
    limit: wxlike_identity::throttle::Limit,
    now: i64,
) -> Result<wxlike_identity::throttle::Status> {
    Ok(wxlike_identity::throttle::record_failure_with(conn, bucket, limit, now).await?)
}

/// 成功一次即清零。
pub(in crate::domain) async fn throttle_reset(
    conn: &StorageConnection,
    bucket: &str,
) -> Result<()> {
    Ok(wxlike_identity::throttle::reset_with(conn, bucket).await?)
}

#[cfg(test)]
mod pg_tests {
    use super::{deleted_at, open_delete_job, purge_rows, throttle_check, throttle_record};
    use crate::storage::params;
    use crate::storage::StorageProfile;
    use crate::Db;

    #[tokio::test]
    async fn postgres_account_jobs_are_readable() {
        let Ok(url) = std::env::var("WXLIKE_TEST_PG_URL") else {
            return;
        };
        let db = Db::open_profile(StorageProfile::Postgres { url }, None).expect("pg db");
        let user = "pg-account-user";
        db.with_tx(|conn| async move {
            conn.execute("DELETE FROM identity_job WHERE user_id = ?1", params![user])
                .await?;
            conn.execute(
                "INSERT INTO identity_job(id, user_id, kind, status, requested_at) \
                 VALUES(?1, ?2, 'delete', 'queued', ?3)",
                params!["pg-job-1", user, 7_i64],
            )
            .await?;
            let job = open_delete_job(&conn, user).await?.expect("job exists");
            assert_eq!(job.id, "pg-job-1");
            assert!(matches!(
                job.status,
                wxlike_identity::preferences::JobStatus::Queued
            ));
            Ok::<(), crate::error::PlatformError>(())
        })
        .await
        .expect("tx commit");
        let conn = db.acquire();
        assert_eq!(deleted_at(&conn, user).await.expect("deleted"), None);
        let counts = purge_rows(&conn, user).await.expect("purge");
        assert!(counts.iter().all(|(_, n)| *n == 0));
    }

    #[tokio::test]
    async fn postgres_step_up_throttle_blocks_after_one_failure() {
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
        db.with_tx(|conn| async move {
            conn.execute(
                "DELETE FROM identity_throttle WHERE bucket = ?1",
                params![bucket],
            )
            .await?;
            throttle_record(&conn, bucket, limit, 1_000).await?;
            Ok::<(), crate::error::PlatformError>(())
        })
        .await
        .expect("record failure");
        assert!(db
            .with_tx(|conn| async move { throttle_check(&conn, bucket, limit, 1_100).await })
            .await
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

    async fn count(conn: &crate::storage::StorageConnection, sql: &str, arg: &str) -> i64 {
        conn.query_row(sql, params![arg], |r| r.get::<_, i64>(0))
            .await
            .unwrap_or_else(|e| panic!("{sql} 读不出来: {e}"))
    }

    /// 按真实外键顺序播种标签子行的父行（#652 子域 C）：连接在打开时已置
    /// `PRAGMA foreign_keys = ON`（见 storage.rs），这里显式再置一次以锁定意图，
    /// 绝不在测试里关闭约束。先 users，再 groups/communities/publishers/articles/
    /// video_posts/moments/statuses/sticker_packs/stickers，最后才是标签子行。
    async fn seed_label_parents(conn: &crate::storage::StorageConnection) {
        for id in ["u1", "u2", "u3", "creator1", "fan1"] {
            conn.execute(
                "INSERT INTO users(id, name, pw_salt, pw_hash, pw_rounds, created_at) \
                 VALUES(?1, ?1, 's', 'h', 1, 1000)",
                params![id],
            )
            .await
            .expect("seed user");
        }
        conn.execute(
            "INSERT INTO groups(id, name, owner_uid, created_at) VALUES('g1','g1','u1',1000)",
            params![],
        )
        .await
        .expect("seed group");
        conn.execute(
            "INSERT INTO communities(id, name, owner_uid, created_at) \
             VALUES('c1','c1','u1',1000)",
            params![],
        )
        .await
        .expect("seed community");
        // channel_role 由 v6 migrate_communities 建表，带 channels 外键与
        // role CHECK（relations SCHEMA 的无 FK 版本因 IF NOT EXISTS 被跳过），
        // 故必须先种 channels 父行，role 取合法值 'member'。
        conn.execute(
            "INSERT INTO channels(id, community_id, name, created_at) \
             VALUES('ch1','c1','ch1',1000)",
            params![],
        )
        .await
        .expect("seed channel");
        conn.execute(
            "INSERT INTO publishers(id, owner, name, created_at) \
             VALUES('p1','u1','p1',1000)",
            params![],
        )
        .await
        .expect("seed publisher");
        conn.execute(
            "INSERT INTO articles(id, publisher_id, author, created_at, updated_at) \
             VALUES('a1','p1','u1',1000,1000)",
            params![],
        )
        .await
        .expect("seed article");
        conn.execute(
            "INSERT INTO video_posts(id, author, media_id, created_at) \
             VALUES('v1','u1','m',1000)",
            params![],
        )
        .await
        .expect("seed video");
        conn.execute(
            "INSERT INTO moments(id, author, created_at) VALUES('m1','u1',1000)",
            params![],
        )
        .await
        .expect("seed moment");
        conn.execute(
            "INSERT INTO statuses(id, owner, kind, created_at, updated_at, expires_at) \
             VALUES('s1','u1','text',1000,1000,9999999999999)",
            params![],
        )
        .await
        .expect("seed status");
        conn.execute(
            "INSERT INTO sticker_packs(id, owner, name, license, created_at) \
             VALUES('pk1','u1','pk','MIT',1000)",
            params![],
        )
        .await
        .expect("seed sticker pack");
        conn.execute(
            "INSERT INTO stickers(id, pack_id, media_id, created_at) \
             VALUES('st1','pk1','m',1000)",
            params![],
        )
        .await
        .expect("seed sticker");
    }

    #[tokio::test]
    async fn purge_rows_runs_relations_labels_port_buckets_and_is_idempotent() {
        let db = Db::open_profile(StorageProfile::Sqlite { path: None }, None).expect("sqlite db");
        // 显式保留外键约束：purge 必须在真实 schema 约束下按子→父顺序删成功，
        // 而不是靠 PRAGMA foreign_keys = OFF 绕过（#652 子域 C）。
        db.sqlite_maintain(|c| {
            c.execute_batch("PRAGMA foreign_keys = ON")
                .map_err(crate::error::PlatformError::from)
        })
        .expect("fk on");

        let conn = db.acquire();
        seed_label_parents(&conn).await;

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
        for sql in seeds {
            conn.execute(sql, params![]).await.expect("seed label row");
        }
        // 第三方 u2 隔离行（含 video_follows 两个方向）。
        conn.execute(
            "INSERT INTO group_mutes(group_id,user_id,until_ms) VALUES('g1','u2',1000)",
            params![],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO video_follows(user_id,creator,created_at) VALUES('u2','u3',1000)",
            params![],
        )
        .await
        .unwrap();

        let counts = purge_rows(&conn, "u1").await.expect("purge");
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
            )
            .await,
            0
        );
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM video_follows WHERE user_id = ?1 OR creator = ?1",
                "u1"
            )
            .await,
            0
        );
        // 第三方行保留（用户隔离）。
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM group_mutes WHERE user_id = ?1",
                "u2"
            )
            .await,
            1
        );
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM video_follows WHERE user_id = ?1 OR creator = ?1",
                "u2"
            )
            .await,
            1
        );
        // groups/communities 因 owner 外键无 CASCADE 而保留（用户行只匿名化），
        // 标签子行已先于父行删除，FK=ON 下整段 purge 不报错即证明顺序正确。
        assert_eq!(
            count(&conn, "SELECT COUNT(*) FROM groups WHERE id = ?1", "g1").await,
            1
        );
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM communities WHERE id = ?1",
                "c1"
            )
            .await,
            1
        );

        // 幂等：第二次清理 relations 桶为 0，不报错。
        let counts2 = purge_rows(&conn, "u1").await.expect("purge again");
        let relations2 = counts2
            .iter()
            .find(|(domain, _)| *domain == "relations")
            .map(|(_, n)| *n)
            .unwrap_or(0);
        assert_eq!(relations2, 0);
    }

    /// #652 子域 C：注销残余表（ACS/好友标签/会话侧车/扫码票/通用幂等）必须被
    /// 显式清掉，且按用户隔离；域摘要桶形状保持 `Vec<(domain, n)>` 不变。
    #[tokio::test]
    async fn purge_rows_clears_acs_tag_session_qr_idempotency_residuals() {
        let db = Db::open_profile(StorageProfile::Sqlite { path: None }, None).expect("sqlite db");
        db.sqlite_maintain(|c| {
            c.execute_batch("PRAGMA foreign_keys = ON")
                .map_err(crate::error::PlatformError::from)
        })
        .expect("fk on");
        let conn = db.acquire();
        for id in ["u1", "u2"] {
            conn.execute(
                "INSERT INTO users(id, name, pw_salt, pw_hash, pw_rounds, created_at) \
                 VALUES(?1, ?1, 's', 'h', 1, 1000)",
                params![id],
            )
            .await
            .expect("seed user");
        }
        // u1 残余行：ACS 两方向 + 本人默认策略 + 群 ACL + 好友标签两方向。
        conn.execute(
            "INSERT INTO friend_acs(user_id, peer_id, mode_want, mode_given, updated_at) \
             VALUES('u1','peer1','','',1000)",
            params![],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO friend_acs(user_id, peer_id, mode_want, mode_given, updated_at) \
             VALUES('peer2','u1','','',1000)",
            params![],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO friend_policy(user_id, access_auth, access_anon, updated_at) \
             VALUES('u1','','',1000)",
            params![],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO group_member_acs(group_id, user_id, mode_want, mode_given, updated_at) \
             VALUES('g1','u1','','',1000)",
            params![],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO friend_tag(user_id, friend_id, tag, created_at) \
             VALUES('u1','f1','t1',1000)",
            params![],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO friend_tag(user_id, friend_id, tag, created_at) \
             VALUES('f2','u1','t2',1000)",
            params![],
        )
        .await
        .unwrap();
        // 身份域残余。
        conn.execute(
            "INSERT INTO identity_session_meta(sid, user_id, issued_at, expires_at) \
             VALUES('s1','u1',1000,9999999999999)",
            params![],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO qr_ticket_creator(ticket_id, creator, verifier, created_at) \
             VALUES('t1','u1','v',1000)",
            params![],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO idempotency(user_id, key, request_hash, response, created_at) \
             VALUES('u1','k1','h','{}',1000)",
            params![],
        )
        .await
        .unwrap();
        // u2 隔离行：必须原样保留。
        conn.execute(
            "INSERT INTO friend_acs(user_id, peer_id, mode_want, mode_given, updated_at) \
             VALUES('u2','peer9','','',1000)",
            params![],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO friend_tag(user_id, friend_id, tag, created_at) \
             VALUES('u2','f9','t9',1000)",
            params![],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO identity_session_meta(sid, user_id, issued_at, expires_at) \
             VALUES('s2','u2',1000,9999999999999)",
            params![],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO qr_ticket_creator(ticket_id, creator, verifier, created_at) \
             VALUES('t2','u2','v',1000)",
            params![],
        )
        .await
        .unwrap();
        conn.execute(
            "INSERT INTO idempotency(user_id, key, request_hash, response, created_at) \
             VALUES('u2','k2','h','{}',1000)",
            params![],
        )
        .await
        .unwrap();

        let counts = purge_rows(&conn, "u1").await.expect("purge residuals");
        let bucket = |name: &str| {
            counts
                .iter()
                .find(|(d, _)| *d == name)
                .map(|(_, n)| *n)
                .unwrap_or(0)
        };
        // relations：friend_acs 2 + friend_policy 1 + group_member_acs 1 + friend_tag 2 = 6。
        assert_eq!(bucket("relations"), 6);
        // sessions：identity_session_meta 1 + qr_ticket_creator 1 = 2。
        assert_eq!(bucket("sessions"), 2);
        // commerce：通用幂等 idempotency 1（旧 wallet_idem/wallets 表已随 #684 删除）。
        assert_eq!(bucket("commerce"), 1);

        for (table, where_col) in [
            ("friend_acs", "user_id = 'u1' OR peer_id = 'u1'"),
            ("friend_policy", "user_id = 'u1'"),
            ("group_member_acs", "user_id = 'u1'"),
            ("friend_tag", "user_id = 'u1' OR friend_id = 'u1'"),
            ("identity_session_meta", "user_id = 'u1'"),
            ("qr_ticket_creator", "creator = 'u1'"),
            ("idempotency", "user_id = 'u1'"),
        ] {
            let n: i64 = conn
                .query_row(
                    &format!("SELECT COUNT(*) FROM {table} WHERE {where_col}"),
                    params![],
                    |r| r.get(0),
                )
                .await
                .unwrap();
            assert_eq!(n, 0, "{table} 的 u1 残余行应被清空");
        }
        // u2 行保留（用户隔离）。
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM friend_acs WHERE user_id = ?1",
                "u2"
            )
            .await,
            1
        );
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM friend_tag WHERE user_id = ?1",
                "u2"
            )
            .await,
            1
        );
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM identity_session_meta WHERE user_id = ?1",
                "u2"
            )
            .await,
            1
        );
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM qr_ticket_creator WHERE creator = ?1",
                "u2"
            )
            .await,
            1
        );
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM idempotency WHERE user_id = ?1",
                "u2"
            )
            .await,
            1
        );
        // 幂等：第二次清理全部 0。
        let again = purge_rows(&conn, "u1").await.expect("purge again");
        assert!(again.iter().all(|(_, n)| *n == 0));
    }
}
