# M-29 / M-33：导入 run 租约、DSN 保护、序列校验与进度快照

审计原文：

- M-29：`composition/data-import/wximport/state.py:46-80,93-161` 是
  check-then-insert/无条件 update，没有 run ownership；`pg.py:221-251`
  把 DSN 放在 `psql -d` argv，且不校验 `pg_get_serial_sequence` 非空。
- M-33：`progress-snapshot.json` 的 `verified_at` 停在 2026-11-19，
  `progress_snapshot.py` 的组判定硬编码，`--check` 只比卡状态/数量。

## M-29：run 租约

- M025（`schema/proposals/G00/0003_import_run_lease.sql`）给 `import_run`
  增加 `lease_token TEXT NOT NULL DEFAULT ''` 与
  `lease_expires_at BIGINT NOT NULL DEFAULT 0`；`0001` 新库直接带列，
  旧库用 `ADD COLUMN IF NOT EXISTS` 补。`0001`/M025 都建
  `idx_import_run_lease`。
- `ImportState` 每次启动生成 128-bit 随机 token，`ensure_run`：
  - 新 run 用 `INSERT ... ON CONFLICT DO NOTHING RETURNING` 原子插入；
  - 冲突后重新读取，校验 source SHA/`--resume`，再用
    `UPDATE ... WHERE lease_token='' OR lease_token=self OR lease_expires_at<now`
    原子认领；
  - 活动租约属于别的 token 时直接拒绝，不允许两个导入进程同时写同一 run。
- `register`/`begin`/`loaded`/`verified`/`failed` 每次先续租，再在
  `UPDATE import_table`/`INSERT import_table` 上带
  `EXISTS (import_run lease_token=self AND lease_expires_at>=now)`，并用
  `RETURNING` 检查确实写到了行；租约丢失即抛错，不再静默推进。
- `finish` 要求 token 匹配，写终态后清空 `lease_token`/`lease_expires_at`，
  失败 run 也能被下一次 `--resume` 认领。TTL 30 分钟，每次表迁移续租，
  崩溃进程最多占用 30 分钟。

## M-29：DSN 不进 argv

- `Psql` 解析 URL 或 `key=value` DSN，写入临时目录下 0600 的
  `pg_service.conf`，通过 `PGSERVICE=wxlike_import` +
  `PGSERVICEFILE=<tmp>` 传给 psql；`run`/`run_script`/`iter_copy_rows`
  都不再拼 `-d <dsn>`。
- 拒绝 `service`/`servicefile` 递归键、换行/NUL 值；URI 的
  user/password/db 做百分号解码，query 参数原样进 service 文件。
- `import_all.py` / `census.py` / `preflight.py` 不再接受 `--dsn`，只读
  `WXLIKE_PG_URL`；CI 脚本用 `export WXLIKE_PG_URL="$DATABASE_URL"` 传入。
- 临时目录随 `Psql` 生命周期清理；密码不进入 psql 参数，也不写入仓库。

## M-29：序列重置结果校验

`sequence_sql` 从：

```sql
SELECT setval(pg_get_serial_sequence(...), GREATEST(...), ...);
```

改为：

```sql
SELECT v / CASE WHEN v = GREATEST(...) THEN 1 ELSE 0 END
FROM (SELECT setval(pg_get_serial_sequence(...), GREATEST(...), ...) AS v) AS reset;
```

`pg_get_serial_sequence` 返回 NULL 或 `setval` 返回值与表内 max 不一致时，
外层 `v / CASE WHEN v = expected THEN 1 ELSE 0 END` 会以 division by zero
失败，整个 `BEGIN ... COMMIT` 脚本回滚；不再出现“setval 没生效但导入继续”
的静默状态。

## M-33：组档外置 + 全字段漂移

- 新增 `docs/full-platform-delivery/group-assessment.json`：每组
  `default`/`evidence`/`overrides` 是审计证据，不再写在脚本的
  `GROUP_ASSESSMENT` 字典里；`verified_at` 与 `source` 也随证据走。
- `progress_snapshot.py` 只负责校验/展开：
  - 每个 task group 必须有组档，组档不能有未使用组；
  - 每个 override 必须指向存在的卡且组一致；
  - 状态只能是 `LANDED/SEAM/PARTIAL/MISSING/RETIRED`，evidence 不能为空。
- `--check` 现在逐字段比较 `schema/assessment_source/authority/note/
  card_count/by_status/by_group/release_blocking_gaps/ready_for_g00_backlog/
  cards`，不再只看状态/数量；`verified_at` 超过 30 天直接 red。
- `--write` 与 `--check` 默认读取
  `docs/full-platform-delivery/issues-state.json`，避免“写时带 GitHub 旁证、
  查时不带”造成假漂移；快照保持 CRLF 行尾，避免生成器翻掉全文件。

## 测试

```bash
PYTHONPATH=composition/data-import python3 -m unittest discover -s composition/data-import/tests
# 78 tests OK
python3 -m unittest ci.jobs.tests.test_progress_snapshot
# 11 tests OK
python3 scripts/progress_snapshot.py --check
# 101 卡，漂移 0
```

新增/更新的测试：

- `test_state.py`：新 run 带 lease、活动租约拒绝、过期租约接管、
  insert 竞态重查、register/update 带 lease、租约丢失拒绝、finish 释放。
- `test_pg_dsn.py`：URL/key=value 解析、递归 service 拒绝、0600 service
  文件、命令行无 `-d`/DSN。
- `test_loader.py`：setval 结果断言 SQL。
- `test_progress_snapshot.py`：组档外置、缺组硬失败、陈旧日期 blocking、
  `by_status` 等非卡字段漂移 blocking。

## 边界

- 租约是协作锁，不是分布式事务：进程在 `COPY` 内暂停超过 TTL 且未续租时，
  另一个进程可以接管；正常路径每个表迁移都会续租。
- 旧 PostgreSQL 库执行 M025，或复跑 0001（已带同样的 ADD COLUMN/INDEX）；
  CI 新库由 0001 直接带列。当前 `.github/workflows/ci.yml` 未改（token 无
  workflow scope），0001 与 0003 都可在对应部署路径使用。
- service 文件在磁盘上是 0600 明文密码；它比 argv 安全，但仍依赖主机
  文件权限。更长久的方案是外部 secret store/peer auth。
