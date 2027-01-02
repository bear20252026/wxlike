-- ============================================================================
-- 0028_security_device_keys.sql
-- Plan B Wave B1A-DDL (#738/#668/#657)：由旧 schema/proposals 草稿轨道收拢进根
-- migrations/。顺序对齐旧 scripts/pg_apply_migrations.sh 的 M 序；幂等与触发器/
-- 函数保留。文件内不写 BEGIN/COMMIT，事务边界由 scripts/pg_apply_root_migrations.sh
-- 统一包裹（advisory lock + schema_migrations 版本防重）。
-- 来源：schema/proposals/G02/0013_security_device_keys_pg.sql
-- ============================================================================

-- M032 — G02-03 多设备密钥分发 PG 物理落点（#684 3B-2a）。
--
-- 背景：`crates/features/security/src/device_keys.rs` 的 SQLite 域实现（publish/
-- claim/rotate/verify/revoke/list）早已存在，SQLite 侧由 `wxlike_security::migrate`
-- 幂等建表；PG 侧此前只有草稿 `schema/proposals/G02/security.sql`（SQLite 方言
-- AUTOINCREMENT/INTEGER），没有正式增量，`/api/keys/rotate` 只能诚实回 501。
-- 本迁移把三张表按 PG 方言落地，列名/唯一键/语义与 device_keys.rs 逐一对齐：
--
--   * security_device_key：每设备一行（device_id 主键），epoch 单调代次，
--     otks 为 JSON 数组文本（与 SQLite 同形，域内 encode/decode）；
--   * security_device_verify：(user_id, peer_device) 复合主键，绑定验证时的
--     peer_identity，对方轮换后由域逻辑比对失效；
--   * security_rotation：轮换审计只增表，seq 用 BIGSERIAL，epoch 记录轮换后代次。
--
-- 类型口径：时间一律 BIGINT 毫秒（与 identity_* 表一致），epoch 用 BIGINT
-- （域内 i64/u64 转换，拒绝负数/超 i64::MAX 的坏行）；外键指向 M011 的
-- identity_user(user_id)（PG 外键不能指向 users 兼容视图），ON DELETE CASCADE
-- 与 M017 identity_session_meta 口径一致。
--
-- expand-only、CREATE TABLE/INDEX IF NOT EXISTS，首次 + 重跑均幂等（内联外键随
-- 建表一次生效；重跑整表跳过，不会重复 ADD CONSTRAINT）。
-- 回滚：DROP TABLE security_rotation / security_device_verify / security_device_key
-- （按外键依赖逆序）；不影响 identity_* 与平台旧 prekey_bundles 表。


-- ---------------------------------------------------------------------------
-- 每设备密钥包（旧表 prekey_bundles 是每用户一份，多设备下不够用）
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS security_device_key (
    device_id        TEXT PRIMARY KEY,
    user_id          TEXT NOT NULL
                         REFERENCES identity_user(user_id) ON DELETE CASCADE,
    identity         TEXT NOT NULL,
    identity_signing TEXT NOT NULL,
    signature        TEXT NOT NULL,
    otks             TEXT NOT NULL DEFAULT '[]',
    epoch            BIGINT NOT NULL DEFAULT 0,
    created_at       BIGINT NOT NULL,
    updated_at       BIGINT NOT NULL,
    revoked_at       BIGINT
);

-- 域内按 user_id 列设备（list/claim_user）与活跃过滤（revoked_at IS NULL）。
CREATE INDEX IF NOT EXISTS idx_sdk_user
    ON security_device_key(user_id, revoked_at);

-- ---------------------------------------------------------------------------
-- 设备验证记录（绑定验证时的身份公钥；对方轮换后自动失效）
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS security_device_verify (
    user_id       TEXT NOT NULL
                      REFERENCES identity_user(user_id) ON DELETE CASCADE,
    peer_user     TEXT NOT NULL
                      REFERENCES identity_user(user_id) ON DELETE CASCADE,
    peer_device   TEXT NOT NULL,
    peer_identity TEXT NOT NULL,
    safety_number TEXT NOT NULL,
    verified_at   BIGINT NOT NULL,
    PRIMARY KEY (user_id, peer_device)
);

-- is_verified 按 peer_device 反查当前身份做比对。
CREATE INDEX IF NOT EXISTS idx_sdv_peer_device
    ON security_device_verify(peer_device);

-- ---------------------------------------------------------------------------
-- 轮换审计（每次设备身份密钥变更留一行，只增不改）
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS security_rotation (
    seq       BIGSERIAL PRIMARY KEY,
    user_id   TEXT NOT NULL
                  REFERENCES identity_user(user_id) ON DELETE CASCADE,
    device_id TEXT NOT NULL,
    epoch     BIGINT NOT NULL,
    reason    TEXT NOT NULL,
    at        BIGINT NOT NULL
);

-- 按设备/用户倒序查审计（轮换历史与排障）。
CREATE INDEX IF NOT EXISTS idx_sr_device_at
    ON security_rotation(device_id, at);
CREATE INDEX IF NOT EXISTS idx_sr_user_at
    ON security_rotation(user_id, at);

