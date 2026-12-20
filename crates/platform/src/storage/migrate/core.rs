//! `SqliteStorage` 的 schema 迁移链：建表 + 老库原地补列。
//!
//! M-01：链是**版本化 + 原子**的——每一步是 [`MIGRATIONS`] 里的一条（版本号、
//! 名字、`apply(&Connection)`），已应用的版本记在 `schema_migrations` 表里，
//! 重启只跑差集；整条链在同一个 `BEGIN IMMEDIATE` 事务里，任何一步失败都回滚
//! 到迁移前，不会留下半套 schema。并发启动由 SQLite 写锁 + `busy_timeout`
//! 串行化（`configure_sqlite` 已设 5s）。
//!
//! 老库（本表还不存在时建的库）走同一条路径：所有步骤都幂等（`IF NOT EXISTS`
//! / `has_column`），整链跑完后一次性记满版本，等价于一次基线，不需要猜它停在
//! 旧链的哪一步。顺序集中在 [`SqliteStorage::run_all`]，存储端口只调一次；
//! 以后接 PostgreSQL 时，迁移链与端口生命周期不会继续缠在同一个文件里。

use super::super::schema::{SCHEMA, SCHEMA_G05, SCHEMA_P4};
use super::super::SqliteStorage;
use crate::error::Result;
use rusqlite::{params, Connection, TransactionBehavior};

// 迁移链版本号（MIGRATIONS 按版本升序；10/16 为常见值，其余提常量消除魔法数字）。
const V11: u32 = 11;
const V12: u32 = 12;
const V13: u32 = 13;
const V14: u32 = 14;
const V15: u32 = 15;
const V17: u32 = 17;
const V18: u32 = 18;
const V19: u32 = 19;
const V20: u32 = 20;

impl SqliteStorage {
    /// 跑迁移链。版本表决定"还差哪几步"，整条链在一个事务里（M-01）。
    // 拆分后本文件位于 `storage::migrate::core`，`pub(super)` 只到 `migrate`
    // 入口；`storage.rs` 仍需调用，故按原可见域显式标为 `pub(in crate::storage)`。
    pub(in crate::storage) fn run_all(&self) -> Result<()> {
        let mut c = self.lock();
        apply_migrations(&mut c, MIGRATIONS)
    }
}

/// 迁移链的一步：版本号是 `schema_migrations` 的主键，名字只用于人读。
pub(super) struct Migration {
    pub version: u32,
    pub name: &'static str,
    pub apply: fn(&Connection) -> Result<()>,
}

/// 顺序本身是契约：先建基表，再补列/回填；新步骤只追加版本号，不改旧号。
pub(super) const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "core_schema",
        apply: migrate,
    },
    Migration {
        version: 2,
        name: "friends_meta",
        apply: migrate_friends_meta,
    },
    Migration {
        version: 3,
        name: "groups_admin",
        apply: migrate_groups_admin,
    },
    Migration {
        version: 4,
        name: "security_columns",
        apply: migrate_security_columns,
    },
    Migration {
        version: 5,
        name: "p4_tables",
        apply: migrate_p4,
    },
    Migration {
        version: 6,
        name: "communities",
        apply: migrate_communities,
    },
    Migration {
        version: 7,
        name: "prekey_signature",
        apply: migrate_prekey_signature,
    },
    Migration {
        version: 8,
        name: "identity",
        apply: migrate_identity,
    },
    Migration {
        version: 9,
        name: "relations",
        apply: migrate_relations,
    },
    Migration {
        version: 10,
        name: "g05",
        apply: migrate_g05,
    },
    Migration {
        version: V11,
        name: "round5",
        apply: migrate_round5,
    },
    Migration {
        version: V12,
        name: "account_deleted_at",
        apply: migrate_account,
    },
    Migration {
        version: V13,
        name: "governance_columns",
        apply: migrate_governance_columns,
    },
    Migration {
        version: V14,
        name: "wallet_idem_state_lease",
        apply: migrate_wallet_idem_state,
    },
    Migration {
        version: V15,
        name: "generic_idempotency_user_hash",
        apply: migrate_generic_idempotency_user_hash,
    },
    Migration {
        version: 16,
        name: "generic_idempotency_state_lease",
        apply: migrate_generic_idempotency_state,
    },
    Migration {
        version: V17,
        name: "mobile_profile_friends",
        apply: migrate_mobile_profile_friends,
    },
    Migration {
        version: V18,
        name: "group_mentions",
        apply: migrate_group_mentions,
    },
    Migration {
        version: V19,
        name: "call_session_signaling",
        apply: migrate_call_session,
    },
    Migration {
        version: V20,
        name: "group_members_version",
        apply: migrate_group_members_version,
    },
];

