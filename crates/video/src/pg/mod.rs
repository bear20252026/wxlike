//! 视频域原生 async PostgreSQL 仓储（#684 Stage 3B-3c）。
//!
//! 把节点本地 `video.db`（`crate::db` 的三表
//! `watch_events` / `video_jobs` / `video_owners`）迁移到 PG 原生存储：
//!
//! * `watch`：播放事件写入（幂等键去重）、聚合统计、按人名册、保留期清理；
//! * `jobs`：转码作业入队、`FOR UPDATE SKIP LOCKED` 并发认领、状态机
//!   （pending/running/succeeded/failed）、指数退避、出站回调记账；
//! * `owners`：同步上传多对多归属、归属校验与个人字节配额原语。
//!
//! 与 SQLite 路径的关系：本模块**只做原生 async sqlx**，池由 server 组合根
//! 经 [`PgVideo::new`] 注入；函数内不建 tokio Runtime、不 `block_on`、不
//! `spawn_blocking`。SQLite 后端走统一 async SQL 端口 [`wxlike_sqlstore::Connection`]，
//! 由 server 在 PG 后端缺省（`WXLIKE_MESSAGE_BACKEND` 非 postgres）时承接。
//!
//! 对象二进制（源文件 / HLS / 缩略图）仍在本地盘或对象存储，本模块只迁三张
//! 元数据表，不碰任何字节对象。

mod jobs;
mod owners;
mod watch;

pub use watch::{WatchAggregate, WatchEventInput};

use sqlx::PgPool;

/// 视频域 PG 仓储句柄（`PgPool` 本身 `Clone`，句柄可廉价复制进 `VideoStore`）。
#[derive(Clone)]
pub struct PgVideo {
    pool: PgPool,
    _shared: Option<wxlike_pg_runtime::SharedPg>,
}

impl PgVideo {
    /// 用已建好的连接池构造（server 组合根复用 `message_backend` 的 PG 池）。
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            _shared: None,
        }
    }

    /// 直接按连接串建池（懒连接：首次查询才真正建连，与 commerce PG 装配一致）。
    pub async fn connect(url: &str) -> anyhow::Result<Self> {
        let shared = wxlike_pg_runtime::SharedPg::connect(url).await?;
        let pool = shared.pool().clone();
        Ok(Self {
            pool,
            _shared: Some(shared),
        })
    }

    /// 底层连接池（需要事务/批量时复用）。
    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// 连通性探测（组合根启动时可选调用；失败由调用方决定是否降级/报错）。
    pub async fn ping(&self) -> anyhow::Result<()> {
        sqlx::query("SELECT 1").execute(&self.pool).await?;
        Ok(())
    }
}
