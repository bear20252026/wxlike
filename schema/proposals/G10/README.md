# G10 迁移提案（视频域）

| 文件 | 内容 | 回滚 |
|---|---|---|
| `0001_video_pg.sql` | `watch_events` / `video_jobs` / `video_owners` 三表 + 5 个索引（#684 3B-3c，M034） | 纯新增；`DROP TABLE` 三表即回滚，旧版本不读取这些 PG 表 |

约束：

* 正式迁移编号、执行时机与锁文件由 G00 串行决定；本目录只是提案。
* 三表逐列对齐 `crates/video/src/db.rs` 的节点本地 SQLite `video.db`，由
  `crates/video/src/pg/` 纯 sqlx async 仓储访问；对象二进制（源文件/HLS/缩略图）
  仍留本地盘或对象存储，**不随本迁移搬迁**。
* `video_owners` 是内容寻址去重下的多对多归属，主键为复合 `(video_id, owner)`。
* 时间列统一 BIGINT 毫秒；`watch_events.completed` 用 BOOLEAN（SQLite 侧为 0/1）。
