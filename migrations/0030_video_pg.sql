-- ============================================================================
-- 0030_video_pg.sql
-- Plan B Wave B1A-DDL (#738/#668/#657)：由旧 schema/proposals 草稿轨道收拢进根
-- migrations/。顺序对齐旧 scripts/pg_apply_migrations.sh 的 M 序；幂等与触发器/
-- 函数保留。文件内不写 BEGIN/COMMIT，事务边界由 scripts/pg_apply_root_migrations.sh
-- 统一包裹（advisory lock + schema_migrations 版本防重）。
-- 来源：schema/proposals/G10/0001_video_pg.sql
-- ============================================================================

-- M034 — G10 视频域节点本地 video.db 的 PostgreSQL 原生落点（#684 Stage 3B-3c）。
--
-- 背景：`crates/video/src/db.rs` 的 SQLite `video.db` 只有三张节点本地 sidecar 表
-- （watch_events 播放统计、video_jobs 转码作业+出站回调、video_owners 同步上传归属），
-- 与对象二进制（`{root}/{video_id}/` 下的源文件/HLS/缩略图，仍留本地盘或对象存储，
-- 本迁移不迁任何二进制）分离。多实例 PG 部署下，节点本地 SQLite 会让"实例 A 写、
-- 实例 B 读"的播放统计/作业队列/归属判定不一致；本迁移把这三张表按 PG 方言落地，
-- 列名/唯一键/语义与 db.rs 逐一对齐，由 `crates/video/src/pg/` 纯 sqlx async 仓储访问。
--
-- 类型口径：时间一律 BIGINT 毫秒（与 identity_* / security_* 表一致）；
-- 计数/尝试次数用 INTEGER（域内 u32），源字节 size/source_size 用 BIGINT（u64）；
-- SQLite 的 0/1 布尔在 PG 用 BOOLEAN（watch_events.completed），域内 bool 直绑。
--
-- 与 SQLite 版的两点方言差异（语义不变）：
--   * watch_events.id 由 INTEGER PRIMARY KEY AUTOINCREMENT 改为 BIGSERIAL；
--   * video_owners 是内容寻址去重下的多对多归属（同一 video_id 可被多个 owner 上传），
--     主键仍是复合 (video_id, owner)，不是 video_id 单列。
--
-- expand-only、CREATE TABLE/INDEX IF NOT EXISTS，首次 + 重跑均幂等。
-- 回滚：DROP TABLE video_owners / video_jobs / watch_events（无外键依赖，顺序无关）；
-- 不影响对象目录与其它域表。


-- ---------------------------------------------------------------------------
-- E1 播放时长统计：append-only 事件，聚合靠 SUM/COUNT 重放（对齐 db.rs watch_events）
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS watch_events (
    id           BIGSERIAL PRIMARY KEY,
    video_id     TEXT NOT NULL,
    viewer       TEXT NOT NULL,
    session_id   TEXT NOT NULL,
    -- 本次上报的新增观看时长（心跳增量，不是累计值），毫秒
    watched_ms   BIGINT NOT NULL,
    -- 播放器当前进度（毫秒），用于判断"看到了第几分钟"
    position_ms  BIGINT NOT NULL,
    -- 客户端自报看完（服务端不猜）
    completed    BOOLEAN NOT NULL DEFAULT FALSE,
    created_at   BIGINT NOT NULL,
    -- 客户端幂等键（可选）：老客户端不传为 NULL；非空时由下方部分唯一索引去重
    event_id     TEXT
);

-- 聚合热路径：按视频取全部事件（对齐 SQLite watch_events_video）。
CREATE INDEX IF NOT EXISTS watch_events_video
    ON watch_events(video_id, created_at);

-- M-13：客户端重试带上 event_id 时，同一条心跳只能落一行。
-- 部分唯一索引只约束非空 event_id；NULL/'' 不参与（与 SQLite 版谓词一致，
-- PG 中 NULL 在唯一索引里互不相等，故必须显式 WHERE 谓词）。
CREATE UNIQUE INDEX IF NOT EXISTS watch_events_idempotent
    ON watch_events(video_id, viewer, event_id)
    WHERE event_id IS NOT NULL AND event_id <> '';

-- ---------------------------------------------------------------------------
-- E3 转码作业 + 出站回调（对齐 db.rs video_jobs；状态机见 jobs/mod.rs）
--   state: pending / running / succeeded / failed
--   callback_state: none / not_configured / pending / delivered / failed
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS video_jobs (
    job_id                  TEXT PRIMARY KEY,
    -- 提交者（issue #7）：查作业/重试只对自己的人开放；'' = 历史无主行
    owner                   TEXT NOT NULL DEFAULT '',
    state                   TEXT NOT NULL,
    attempts                INTEGER NOT NULL DEFAULT 0,
    next_retry_at           BIGINT NOT NULL,
    created_at              BIGINT NOT NULL,
    updated_at              BIGINT NOT NULL,
    last_error              TEXT,
    source_size             BIGINT NOT NULL,
    -- 成功后的 Ingested 结果 JSON 文本（客户端拉作业状态即可拿到播放地址）
    result                  TEXT,
    -- 回调与作业分开：转码成功但回调失败时，作业不能退回 pending 重转一遍
    callback_state          TEXT NOT NULL DEFAULT 'none',
    -- 本作业的回调地址（提交时给；没给则用服务端 WXLIKE_VIDEO_CALLBACK_URL）
    callback_url            TEXT,
    callback_attempts       INTEGER NOT NULL DEFAULT 0,
    callback_next_retry_at  BIGINT NOT NULL DEFAULT 0,
    callback_error          TEXT
);

-- 认领/退避扫描热路径：到点 pending 或卡住的 running。
CREATE INDEX IF NOT EXISTS video_jobs_ready
    ON video_jobs(state, next_retry_at);

-- 回调投递扫描热路径：待发回调按下次时间排序。
CREATE INDEX IF NOT EXISTS video_jobs_cb_ready
    ON video_jobs(callback_state, callback_next_retry_at);

-- 配额查询热路径：按人统计在飞/排队作业与字节数。
CREATE INDEX IF NOT EXISTS video_jobs_owner
    ON video_jobs(owner, state);

-- ---------------------------------------------------------------------------
-- 同步上传归属（POST /api/video 不建作业，但同样要记归属；对齐 db.rs video_owners）
-- 同一份字节可被多个人上传（内容寻址去重），故归属是多对多，复合主键。
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS video_owners (
    video_id   TEXT NOT NULL,
    owner      TEXT NOT NULL,
    -- 源字节大小：同步上传也吃磁盘，配额按人算总占用
    size       BIGINT NOT NULL DEFAULT 0,
    created_at BIGINT NOT NULL,
    PRIMARY KEY (video_id, owner)
);

CREATE INDEX IF NOT EXISTS video_owners_owner
    ON video_owners(owner);

