-- ============================================================================
-- 0032_catalog_orders.sql
-- Plan B Wave B1A-DDL (#738/#668/#657)：由旧 schema/proposals 草稿轨道收拢进根
-- migrations/。顺序对齐旧 scripts/pg_apply_migrations.sh 的 M 序；幂等与触发器/
-- 函数保留。文件内不写 BEGIN/COMMIT，事务边界由 scripts/pg_apply_root_migrations.sh
-- 统一包裹（advisory lock + schema_migrations 版本防重）。
-- 来源：schema/proposals/G07/0001_catalog_orders.sql
-- ============================================================================

-- M036：服务目录订单/报价/幂等键原生 PostgreSQL 物理落点（#684 Stage 3B-3e）。
--
-- 背景：`crates/service-catalog` 的 `FileStore` 把 Quote/Order/IdemRecord 写成
-- 进程外 JSON 文档（orders/quotes/idem 三个目录），多实例 PG 部署下实例 A 写、
-- 实例 B 读会得到不一致视图，且幂等占坑靠文件系统 hard_link 原子性，无法跨节点
-- 共享。本迁移把同一套事实落到共享 PG 三表，由
-- `crates/service-catalog/src/store_pg.rs::PgOrderStore` 原生 async sqlx 驱动；
-- `MemoryStore`/`FileStore` 保留给单元测试与本地 SQLite/文件后端，零回归。
--
-- 列形状逐字段对齐 `crates/service-catalog/src/store.rs` 的 JSON 文档结构：
--   catalog_quotes      报价单（只增改；过期由 purge_expired 显式删除）。
--   catalog_orders      订单事实（状态机覆盖写：save_order 整行 UPSERT，
--                       events 为 OrderEvent 追加历史的 JSON 数组文本）。
--   catalog_idem_records 幂等键占坑/定稿：idem_key 主键即并发唯一赢的兜底，
--                       reserve 用 INSERT ... ON CONFLICT DO NOTHING，输家再读
--                       既有行判定回放（done_order_id 非空）/同键在途冲突/换参冲突。
--
-- 状态机必要列：catalog_orders.state 带 CHECK 约束，取值与
-- `OrderState::as_str` 十个状态严格一致；created_at_ms/updated_at_ms 为毫秒
-- 时间戳（与 FileStore 文档内字段同口径，PG 不另设 TIMESTAMPTZ，避免双时钟）。
--
-- 外键口径与 M032/M033 一致：actor 指向 M011 `identity_user(user_id)`
-- （PG 外键不能指向 users 兼容视图），用户删除时级联清理其报价/订单。
-- 幂等记录不挂外键：idem_key 是 `actor:客户端键` 的派生串，定稿订单可能在
-- 订单删除后仍需保留重放判定，且 FileStore 同样不做引用约束。
--
-- expand-only、CREATE TABLE/INDEX IF NOT EXISTS 可重入；首次 + 重跑均安全。
-- 回滚：DROP TABLE catalog_idem_records, catalog_orders, catalog_quotes
-- （含索引与外键）；不触碰 G07 未编号提案 services_*（那是未来目录控制面的
-- 目标结构，本迁移不应用它）。


CREATE TABLE IF NOT EXISTS catalog_quotes (
    quote_id       TEXT         PRIMARY KEY,
    actor          TEXT         NOT NULL,
    service_id     TEXT         NOT NULL,
    kind           TEXT         NOT NULL,
    provider       TEXT         NOT NULL,
    region         TEXT         NOT NULL,
    params         TEXT         NOT NULL,
    quantity       BIGINT       NOT NULL,
    amount_minor   BIGINT       NOT NULL,
    currency       TEXT         NOT NULL,
    terms_version  TEXT         NOT NULL,
    card_revision  BIGINT       NOT NULL,
    created_at_ms  BIGINT       NOT NULL,
    expires_at_ms  BIGINT       NOT NULL,
    CONSTRAINT catalog_quotes_actor_fkey
        FOREIGN KEY (actor) REFERENCES identity_user (user_id) ON DELETE CASCADE
);

-- 按用户列举报价 / 过期清扫（purge_expired 按 expires_at_ms 批量删除）。
CREATE INDEX IF NOT EXISTS idx_catalog_quotes_actor_expiry
    ON catalog_quotes (actor, expires_at_ms);
CREATE INDEX IF NOT EXISTS idx_catalog_quotes_expiry
    ON catalog_quotes (expires_at_ms);

CREATE TABLE IF NOT EXISTS catalog_orders (
    order_id           TEXT         PRIMARY KEY,
    actor              TEXT         NOT NULL,
    quote_id           TEXT         NOT NULL,
    service_id         TEXT         NOT NULL,
    kind               TEXT         NOT NULL,
    provider           TEXT         NOT NULL,
    provider_order_id  TEXT         NOT NULL DEFAULT '',
    amount_minor       BIGINT       NOT NULL,
    currency           TEXT         NOT NULL,
    state              TEXT         NOT NULL,
    receipt            TEXT,
    payment_id         TEXT,
    refund             TEXT,
    support_ticket     TEXT,
    events             TEXT         NOT NULL DEFAULT '[]',
    created_at_ms      BIGINT       NOT NULL,
    updated_at_ms      BIGINT       NOT NULL,
    CONSTRAINT catalog_orders_actor_fkey
        FOREIGN KEY (actor) REFERENCES identity_user (user_id) ON DELETE CASCADE,
    CONSTRAINT catalog_orders_state_check CHECK (
        state IN ('created', 'paid', 'fulfilling', 'fulfilled',
                  'cancelling', 'cancelled', 'refunding', 'refunded',
                  'failed', 'pending_reconciliation')
    )
);

-- list_orders：按 actor 过滤、updated_at_ms 倒序（与 FileStore 排序一致）。
CREATE INDEX IF NOT EXISTS idx_catalog_orders_actor_updated
    ON catalog_orders (actor, updated_at_ms DESC, order_id DESC);
-- find_order_by_quote：actor + quote_id 定位订单（FileStore 扫描的索引化等价物）。
CREATE INDEX IF NOT EXISTS idx_catalog_orders_actor_quote
    ON catalog_orders (actor, quote_id);
CREATE INDEX IF NOT EXISTS idx_catalog_orders_quote
    ON catalog_orders (quote_id);

CREATE TABLE IF NOT EXISTS catalog_idem_records (
    idem_key       TEXT         PRIMARY KEY,
    request_hash   TEXT         NOT NULL,
    done_order_id  TEXT,
    created_at_ms  BIGINT       NOT NULL,
    updated_at_ms  BIGINT       NOT NULL
);

-- 定稿记录按订单反查（重放/对账）；在途行 done_order_id 为 NULL 不建索引。
CREATE INDEX IF NOT EXISTS idx_catalog_idem_done_order
    ON catalog_idem_records (done_order_id)
    WHERE done_order_id IS NOT NULL;