/// 版本化 + 原子化的迁移执行器（M-01）。
///
/// * `BEGIN IMMEDIATE` 先拿写锁：两个进程同时启动时，后到的那个在
///   `busy_timeout`（见 `configure_sqlite`）内等锁，不会两边各跑一半；
/// * 已记录的版本直接跳过，重启只补差集；
/// * 每条成功后**在同一事务里**写 `schema_migrations`，任何一步失败都整链
///   回滚——不会留下"表建了一半、版本却记上了"的库。
///
/// 老库（版本表还不存在的库）走同一条路径：所有步骤都是幂等的，整链跑完后
/// 一次性记满全部版本，等价于一次基线，不需要猜它停在旧链的哪一步。
fn apply_migrations(c: &mut Connection, migrations: &[Migration]) -> Result<()> {
    let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version    INTEGER PRIMARY KEY,
            name       TEXT NOT NULL,
            applied_at INTEGER NOT NULL
        );",
    )?;
    let mut applied = std::collections::HashSet::new();
    {
        let mut stmt = tx.prepare("SELECT version FROM schema_migrations")?;
        let rows = stmt.query_map([], |r| r.get::<_, u32>(0))?;
        for version in rows {
            applied.insert(version?);
        }
    }
    for migration in migrations {
        if applied.contains(&migration.version) {
            continue;
        }
        (migration.apply)(&tx)?;
        tx.execute(
            "INSERT INTO schema_migrations (version, name, applied_at) VALUES (?1, ?2, ?3)",
            params![
                migration.version,
                migration.name,
                wxlike_core::types::now_ms() as i64
            ],
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// G02-05（#114）注销：**排队标记**。
///
/// `deleted_at` 只回答一件事——"这个账号已经不再属于活人"。所有发凭证的
/// 入口（登录口令校验、会话签发）都按它 fail-closed，因此**不等 worker 跑完
/// 清理，账号的数据就已经取不到了**；行本身保留到清理完成，`groups.owner_uid`
/// 这类没有 CASCADE 的外键才不会因为一次 DELETE 把整条链顶回来。
///
/// 原地补列（与 `migrate_security_columns` 同一手法）：老行 `NULL` = 未注销。
fn migrate_account(c: &Connection) -> Result<()> {
    add_columns(c, &[("users", "deleted_at", "INTEGER")])
}

/// G02-09 治理镜像列（schema/proposals/G02/governance.sql，集成请求
/// REQ-G00-governance-users-migration）：users 表归平台，治理状态要在
/// 平台登录/会话路径可读。域自有表（identity_user_governance 等）已随
/// `wxlike_identity::migrate` 幂等落地；这三个补列是**镜像**，权威在域表。
fn migrate_governance_columns(c: &Connection) -> Result<()> {
    add_columns(
        c,
        &[
            ("users", "suspended", "INTEGER NOT NULL DEFAULT 0"),
            ("users", "disabled", "INTEGER NOT NULL DEFAULT 0"),
            ("users", "suspended_until_ms", "INTEGER"),
        ],
    )
}

/// `wallet_idem` 与通用 `idempotency` 共用的"建新表 → 拷数据 → DROP →
/// RENAME"重建 + 状态索引。两张表列形状一致（`state` / `lease_until_ms` /
/// 可空 `response`），仅表名与索引名不同；旧行统一回填 `state='done'`、
/// `lease_until_ms=0`，不丢任何用户数据。表名/索引名只来自迁移常量，不接受
/// 外部输入，可安全内插进 DDL。
fn rebuild_idem_table(c: &Connection, table: &str, index: &str) -> Result<()> {
    if !has_column(c, table, "state")? {
        c.execute_batch(&format!(
            "CREATE TABLE {table}_new ( user_id TEXT NOT NULL, key TEXT NOT NULL, request_hash TEXT NOT NULL, response TEXT, state TEXT NOT NULL DEFAULT 'done', lease_until_ms INTEGER NOT NULL DEFAULT 0, created_at INTEGER NOT NULL, PRIMARY KEY (user_id, key) ); INSERT INTO {table}_new(user_id, key, request_hash, response, state, lease_until_ms, created_at) SELECT user_id, key, request_hash, response, 'done', 0, created_at FROM {table}; DROP TABLE {table}; ALTER TABLE {table}_new RENAME TO {table};",
        ))?;
    }
    c.execute_batch(&format!(
        "CREATE INDEX IF NOT EXISTS {index} ON {table}(state, lease_until_ms);"
    ))?;
    Ok(())
}

/// P0 资金幂等：`wallet_idem` 从"事后落库的纯回执表"升级为"事务内占位表"。
///
/// 旧形状（v11）：`response TEXT NOT NULL`、无状态、无租约，业务提交后才
/// 插一行，崩溃窗口内重试会双扣。新形状：`state`（`in_progress`/`done`）、
/// `lease_until_ms`（租约过期可接管）、可空 `response`（`done` 时同事务回写），
/// 由 [`rebuild_idem_table`] 完成重建，旧行回填 `done`，不丢数据。
fn migrate_wallet_idem_state(c: &Connection) -> Result<()> {
    rebuild_idem_table(c, "wallet_idem", "idx_wallet_idem_state")
}

/// S-04/S-17：通用 `idempotency` 表从"裸 `key` 主键、无 user 维度、无参数
/// 指纹"升级为 `(user_id, key)` 复合主键 + `request_hash`。
///
/// 旧行无法还原归属用户，`user_id`/`request_hash` 回填默认空串（升级后旧键
/// 的重放历史不保证命中，属可接受的一次性边界；新请求全部带 actor 前缀与
/// 指纹）。SQLite 不能改主键，用"建新表 → 拷数据 → DROP → RENAME"重建，
/// 不丢旧回执。
fn migrate_generic_idempotency_user_hash(c: &Connection) -> Result<()> {
    if !has_column(c, "idempotency", "user_id")? {
        c.execute_batch(
            "CREATE TABLE idempotency_new ( user_id TEXT NOT NULL DEFAULT '', key TEXT NOT NULL, request_hash TEXT NOT NULL DEFAULT '', response TEXT NOT NULL, created_at INTEGER NOT NULL, PRIMARY KEY (user_id, key) ); INSERT INTO idempotency_new(user_id, key, request_hash, response, created_at) SELECT '', key, '', response, created_at FROM idempotency; DROP TABLE idempotency; ALTER TABLE idempotency_new RENAME TO idempotency;",
        )?;
    }
    Ok(())
}

/// S-04：通用 `idempotency` 表对齐 `wallet_idem` 的事务内占位形状——
/// `state`（`in_progress`/`done`）+ `lease_until_ms`（租约过期接管），
/// `response` 放开 NOT NULL（占位阶段为 NULL，`done` 时同事务回写）。
///
/// SQLite 不能 `ALTER COLUMN` 改可空，沿用 v14/v15 的"建新表 → 拷数据 →
/// DROP → RENAME"重建；旧回执统一回填 `state='done'`、`lease_until_ms=0`，
/// 不丢任何用户数据。新库走 v1 建表（已是新形状），本步探测到 `state` 列即跳过。
fn migrate_generic_idempotency_state(c: &Connection) -> Result<()> {
    rebuild_idem_table(c, "idempotency", "idx_idempotency_state")
}

/// 审计第 5 轮：两个小表——
/// * `qr_ticket_creator`：扫码登录 HTTP 适配层的归属表（哪张票是谁建的，
///   以及服务端持有的 PKCE verifier——见 `qr_login` 模块头）。规则本体在
///   `identity_qr`（features crate 建），这里只补 HTTP 面需要的映射；
/// * `wallet_idem`：钱包写接口的幂等键（`Idempotency-Key` → 24h 内重放
///   同一结果），见 `wallet` 模块。
fn migrate_round5(c: &Connection) -> Result<()> {
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS qr_ticket_creator (
                ticket_id   TEXT PRIMARY KEY,
                creator     TEXT NOT NULL,
                verifier    TEXT NOT NULL,
                created_at  INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS wallet_idem (
                user_id      TEXT NOT NULL,
                key          TEXT NOT NULL,
                request_hash TEXT NOT NULL,
                response     TEXT NOT NULL,
                created_at   INTEGER NOT NULL,
                PRIMARY KEY (user_id, key)
            );",
    )?;
    Ok(())
}

/// G02-02：关系域补充表（群可见性 / 解散、好友标签、关系审计）。
/// 与身份域同理：DDL 在 features crate 里，这里只执行。
fn migrate_relations(c: &Connection) -> Result<()> {
    wxlike_relations::migrate(c)?;
    Ok(())
}

/// G02-01：身份域的刷新链 / step-up / 设备表。建表语句在 features crate 里
/// （`crates/features/identity`），这里只负责在平台库上执行——规则只有一份。
fn migrate_identity(c: &Connection) -> Result<()> {
    wxlike_identity::migrate(c)?;
    Ok(())
}

/// AR-1（第四轮审计 C-1）：prekey 目录补签名列。老库的既有 bundle 无
/// 签名，客户端验签 fail-closed 会拒绝它们——属主重新 publish 即恢复，
/// 这是把"服务端可换身份密钥"的口子关上的代价，见 docs/threat-model.md。
/// G05 内容/社交/收藏/检索：新增表 + 对既有 moments/favorites 的增量列。
///
/// 回滚兼容：所有新表都是 `IF NOT EXISTS`，新列只增不删；旧二进制读带新列
/// 的库时按显式列名查询，不受影响。删除本迁移的代码**不会**回收列，也不需要。
fn migrate_g05(c: &Connection) -> Result<()> {
    c.execute_batch(SCHEMA_G05)?;
    add_columns(
        c,
        &[
            ("moments", "audience_group", "TEXT NOT NULL DEFAULT ''"),
            (
                "favorites",
                "source_kind",
                "TEXT NOT NULL DEFAULT 'message'",
            ),
            ("favorites", "source_id", "TEXT NOT NULL DEFAULT ''"),
            ("favorites", "snapshot_label", "TEXT NOT NULL DEFAULT ''"),
            ("favorites", "sort_order", "INTEGER NOT NULL DEFAULT 0"),
            ("favorites", "revoked", "INTEGER NOT NULL DEFAULT 0"),
        ],
    )?;
    // 必须在增量列之后建：旧库的 favorites 先补 source_kind/source_id 才能
    // 建这个部分唯一索引。
    c.execute_batch(
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_favorites_object
                 ON favorites(user_id, source_kind, source_id) WHERE source_id <> '';",
    )?;
    Ok(())
}

fn has_column(c: &Connection, table: &str, col: &str) -> Result<bool> {
    let mut stmt = c.prepare(&format!("PRAGMA table_info({table})"))?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
    for name in rows {
        if name? == col {
            return Ok(true);
        }
    }
    Ok(false)
}

/// 老库原地补列的统一手法：逐列 `has_column` 判定后执行
/// `ALTER TABLE ... ADD COLUMN`。表名/列名/DDL 全部来自迁移代码里的编译期
/// 常量，不接受外部输入；语义与各迁移里手写的 `PRAGMA table_info` 快照 +
/// 条件 `ALTER` 完全一致（列名互不相同，快照新旧不影响判定）。
fn add_columns(c: &Connection, columns: &[(&str, &str, &str)]) -> Result<()> {
    for (table, col, ddl) in columns {
        if !has_column(c, table, col)? {
            c.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {col} {ddl};"))?;
        }
    }
    Ok(())
}

fn migrate_prekey_signature(c: &Connection) -> Result<()> {
    add_columns(
        c,
        &[("prekey_bundles", "signature", "TEXT NOT NULL DEFAULT ''")],
    )
}

/// P4 表：人机校验、恢复码、对账、举报工单、秘密聊天设置、审核挂起队列，
/// 以及会话的设备列（设备管理页要按设备下线）。
fn migrate_p4(c: &Connection) -> Result<()> {
    // 建表之后还有"老库补列 + 回填"的活，所以这里要留住连接。
    c.execute_batch(SCHEMA_P4)?;

    // 会话表补设备列（设备管理页：按设备下线、最近活跃）
    add_columns(
        c,
        &[
            ("sessions", "sid", "TEXT"),
            ("sessions", "device_id", "TEXT NOT NULL DEFAULT ''"),
            ("sessions", "device_name", "TEXT NOT NULL DEFAULT ''"),
            ("sessions", "ip", "TEXT NOT NULL DEFAULT ''"),
            ("sessions", "last_seen", "INTEGER NOT NULL DEFAULT 0"),
        ],
    )?;
    // media 补 conv_id（issue #14）：老库里的媒体没有归属会话，
    // 只能由上传者自己取——宁可严一点，也不要默认公开。
    add_columns(
        c,
        &[
            ("media", "conv_id", "TEXT NOT NULL DEFAULT ''"),
            ("media", "public", "INTEGER NOT NULL DEFAULT 0"),
        ],
    )?;

    // 老会话没有 sid：补一个（12 hex），保证设备页能寻址
    let missing: Vec<String> = {
        let mut stmt = c.prepare("SELECT token FROM sessions WHERE sid IS NULL OR sid = ''")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        rows.collect::<std::result::Result<Vec<_>, _>>()?
    };
    for token in missing {
        let sid = crate::auth::random_hex(6);
        c.execute(
            "UPDATE sessions SET sid = ?1 WHERE token = ?2",
            rusqlite::params![sid, token],
        )?;
    }
    Ok(())
}

/// Zone C · C1/C3：频道级角色表 + 话题订阅的静音列。
///
/// `channel_role` 是**新表**，直接建；`thread_subs.muted` 走"老库原地补列"
/// （与 `migrate_groups_admin` 同一手法）：没有旧行要搬迁，缺列就是缺功能。
///
/// 角色名写字符串而不是复用 `community_members` 的整数编号：社区级三档
/// （0 成员 / 1 群主 / 2 管理员）里**没有 guest**，而频道级必须能表达
/// "只看不能传附件"。整数字典两套并存迟早会有人拿错，字符串自带可读性。
fn migrate_communities(c: &Connection) -> Result<()> {
    c.execute_batch(
        r#"
            -- 频道级角色：有行才覆盖社区角色，无行则继承（见 communities.rs）
            CREATE TABLE IF NOT EXISTS channel_role (
                channel_id TEXT NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
                user_id    TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                role       TEXT NOT NULL CHECK (role IN ('owner','moderator','member','guest')),
                granted_by TEXT NOT NULL DEFAULT '',
                created_at INTEGER NOT NULL,
                PRIMARY KEY (channel_id, user_id)
            );
            CREATE INDEX IF NOT EXISTS idx_channel_role_user
                ON channel_role(user_id, channel_id);
            "#,
    )?;

    add_columns(c, &[("thread_subs", "muted", "INTEGER NOT NULL DEFAULT 0")])
}

fn migrate(c: &Connection) -> Result<()> {
    c.execute_batch(SCHEMA)?;
    Ok(())
}

/// P4 安全列（pw_algo/totp_*）：老库原地补列。
fn migrate_security_columns(c: &Connection) -> Result<()> {
    add_columns(
        c,
        &[
            ("users", "pw_algo", "TEXT NOT NULL DEFAULT 'pbkdf2'"),
            ("users", "totp_secret", "TEXT"),
            ("users", "totp_enabled", "INTEGER NOT NULL DEFAULT 0"),
            // #669 #11：TOTP 防重放时间步（可空，NULL=尚未消费过）。
            ("users", "totp_last_step", "INTEGER"),
        ],
    )
}

/// P3 群管理列（公告/审批开关/全员禁言）：老库原地补列。
fn migrate_groups_admin(c: &Connection) -> Result<()> {
    add_columns(
        c,
        &[
            ("groups", "announcement", "TEXT NOT NULL DEFAULT ''"),
            ("groups", "approval", "INTEGER NOT NULL DEFAULT 0"),
            ("groups", "all_muted", "INTEGER NOT NULL DEFAULT 0"),
        ],
    )
}

/// P0 群聊端到端：@提及服务端台账（新表，老库幂等创建）。
/// SQLite 与 PG 双兼容：DDL 只用 TEXT/INTEGER 与 `IF NOT EXISTS`，
/// PG 对应提案见 `schema/proposals/G05/0003_content_pg_compat.sql`。
fn migrate_group_mentions(c: &Connection) -> Result<()> {
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS group_mentions (
            group_id          TEXT NOT NULL REFERENCES groups(id) ON DELETE CASCADE,
            message_id        TEXT NOT NULL,
            sender_id         TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            mentioned_user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            created_at        INTEGER NOT NULL,
            PRIMARY KEY (group_id, message_id, mentioned_user_id)
        );
        CREATE INDEX IF NOT EXISTS idx_gm_mention_user
            ON group_mentions(mentioned_user_id, created_at);",
    )?;
    Ok(())
}

/// P2 通话信令：1v1 通话会话表（服务端权威状态机，持久化）。
/// 媒体面不在此表：SFU/DTLS-SRTP 与 TURN 凭据由独立媒体平面承接（见报告）。
fn migrate_call_session(c: &Connection) -> Result<()> {
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS call_session (
            id         TEXT PRIMARY KEY,
            conv_id    TEXT NOT NULL DEFAULT '',
            caller_id  TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            callee_id  TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            kind       TEXT NOT NULL DEFAULT 'audio' CHECK (kind IN ('audio','video')),
            state      TEXT NOT NULL DEFAULT 'ringing',
            created_at INTEGER NOT NULL,
            ended_at   INTEGER NOT NULL DEFAULT 0
        );
        CREATE INDEX IF NOT EXISTS idx_call_session_callee
            ON call_session(callee_id, state);
        CREATE INDEX IF NOT EXISTS idx_call_session_conv
            ON call_session(conv_id);",
    )?;
    Ok(())
}

