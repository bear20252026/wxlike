-- ============================================================================
-- 0034_discovery_facts.sql
-- Plan B Wave B1A-DDL (#738/#668/#657)：由旧 schema/proposals 草稿轨道收拢进根
-- migrations/。顺序对齐旧 scripts/pg_apply_migrations.sh 的 M 序；幂等与触发器/
-- 函数保留。文件内不写 BEGIN/COMMIT，事务边界由 scripts/pg_apply_root_migrations.sh
-- 统一包裹（advisory lock + schema_migrations 版本防重）。
-- 来源：schema/proposals/G07/0002_discovery_facts.sql
-- ============================================================================

-- #684 Stage 3B-3f：发现域（wxlike-discovery）持久事实 PG 物理落点（M038）。
--
-- 介质分工（见 work/analysis-3b1d/phase-3b234-inventory.md §2.2）：
--   * 临时、短 TTL、可重建的共享态走 Redis（WXLIKE_REDIS_URL）：
--     nearby presence 网格、摇一摇 ticket/proposal/cooldown、扫码 nonce/限流、
--     location_share 活跃会话与位置。这些状态**不**在本迁移建表。
--   * 持久、需审计/跨重启一致的事实走本迁移：
--     用户附近授权 opt-in、附近拉黑 blocklist、骚扰举报 geo reports、
--     联系人名片 contact QR 卡片（能力哈希主键，撤销标记）。
--
-- 列名/语义与 crates/features/discovery/src/{geo,contact_qr}.rs 的内存实现对齐；
-- 时间戳统一 BIGINT 毫秒（与 M027/M028/M036 同口径），不使用 TIMESTAMPTZ。
-- actor/user_id 外键指向 M011 identity_user(user_id) ON DELETE CASCADE
-- （PG 外键不能指向 users 视图）。expand-only：CREATE TABLE/INDEX IF NOT EXISTS，
-- 首次 + 重跑均幂等。回滚：按外键逆序 DROP 本文件四张表（不影响其它迁移）。

-- 1) 附近可见性授权（位置默认关闭；显式 opt-in 后才允许发布 presence）。
CREATE TABLE IF NOT EXISTS public.discovery_opt_in (
    user_id       TEXT    PRIMARY KEY REFERENCES public.identity_user(user_id) ON DELETE CASCADE,
    enabled       BOOLEAN NOT NULL DEFAULT TRUE,
    updated_at_ms BIGINT  NOT NULL
);

-- 2) 附近拉黑（双向过滤；actor/target 均为 identity_user）。
CREATE TABLE IF NOT EXISTS public.discovery_blocklist (
    actor         TEXT   NOT NULL REFERENCES public.identity_user(user_id) ON DELETE CASCADE,
    target        TEXT   NOT NULL REFERENCES public.identity_user(user_id) ON DELETE CASCADE,
    created_at_ms BIGINT NOT NULL,
    PRIMARY KEY (actor, target)
);
CREATE INDEX IF NOT EXISTS idx_discovery_blocklist_target
    ON public.discovery_blocklist (target, actor);

-- 3) 附近骚扰举报（审计工单；只存原因文本与毫秒时间，不存精确坐标）。
CREATE TABLE IF NOT EXISTS public.discovery_geo_reports (
    report_id      BIGSERIAL PRIMARY KEY,
    reporter       TEXT   NOT NULL,
    target         TEXT   NOT NULL,
    reason         TEXT   NOT NULL,
    reported_at_ms BIGINT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_discovery_geo_reports_target
    ON public.discovery_geo_reports (target, reported_at_ms DESC);
CREATE INDEX IF NOT EXISTS idx_discovery_geo_reports_reporter
    ON public.discovery_geo_reports (reporter, reported_at_ms DESC);

-- 4) 联系人名片 QR 卡片：record_key = sha256(capability)，卡片 wire 由签名派生，
--    不落原始能力明文；revoked 标记轮换/撤销，expires_at_ms 为 TTL 到期。
CREATE TABLE IF NOT EXISTS public.discovery_contact_cards (
    record_key     TEXT   PRIMARY KEY,
    card_id        TEXT   NOT NULL,
    user_id        TEXT   NOT NULL REFERENCES public.identity_user(user_id) ON DELETE CASCADE,
    expires_at_ms  BIGINT NOT NULL,
    revoked        BOOLEAN NOT NULL DEFAULT FALSE,
    created_at_ms  BIGINT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_discovery_contact_cards_user
    ON public.discovery_contact_cards (user_id, revoked, expires_at_ms);
