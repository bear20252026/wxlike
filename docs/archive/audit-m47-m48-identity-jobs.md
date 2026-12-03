# M-47 / M-48：开放作业唯一性与令牌序列号原子轮转

基线：`60895e18`。本批对应审计原文 `AUDIT-60895e18.md:720-730` 的 M-47、
M-48；计划 B74 之后继续按 Medium 批次推进。

## M-47：导出/注销作业去重与坏 job 毒死 worker

审计指出的两个独立问题：

1. `request_export` / `request_delete` 先 `find_open_with` 再 `enqueue_with`，
   两者之间没有约束；两个并发请求可以同时看不到对方的行，最终产生两条
   `queued` 作业。
2. `claim_with` 取最老 `queued` 行后先解析 `kind`；解析失败直接返回
   `Corrupt`，该行仍留在 `queued`，下一次 claim 仍会先选中它，后面的正常
   作业永远轮不到。

### 数据库约束

`identity::migrate` 新增 `ensure_job_open_unique`：

- 同一个 `(user_id, kind)` 只允许一条 `queued/running`；
- 旧库先收敛历史重复行，再创建部分唯一索引
  `idx_identity_job_one_open`，避免索引创建被历史数据卡死；
- 收敛时优先保留 `running` 行（正在执行的工作不能被较新的排队行顶掉），
  同类状态再按 `requested_at DESC, id DESC` 保留最新；
- 更老的行标成 `failed`，`error = 'superseded open job'`，`finished_at`
  使用原值或 `requested_at`，不删除历史；
- 迁移可重入；`migrate` 每次执行都可安全重跑。

PostgreSQL 增量迁移登记为 **M026**：
`schema/proposals/G02/0009_identity_job_open_unique.sql`，语义与 SQLite 一致。
SQLite 的正式 DDL 仍只在 `crates/features/identity/src/lib.rs`；PG 文件供只跑
增量迁移的部署使用。

### 并发写入

`enqueue_with` 改为：

```sql
INSERT ... ON CONFLICT DO NOTHING
```

插入后重新 `find_open_with` 并返回赢家；冲突方不再把数据库唯一约束错误
直接抛给用户。`ON CONFLICT DO NOTHING` 依赖上面的唯一索引，因此约束和
应用层兜底必须一起存在。

### 坏 job dead-letter

`claim_with` 解析失败时，条件 UPDATE：

```sql
UPDATE identity_job
SET status = 'failed', error = ?, finished_at = ?
WHERE id = ? AND status = 'queued'
```

然后继续取下一条；如果条件 UPDATE 没命中（另一个 worker 刚改走），也继续
重新查询。这样一条坏行只影响自己，不会阻断整条队列。`job()` / `list()`
仍然对坏行报 `Corrupt`，保持“不能把损坏状态伪装成可下载导出”的旧契约。

## M-48：令牌 serial 轮转的 read-modify-write 竞态

审计证据：`session.rs:258-268` 先读 `current_serial`，再写
`serial + 1`；两个并发轮转可能读到同一个旧值、写出同一个新值，等于少作废
一轮令牌。

`rotate_serial_with` 改为单条 UPSERT + `RETURNING serial`：

```sql
INSERT INTO identity_token_serial(id, serial, rotated_at) VALUES(1, 1, ?1)
ON CONFLICT(id) DO UPDATE SET
  serial = identity_token_serial.serial + 1,
  rotated_at = excluded.rotated_at
RETURNING serial
```

数据库行锁/UPSERT 决定顺序，返回值就是本次真正分配到的序列号；不再有
读-改-写窗口。`rotate_serial` 仍由调用方事务包住，SQLite 与 PG 使用同一
SQL 语句（`RETURNING` 由两者共同支持）。

## 测试

新增/修改：

- `crates/features/identity/tests/preferences_jobs.rs`
  - `only_one_open_job_per_user_kind_is_enforced_by_the_database`
  - `migrate_dedupes_legacy_open_jobs_before_creating_the_unique_index`
  - `migrate_prefers_a_running_job_over_a_newer_queued_duplicate`
  - `deleting_a_corrupt_job_cannot_be_mistaken_for_a_downloadable_export`
    改为断言坏行 `failed`、后续正常作业仍可 claim。
- `crates/features/identity/src/session.rs`
  - `concurrent_serial_rotations_return_each_distinct_serial`：两个真实
    SQLite 连接、20 次并发轮转，断言拿到 `1..=20` 且最终 `current_serial = 20`。
- `crates/features/media/tests/migration_registry.rs`
  - `next_id` 从 M026 前移到 M027，登记表仍连续、唯一、与文件一致。
- `crates/platform/tests/account_surfaces.rs`
  - `a_corrupt_job_row_is_dead_lettered_not_a_fabricated_export`：坏 kind 行
    被标为 `failed` 并写入 `corrupt` 原因；同一次 `run_account_jobs` 继续
    推进后面正常排队的 export 到 `done`，证明 worker 不再被毒死。

本机结果：

```text
cargo test -p wxlike-identity --test preferences_jobs
  10 passed; 0 failed

cargo test -p wxlike-identity concurrent_serial_rotations_return_each_distinct_serial
  1 passed; 0 failed

cargo test -p wxlike-media --test migration_registry
  4 passed; 0 failed
```

## 边界与残余

- 本机没有 PostgreSQL 服务，M026 的 PG SQL 未在本地实跑；其语义与 SQLite
  路径一一对应，但当前 `pg-migration` CI 作业的固定文件列表尚未包含 M026
  （新增步骤需要改 `.github/workflows/*`，受 workflow scope 阻塞）。本批
  不宣称 M026 已在 PG runner 执行。
- `ensure_job_open_unique` 是升级时的数据收敛：优先保留 `running` 行；如果
  旧库存在正在执行但实际已死掉的 running 行，它仍可能长期占用开放位，
  需要人工/运维判定后标失败。这是“不能自动杀掉正在写产物的 worker”的
  保守选择。
- 唯一索引只约束 `queued/running`；`done/failed/cancelled` 历史行不限制，
  因此重复申请在作业结束后仍可正常产生新作业。