/// #636 P2：群成员名单的跨节点缓存版本。
///
/// `groups.members_version` 是群成员名单（`group_members.user_id` 集合）的单调
/// 版本号：成员行任何 INSERT/DELETE 都由触发器在**同一连接、同一语句**内原子
/// 自增，覆盖平台域方法、邀请/审批直入、治理外部 crate 与账号注销清理等所有
/// 写路径，不依赖每个调用点记得 bump。各节点进程内缓存（`Platform.group_cache`）
/// 读时比对该版本，落后即回库重载——跨节点失效由 DB 版本校验完成，不靠短 TTL。
///
/// 老库原地补列（`add_columns` 幂等）；触发器 `IF NOT EXISTS` 幂等。PG 对应
/// 提案见 `schema/proposals/G02/0012_group_members_version_pg.sql`。
fn migrate_group_members_version(c: &Connection) -> Result<()> {
    add_columns(
        c,
        &[("groups", "members_version", "INTEGER NOT NULL DEFAULT 0")],
    )?;
    c.execute_batch(
        "CREATE TRIGGER IF NOT EXISTS trg_group_members_ai
             AFTER INSERT ON group_members
             BEGIN
                 UPDATE groups SET members_version = members_version + 1
                  WHERE id = NEW.group_id;
             END;
         CREATE TRIGGER IF NOT EXISTS trg_group_members_ad
             AFTER DELETE ON group_members
             BEGIN
                 UPDATE groups SET members_version = members_version + 1
                  WHERE id = OLD.group_id;
             END;",
    )?;
    Ok(())
}

