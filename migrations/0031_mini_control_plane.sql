-- ============================================================================
-- 0031_mini_control_plane.sql
-- Plan B Wave B1A-DDL (#738/#668/#657)：由旧 schema/proposals 草稿轨道收拢进根
-- migrations/。顺序对齐旧 scripts/pg_apply_migrations.sh 的 M 序；幂等与触发器/
-- 函数保留。文件内不写 BEGIN/COMMIT，事务边界由 scripts/pg_apply_root_migrations.sh
-- 统一包裹（advisory lock + schema_migrations 版本防重）。
-- 来源：schema/proposals/G08/0001_mini_pg.sql
-- ============================================================================

-- M035：小程序控制面（apps / grants / installs）原生 PostgreSQL 物理落点
-- （#684 Stage 3B-3d）。
--
-- 背景：server/src/mini_mount.rs 的 MiniService 此前把三张表（全局应用目录
-- apps、按用户授权 grants、按用户安装 installs）放在进程内 Mutex +
-- sidecar_dir(...,"mini")/mini-state.json 落盘；多实例 PG 部署下实例 A 写、
-- 实例 B 读会得到分裂状态。本迁移把同一套语义落到共享 PG 表，由
-- server/src/mini_pg.rs::MiniPgStore 纯 async sqlx 驱动；SQLite/测试模式
-- 保留原 JSON MiniService，零回归。
--
-- 列形状对齐 mini_mount.rs 的契约类型：
--   mini_apps.app_id      TEXT PK（MiniApp.app_id）
--   name/icon/description TEXT（icon/description 可空）
--   origins/releases      TEXT NOT NULL DEFAULT '[]'（JSON 文本数组，与
--                         M032 security_device_key.otks 的 JSON 文本口径一致，
--                         由仓储 serde 序列化/反序列化）
--   mini_grants：(user_id, app_id) 复合 PK（一个用户对一个应用一条授权，
--                         重复授予走 ON CONFLICT 更新）；scopes JSON 文本；
--                         granted_at BIGINT 毫秒；expires_at 可空 BIGINT
--                         （NULL=永久；过期授权查询时惰性过滤）。
--   mini_installs：(user_id, app_id) 复合 PK；version TEXT NOT NULL
--                         （已安装版本号）；installed_at BIGINT 毫秒。
--
-- 外键口径与 M032/M033 一致：user_id 指向 M011 identity_user(user_id)
-- （PG 外键不能指向 users 兼容视图），用户删除时级联清理其授权/安装；
-- app_id 指向 mini_apps(app_id)，应用下架/删除时级联清理授权与安装。
--
-- 并发安全：grant/install 的重复写入由复合 PK + INSERT ... ON CONFLICT
-- DO UPDATE 原子收敛；uninstall 在同一事务内删 install 与 grant（与 HTTP
-- 「卸载同时撤权」语义一致）。
--
-- expand-only、CREATE TABLE/INDEX IF NOT EXISTS 可重入；首次 + 重跑均安全。
-- 回滚：按外键逆序 DROP TABLE mini_installs / mini_grants / mini_apps
-- （含索引与外键）；不触碰 M011 identity_* 与其它域表。


CREATE TABLE IF NOT EXISTS mini_apps (
    app_id      TEXT         PRIMARY KEY,
    name        TEXT         NOT NULL,
    icon        TEXT,
    description TEXT,
    origins     TEXT         NOT NULL DEFAULT '[]',
    releases    TEXT         NOT NULL DEFAULT '[]'
);

CREATE TABLE IF NOT EXISTS mini_grants (
    user_id     TEXT         NOT NULL,
    app_id      TEXT         NOT NULL,
    scopes      TEXT         NOT NULL DEFAULT '[]',
    granted_at  BIGINT       NOT NULL,
    expires_at  BIGINT,
    CONSTRAINT mini_grants_pkey PRIMARY KEY (user_id, app_id),
    CONSTRAINT mini_grants_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES identity_user (user_id) ON DELETE CASCADE,
    CONSTRAINT mini_grants_app_id_fkey
        FOREIGN KEY (app_id) REFERENCES mini_apps (app_id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS mini_installs (
    user_id      TEXT        NOT NULL,
    app_id       TEXT        NOT NULL,
    version      TEXT        NOT NULL,
    installed_at BIGINT      NOT NULL,
    CONSTRAINT mini_installs_pkey PRIMARY KEY (user_id, app_id),
    CONSTRAINT mini_installs_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES identity_user (user_id) ON DELETE CASCADE,
    CONSTRAINT mini_installs_app_id_fkey
        FOREIGN KEY (app_id) REFERENCES mini_apps (app_id) ON DELETE CASCADE
);

-- 按用户列授权（含过期过滤）：(user_id, expires_at) 支撑用户维度查询与
-- 未来的过期清扫；app_id 索引支撑应用维度的管理/级联排查。
CREATE INDEX IF NOT EXISTS idx_mini_grants_user_expires
    ON mini_grants (user_id, expires_at);
CREATE INDEX IF NOT EXISTS idx_mini_grants_app_id
    ON mini_grants (app_id);

-- 按应用列安装记录（管理面/级联排查）；用户维度查询由复合 PK 前缀覆盖。
CREATE INDEX IF NOT EXISTS idx_mini_installs_app_id
    ON mini_installs (app_id);

