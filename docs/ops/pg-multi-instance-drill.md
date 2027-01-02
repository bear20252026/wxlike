# PostgreSQL 多实例启动与跨实例读写演练

本演练验证两个真实 `wxlike-server` 进程共享同一 PostgreSQL 库时的启动与跨实例行为。
它**不是生产签收**：环境是本机非生产 PG 14.25 + 内存 MQ + 内存发现态兜底
（`WXLIKE_DISCOVERY_MEMORY_FALLBACK=1`，生产多实例禁止），生产拓扑/备份窗口/DBA 签收仍待完成。

## 2026-12-26 本机结果

- PostgreSQL 14.25，新集群端口 55502，`scripts/pg_apply_migrations.sh` 应用后 224 张表。
- 同时拉起两个 `wxlike-server`（`WXLIKE_STORAGE=postgres`、`WXLIKE_PG_PARTIAL_OPT_IN=1`、
  相同 `WXLIKE_PG_URL`，各自独立 HTTP/QUIC 端口、hub id、本地 sidecar 路径和媒体目录）。
- 首次并发启动暴露真实缺陷：第二个实例在 `identity_mount` 幂等补跑 DDL 时
  `deadlock detected at line 1147`。修复：`PostgresPool::execute_script` 在同一池连接上
  `BEGIN` → `pg_advisory_xact_lock(hashtext('wxlike_startup_ddl')::bigint)` → 执行脚本 →
  `COMMIT/ROLLBACK`，锁随事务释放。回归测试：`crates/platform/tests/pg_execute_script.rs`。
- 修复后两实例同时启动均 `/health` 返回 `{"ok":true}`。
- 跨实例链路（证据 JSON：`/home/user/pg-multi/multi-instance-evidence.json`）：
  - 实例 A 注册 alice、实例 B 注册 bob；
  - alice 在 A 发好友申请，bob 在 B 收到并同意，A/B 各自 `/api/friends` 都看到好友；
  - alice 在 A 经 `POST /api/conv/{conv}/send` 发文本，bob 在 B 读
    `/api/conv/{conv}/unread` 得 1、`GET /api/history/{conv}` 读到同一条消息；
  - 两个实例共享身份、关系、消息归档与未读状态，均经 PostgreSQL 持久化。

## 未完成（生产签收边界）

- 生产拓扑（单主/备库）、`max_connections`/池大小、真实 Redis MQ 与发现态。
- 生产备份/PITR/加密/异地保留、停写窗口与回滚演练的生产环境签收。
- 生产数据导入与对账、DBA/ops 签字。
- `crates/platform` / `server` 同步 `.block_on` / `spawn_blocking` 桥迁移为原生 async。