/// P3 关系元数据列（星标/标签/分组）：老库原地补列，无重写。
fn migrate_friends_meta(c: &Connection) -> Result<()> {
    add_columns(
        c,
        &[
            ("friends", "starred", "INTEGER NOT NULL DEFAULT 0"),
            ("friends", "tags", "TEXT NOT NULL DEFAULT '[]'"),
            ("friends", "friend_group", "TEXT NOT NULL DEFAULT ''"),
        ],
    )
}

/// 移动端真实化（2026-12）：users 补 gender/region/phone 三列。
///
/// * gender/region 是可公开的展示字段（好友列表/好友 profile 可见）；
/// * phone 是本人敏感字段，只在 `/api/me` 与本人 profile 投影，好友列表与
///   公开 profile 不返回。手机号查找的限流复用 wxlike-risk 的
///   `FriendRequest` 动作 + 专用 per-user 键（`phone-lookup:{uid}`），
///   不新增表，因此这里也没有新表需要 PG proposals 对齐。
///
/// 老库原地补列，默认空串，旧客户端读到缺省值不崩。
fn migrate_mobile_profile_friends(c: &Connection) -> Result<()> {
    add_columns(
        c,
        &[
            ("users", "gender", "TEXT NOT NULL DEFAULT ''"),
            ("users", "region", "TEXT NOT NULL DEFAULT ''"),
            ("users", "phone", "TEXT NOT NULL DEFAULT ''"),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn memory() -> Connection {
        Connection::open_in_memory().expect("in-memory sqlite")
    }

    fn applied_versions(c: &Connection) -> Vec<u32> {
        let mut stmt = c
            .prepare("SELECT version FROM schema_migrations ORDER BY version")
            .expect("version table exists");
        let rows = stmt.query_map([], |r| r.get::<_, u32>(0)).expect("query");
        rows.map(|r| r.expect("row")).collect()
    }

    #[test]
    fn the_chain_records_every_version_once() {
        let mut c = memory();
        apply_migrations(&mut c, MIGRATIONS).expect("fresh migrate");
        let versions = applied_versions(&c);
        assert_eq!(versions.len(), MIGRATIONS.len());
        assert_eq!(versions.first(), Some(&1));
        assert_eq!(versions.last(), Some(&20));
        // 版本记上了，表也要真的建出来——不能只写台账不干活
        let users: i64 = c
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'users'",
                [],
                |r| r.get(0),
            )
            .expect("sqlite_master");
        assert_eq!(users, 1);
    }

    #[test]
    fn a_recorded_version_is_never_applied_again() {
        fn create(c: &Connection) -> Result<()> {
            c.execute_batch("CREATE TABLE m01_once (id INTEGER);")?;
            Ok(())
        }
        fn must_not_run(_: &Connection) -> Result<()> {
            panic!("已记录的版本被重跑了");
        }
        let mut c = memory();
        let first = [Migration {
            version: 1,
            name: "first",
            apply: create,
        }];
        apply_migrations(&mut c, &first).expect("first run");
        let replay = [Migration {
            version: 1,
            name: "first",
            apply: must_not_run,
        }];
        apply_migrations(&mut c, &replay).expect("recorded version is skipped");
        assert_eq!(applied_versions(&c), vec![1]);
    }

    #[test]
    fn concurrent_startups_serialise_on_one_chain() {
        let path = std::env::temp_dir().join(format!(
            "wxlike-m01-boot-{}-{:?}.db",
            std::process::id(),
            std::thread::current().id()
        ));
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
        let mut handles = Vec::new();
        for _ in 0..4 {
            let path = path.clone();
            handles.push(std::thread::spawn(move || {
                let mut c = Connection::open(&path).expect("open");
                c.execute_batch(
                    "PRAGMA busy_timeout = 10000;
                     PRAGMA foreign_keys = ON;",
                )
                .expect("pragmas");
                apply_migrations(&mut c, MIGRATIONS)
            }));
        }
        for handle in handles {
            handle.join().expect("join").expect("concurrent migrate");
        }
        let c = Connection::open(&path).expect("reopen");
        assert_eq!(applied_versions(&c).len(), 20, "四条链只能记一份版本");
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
    }

    #[test]
    fn an_old_database_is_upgraded_and_baselined() {
        // 模拟 M-01 之前的库：旧链跑到第 8 步、没有版本表，重启后新代码接手。
        let path = std::env::temp_dir().join(format!(
            "wxlike-m01-legacy-{}-{:?}.db",
            std::process::id(),
            std::thread::current().id()
        ));
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
        {
            let c = Connection::open(&path).expect("open legacy db");
            c.execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON;")
                .expect("pragmas");
            for migration in &MIGRATIONS[..8] {
                (migration.apply)(&c).expect("legacy step");
            }
            let armed: i64 = c
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'schema_migrations'",
                    [],
                    |r| r.get(0),
                )
                .expect("sqlite_master");
            assert_eq!(armed, 0, "老库本来没有版本表");
        }
        {
            let mut c = Connection::open(&path).expect("reopen");
            c.execute_batch("PRAGMA foreign_keys = ON;")
                .expect("pragmas");
            apply_migrations(&mut c, MIGRATIONS).expect("upgrade legacy db");
            let versions: Vec<u32> = (1..=20).collect();
            assert_eq!(applied_versions(&c), versions, "整链记满，等价于一次基线");
            assert!(
                has_column(&c, "users", "deleted_at").expect("table_info"),
                "第 12 步的列必须真的补上"
            );
        }
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
    }

    #[test]
    fn a_failing_step_rolls_the_whole_chain_back() {
        fn make_probe(c: &Connection) -> Result<()> {
            c.execute_batch("CREATE TABLE m01_probe (id INTEGER);")?;
            Ok(())
        }
        fn boom(_: &Connection) -> Result<()> {
            Err(rusqlite::Error::InvalidQuery.into())
        }
        let mut c = memory();
        let chain = [
            Migration {
                version: 1,
                name: "probe",
                apply: make_probe,
            },
            Migration {
                version: 2,
                name: "boom",
                apply: boom,
            },
        ];
        assert!(
            apply_migrations(&mut c, &chain).is_err(),
            "boom 必须让整链失败"
        );
        // 失败前建的表、以及版本台账本身，都必须一起回滚
        let left: i64 = c
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name IN ('m01_probe', 'schema_migrations')",
                [],
                |r| r.get(0),
            )
            .expect("sqlite_master");
        assert_eq!(left, 0, "半套 schema 不能留下");

        // 失败后重跑一条干净链仍然可用（回滚没有把连接弄坏）
        let retry = [Migration {
            version: 1,
            name: "probe",
            apply: make_probe,
        }];
        apply_migrations(&mut c, &retry).expect("retry after rollback");
        assert_eq!(applied_versions(&c), vec![1]);
    }
}
