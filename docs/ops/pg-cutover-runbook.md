# PG 生产化割接与运维 Runbook（SQLite → PostgreSQL 19）

> 状态：**本地 vm 演练脚本与证据已落地**；生产割接尚未执行，本文件不构成生产验收。
> 演练报告：`/home/user/pg-import-drill-report.md`（vm 实测数字、命令 exit code、日志路径）。
> 适用基线：仓库 `c26bfcb1`（`fix/dompurify-3.5.1` 工作副本）。
> 最后更新：2026-12-26（vm Linux，PostgreSQL 14.25 真实实例 55501 实跑恢复/PITR/主备切换/逻辑回滚/停写窗口）。

---

## 0. 诚实边界（先读）

本 runbook 中**已在 vm 本地真实跑通**的部分：

- 真实 SQLite 代表快照（`composition/data-import/build_representative_snapshot.py` 生成，**合成数据、非生产 dump**）经 `census.py` / `preflight.py` / `import_all.py` 全量导入真实 PG19 共享实例的专用库 `wxlike_drill`；
- 钱包/账本三方对账、分录守恒、幂等与独立行数核对（`scripts/pg_reconcile.py`、`scripts/pg_rowcount_check.py`）；
- 受控停写窗口脚本在**自建独立实例 55501** 上真实执行（`scripts/pg_stop_write_window.sh`）；
- SQLite 一致性快照回退（`scripts/pg_sqlite_rollback.py`）；
- PG19 PITR（`scripts/pg_pitr_drill.sh`，自建实例 55501 + 归档 + 55502 恢复）；
- PG19 物理备份恢复演练（`scripts/pg_physical_restore_drill.sh`，`pg_basebackup` + `pg_verifybackup` + 55503 恢复）；
- 2026-12-26 在本机真实 PostgreSQL 14.25 重跑物理恢复、PITR、流复制主备切换（`scripts/pg_failover_drill.sh`，RTO 575ms）与 PG 逻辑回滚（`scripts/pg_rollback_drill.sh`，RTO 159ms），并修复 `pg-backup.sh` manifest 布尔值 bug 与 `pg_physical_restore_drill.sh` 的 `psql -c` 参数 bug；产物 JSON 在 `/home/user/pg-drill/json/`。

**本环境做不到、必须在生产由 `owner: ops` / `owner: dba` 补齐的部分**（详见第 11 节 blocker 表）：

- 生产真实 SQLite 快照获取与脱敏；
- 生产停写信号、应用协调、连接池排空、维护页/流量切换；
- 真实生产拓扑（单主/副本/连接池/读写分离）下的停写与恢复；
- 生产 PITR 保留策略、异地 WAL/备份、备份加密与访问控制；
- 生产备份演练窗口、生产 RTO/RPO 验收与回滚决策授权。

> 任何本地演练数字都**不得**在生产汇报中表述为“生产验收通过”。`G00-04-PG` 台账是否关闭由台账 owner 依据本报告证据判定，本 runbook 不代为关闭。

---

## 1. 角色与责任矩阵

| 职责 | 占位 owner | 说明 |
|---|---|---|
| 割接总指挥 / 停写信号发布 | `owner: ops` | 维护窗口、应用停写、连接池排空、流量切换、回滚决策召集 |
| PostgreSQL 实例、迁移、备份/PITR/恢复 | `owner: dba` | 迁移执行、归档、basebackup、恢复演练、RTO/RPO 实测与调优 |
| 导入脚本与对账口径 | `owner: backend`（数据导入工具维护者） | `composition/data-import/**`、`scripts/pg_*.py` |
| 应用侧兼容性与回滚代码 | `owner: backend` | 双写/灰度/开关、连接串、回滚到 SQLite 的应用路径 |
| 生产快照获取与脱敏 | `owner: ops` + `owner: dba` | 源库一致性快照、校验和、脱敏与传输 |
| 演练频率与验收签字 | `owner: ops`（值班负责人） | 演练排期、记录归档、验收结论 |

> 所有命令在生产执行前，必须由 `owner: dba` 复核 DSN、目标库、端口与备份；**禁止**在未确认目标库名时对共享集群执行 `DROP DATABASE` / `pg_ctlcluster stop/restart`。

---

## 2. 环境与前置检查

### 2.1 本地演练环境（已就绪，仅作参考）

- 共享 PG19：`postgresql://postgres:postgres@127.0.0.1:5432/postgres`（**只借不占**：禁止 stop/restart 集群、禁止改 `/etc/postgresql/19/main/*`、禁止 drop 非本演练库）。
- 自建演练实例：`/home/user/pg-drill/data`，端口 **55501**，`archive_mode=on`，归档目录 `/home/user/pg-drill/wal`。
- 二进制：`/usr/lib/postgresql/19/bin/{psql,initdb,pg_ctl,pg_basebackup,pg_verifybackup,pg_waldump,pg_dump}`。
- 演练产物根目录：`/home/user/pg-drill/{logs,json,csv,snapshot,rollback,window,pitr,restore}`。

### 2.2 生产前置检查清单（`owner: dba` / `owner: ops`）

1. PG 版本 ≥ 16（导入器 `preflight.py --min-pg-version 160000`；本演练为 19.0）。
2. 目标库已按 CI `pg-migration` job 顺序应用 M010–M024 迁移（含幂等重跑）。本地可复用：
   ```bash
   DATABASE_URL="postgresql://postgres:postgres@<host>:5432/<target_db>" \
     bash scripts/pg_apply_migrations.sh
   # 可选：APPLY_ASSERTS=1 额外跑 ci/jobs/build/pg_migration_asserts*.sql
   ```
3. `import_run` / `import_table` 控制表存在（M023），`wallet_balances` 视图与 `ledger_entries` 等账本对象存在（M010/M013）。
4. 目标库磁盘空间 ≥ 源 SQLite 体积 × 2（COPY 中间 CSV + PG 膨胀 + 备份）。
5. 备份与归档可用：`pg_basebackup` 权限、`archive_mode=on`、`archive_command` 可写、归档目录容量与异地副本。
6. 源 SQLite 一致性快照已获取（`VACUUM INTO` 或备份 API），sha256 已记录；WAL 已 checkpoint。
7. 停写窗口、回滚窗口、值班与决策人已确认；应用具备停写/只读/回退开关。
8. 回滚预案已演练（见第 8、9 节），最近一次 restore drill 在有效期内（建议频率见第 10 节）。

---

## 3. 割接总流程（阶段清单）

| 阶段 | 关键动作 | 主责 | 产出证据 |
|---|---|---|---|
| A 准备 | 迁移、快照、census/preflight、备份 | dba/backend | preflight.json、census.json、快照 sha256 |
| B 停写 | 发布停写信号、排空连接池、DB 只读 | ops | 停写窗口 JSON（start/end/duration/blocked_writes） |
| C 导入 | import_all 全量导入 + M013 账本迁移 | backend/dba | import-report.json、import_table 状态、M013 日志 |
| D 校验 | 三方对账、分录守恒、行数/摘要幂等 | backend/dba | reconcile.json、rowcount-crosscheck.json |
| E 恢复 | resume、应用灰度、流量切换 | ops/backend | resume 写探针、应用冒烟 |
| F 观察 | 对账巡检、备份/PITR 就绪 | dba/ops | 巡检记录、归档/备份状态 |
| 回退 | 触发条件命中则按第 8 节回滚 | ops 决策、dba 执行 | 回滚快照 sha256、恢复后校验 |

> 本地演练把 B–D 在自建实例与专用库上完整跑通；生产的 B/E/F 与回滚决策仍需 `owner: ops` 协调。

---

## 4. 阶段 A：切换前快照与预检查

### 4.1 生成/获取源快照

- 本地合成代表快照（**非生产**，仅用于演练）：
  ```bash
  cd /home/user/wxlike-dp351
  python3 composition/data-import/build_representative_snapshot.py \
    --output /home/user/pg-drill/snapshot/wxlike-representative.db \
    --manifest /home/user/pg-drill/snapshot/source-manifest.json \
    --seed 20261204
  ```
- 生产：由 `owner: ops`/`owner: dba` 提供**真实 SQLite 一致性快照**（`VACUUM INTO` 或 SQLite 备份 API），记录文件 sha256、`PRAGMA data_version`、表数/行数；传输与脱敏按公司规范执行。**不得**用合成快照冒充生产快照。

### 4.2 目录普查与预飞（只读）

```bash
export WXLIKE_PG_URL="postgresql://postgres:postgres@<host>:5432/<target_db>"
PYTHONPATH=composition/data-import \
  python3 composition/data-import/census.py  --sqlite <snapshot.db> --output census.json
PYTHONPATH=composition/data-import \
  python3 composition/data-import/preflight.py --sqlite <snapshot.db> --output preflight.json
```

验收口径（A1，2026-12-13 起）：`census.tables=108`、`verified=108`、`failures=0`；`preflight.ok=true`、`server_version_num>=160000`、`import_control` 以 `import_run|` 开头且含 `import_table`。计数链：快照 120 表 − 1 引擎账本（`schema_migrations`）− 10 张既有 skip − 1 服务端运行期表（`call_session`）= **108**；`pg_data_import_census.sh` 断言 `tables==verified==108` 且 skipped 为精确集合（11 项、理由非空）。

**跳过表（设计如此，非失败；权威清单以 `composition/data-import/wximport/plan.py` 为准）**：

| 源表 | 跳过原因 |
|---|---|
| `wallets` | M013 由不可变分录派生 `ledger_accounts`，不直接 COPY |
| `ledger` | M013 重放为 journal/分录，不直接复制行 |
| `identity_session_token` | M017 已迁移到 `identity_session_meta`，避免重复写同一 PG 表 |
| `local_history_cursor` / `local_history_message` / `local_history_retention` | 设备本机离线副本/水位/保留策略，服务端真相是 `mailbox` |
| `session_unread_flag` / `session_local_delete` | 设备本机未读基线与删除墓碑，不回写服务端 `read_cursor` |
| `identity_qr_create_counter` | 扫码建票 60s 限流桶，过期行由 GC 删除 |
| `identity_sms_resend_cooldown` | 短信重发冷却 60s 限流桶，过期行由 GC 删除（PG 由 G02 0011 迁移建表） |
| `call_session` | **A1 显式剔除的服务端运行期信令状态机**（一通电话一行，终态无读 API；PG 无同名落点，通话历史走异名 G09 `calls` 表）；PG 侧信令从空开始，新呼叫写 PG |

> **A1/A2 裁决（2026-12-13）**：`group_mentions` 是客户端发消息后补写的派生 @提及台账，历史 @ 无法从 `mailbox` 完整重建。**A1（当前落地）保留在导入计划内**（PG 目标 `schema/proposals/G05/0003_content_pg_compat.sql` 已存在，census 形状校验把关），计划数 108；若产品书面确认割接不迁历史 @，再升级 A2（把 `group_mentions` 并入显式 skip，计划数 107，skipped 精确集合变为 12 项）。

---

## 5. 阶段 B：受控停写窗口

### 5.1 生产停写信号（`owner: ops`，本环境无法执行）

1. 值班负责人在变更窗口内发布停写信号（维护页/应用开关/网关摘流），`owner: ops` 负责。
2. 应用停止新写入并排空连接池（等待在途事务提交/超时）；`owner: backend` 确认无长事务。
3. `owner: dba` 在目标/源库确认无活动写事务（`pg_stat_activity` 中无 `state='active'` 的写会话）。
4. 停写期间源 SQLite 不得再变化（导入器会校验 `data_version` 与文件 sha256 窗口前后一致）。
5. 窗口结束由 `owner: ops` 发布 resume 信号；任何超时/异常按第 8 节回滚。

> 生产停写信号、连接池排空、真实流量与主从拓扑在 vm 环境**不存在**，列为 blocker（第 11 节）。

### 5.2 本地可复用停写窗口脚本（已实跑，非生产）

```bash
PGHOST=127.0.0.1 PGPORT=55501 PGUSER=postgres \
PGDATABASE=drill_window \
WORK_DIR=/home/user/pg-drill/window \
OUTPUT_JSON=/home/user/pg-drill/json/stop-window.json \
SQLITE_SNAPSHOT=/home/user/pg-drill/snapshot/wxlike-representative.db \
BLOCKED_PROBES=5 \
  bash scripts/pg_stop_write_window.sh
```

机制：`ALTER DATABASE <db> SET default_transaction_read_only=on`；新会话写事务被拒（**SQLSTATE 25006**），读不受影响；resume 用 `RESET` 并以新会话写探针证明恢复。

JSON 证据字段：`window.start_iso/start_ms/end_iso/end_ms/duration_ms`、`blocked_writes.{attempted,rejected,sqlstates,sample_error}`、`row_counts.{before,during_readonly,restored_import,after_resume}`、`snapshot`（pg_dump sha256 + 可选 SQLite `VACUUM INTO` sha256）、`verify.consistent`、`resume.post_resume_write_ok`。

> 该脚本在本地自建实例证明“停写→快照→导入/恢复→校验→resume”机制与度量可复用；**不是生产窗口**。生产执行需 `owner: ops` 接入真实信号与协调。

---

## 6. 阶段 C：全量导入与账本迁移

### 6.1 通用表导入（A1：108 表，可续跑）

```bash
export WXLIKE_PG_URL="postgresql://postgres:postgres@<host>:5432/<target_db>"
PYTHONPATH=composition/data-import python3 composition/data-import/import_all.py \
  --sqlite <snapshot.db> \
  --work-dir <import-workdir> \
  --run-id <unique-run-id> \
  --max-window-seconds 600
```

- 报告 stdout JSON 与 `<work-dir>/window.json`：`status=verified`、`tables=108`（A1）、`failures=[]`、`window.quiescent=true`。
- 控制台账：`import_run`（run 状态/quiescent/window_ms）与 `import_table`（每表 `source_rows/loaded_rows/status`）。
- 中断续跑：同一 `--run-id` 加 `--resume`（已 verified 表跳过；源 sha256 必须一致，否则换新 run-id）。

### 6.2 钱包/账本 M013 双分录迁移（`owner: dba`/`backend`）

`wallets`/`ledger` 被通用导入器跳过，需用仓库真实 M013 导入器入账：

```bash
python3 schema/proposals/G06/import_ledger_wallets.py \
  --sqlite <snapshot.db> \
  --dsn "$WXLIKE_PG_URL" \
  --batch-size 100 --reset
```

- 严格模式：`wallets.balance` 与流水带符号合计不一致即整批中止；确认历史漂移需补差时才加 `--allow-adjustment`（会写 `adjusted` 状态，需 `owner: dba` 复核）。
- 幂等：`ledger_journals.business_key='mig:ledger:<id>'` 唯一，重跑不重复入账；`--reset` 只清 staging 表。

### 6.3 导入后校验（阶段 D）

```bash
# 三方对账 + 分录守恒（只读）
python3 scripts/pg_reconcile.py --sqlite <snapshot.db> \
  --output reconcile.json
# 独立逐表行数交叉核对（不依赖导入器 digest）
python3 scripts/pg_rowcount_check.py --sqlite <snapshot.db> --run-id <run-id> \
  --output rowcount-crosscheck.json
```

验收口径（本地实测，生产以真实快照重跑为准）：

- 三方 minor 合计相等：SQLite `wallets` 合计 = PG `wallet_balances` 视图合计 = PG 钱包侧 `ledger_entries` 合计 = SQLite 带符号流水合计；**差额=0**。
- 分录守恒：`SUM(ledger_entries.amount_minor)=0`；每笔 journal 借贷合计=0；`wallet_balances.balance = 钱包账户分录净额`；清算账户为钱包侧的反向镜像。
- 行数：108 张计划表（A1）SQLite count = PG count = `import_table.loaded_rows`，全部 `verified`。
- 幂等：M013 重跑后 `ledger_entries/journals/migration_wallets` 计数与金额不变；通用导入 `--resume` 报告 `verified` 且无新增失败。

---

## 7. 阶段 E：resume 与流量恢复

1. `owner: dba` 确认导入与对账全部通过、备份/PITR 已就绪（第 9 节）。
2. `owner: ops` 发布 resume 信号，应用逐步放量（建议先只读/灰度，再写流量）。
3. 应用侧写探针与冒烟（登录、发消息、钱包查询/小额交易）由 `owner: backend` 执行并记录。
4. 观察期内 `owner: dba` 监控 `import_run` 状态、PG 错误日志、复制/归档延迟与钱包对账巡检。
5. 若观察期出现余额不一致、写入失败或数据缺失，立即按第 8 节回滚。

---

## 8. 回退步骤（触发条件、决策人与执行）

### 8.1 触发条件（满足任一即启动回滚，`owner: ops` 决策、`owner: dba` 执行）

- 三方对账差额 ≠ 0 或分录不守恒，且 15 分钟内无法定位修复；
- 导入 `status=failed` 且续跑无法恢复；
- resume 后应用核心链路（登录/消息/钱包）出现不可接受错误；
- PG 目标库数据损坏、迁移不兼容或备份/PITR 不可用；
- 割接窗口超时且无法在约定窗口内完成校验。

> 回滚决策人：值班 `owner: ops`（总指挥），`owner: dba` 提供可行性与 RTO 评估；重大资金/数据决策需业务负责人确认。**决策与时间点必须记录在割接记录中。**

### 8.2 SQLite 源侧一致性快照回退（历史脚本；当前 schema 替代方案见 8.4）

切换前对源 SQLite 做 `VACUUM INTO` 一致性快照并记录 sha256；回滚时用快照覆盖 live 文件并校验：

```bash
python3 scripts/pg_sqlite_rollback.py \
  --source <pre-cutover.sqlite> \
  --snapshot-dir <rollback-dir> \
  --output sqlite-rollback.json
```

脚本会：快照（sha256）→ 记录切换前钱包/流水状态 → 在副本上模拟错误写入 → 用快照回滚 → 校验恢复文件 sha256 与钱包合计/流水行数/逐用户余额。生产回滚需 `owner: ops` 停写后由 `owner: dba` 执行真实源库恢复，并先备份被污染的 live 文件。

### 8.3 PG 目标侧回退

- **逻辑回退**：若 PG 仅承载本次导入且未承接生产写，可在 `owner: dba` 确认后丢弃目标库/表并回到 SQLite 流量（应用切回 SQLite 连接串与旧版本）。
- **物理回退**：用最近 `pg_basebackup` + WAL 归档在新目录/新端口恢复（第 9.3、10 节），或用 PITR 回到割接前时间点（第 9.2 节）。
- 回滚后必须重跑三方对账与应用冒烟，并记录实际 RTO（回滚开始到流量恢复）。

### 8.4 PG 逻辑回滚演练（2026-12-26 本机真实 PG 已实跑）

当前 schema 已无旧 `wallets` 表，旧的 `scripts/pg_sqlite_rollback.py` 不能直接复现；使用 `scripts/pg_rollback_drill.sh` 做 PG 目标侧逻辑回滚：

```bash
PGPORT=55501 WORK_DIR=/home/user/pg-drill/rollback-pg \
OUTPUT_JSON=/home/user/pg-drill/json/pg-rollback.json \
  bash scripts/pg_rollback_drill.sh
```

流程：`pg_dump --format=custom` 预切换快照 → 模拟错误写入/坏账 → `DROP SCHEMA public CASCADE` + `pg_restore` 回滚 → 校验行数、钱包合计、账本合计与 md5 哈希全部恢复一致（本次 RTO 159ms，`rollback_ok=true`）。这是本地逻辑回滚路径，不替代生产物理回退/反向同步演练。

> 生产回滚的应用开关、连接串切换、DNS/网关回切与数据反向同步（PG→SQLite）在本环境无法演练，列为 blocker（第 11 节）。

---

## 9. PITR 与备份保留策略

### 9.1 归档配置（`owner: dba`，生产按拓扑调整）

```conf
wal_level = replica
archive_mode = on
archive_command = 'test ! -f /backup/wal/%f && cp %p /backup/wal/%f'
archive_timeout = 10s
max_wal_senders = 3
```

- 归档目录必须与数据目录**异地/异盘**；生产需加密、访问控制与完整性校验（`pg_verifybackup`、WAL 校验）。
- 归档失败（`pg_stat_archiver.failed_count>0`）必须告警并暂停高风险变更。

### 9.2 PITR 演练（本地已实跑，非生产）

```bash
PGPORT=55501 WAL_DIR=/home/user/pg-drill/wal \
BASE_DIR=/home/user/pg-drill/pitr-base \
REC_DIR=/home/user/pg-drill/pitr-recover REC_PORT=55502 \
RUN_DIR=/home/user/pg-drill/pitr OUTPUT_JSON=/home/user/pg-drill/json/pitr.json \
  bash scripts/pg_pitr_drill.sh
```

流程：基线数据 → `pg_basebackup` 基点 → 写目标时间点数据并记录 `recovery_target_time` → `TRUNCATE` 破坏 → 复制备份到新目录、配 `restore_command` + `recovery_target_time` + `recovery_target_action=promote` → 55502 恢复 → 校验行数/余额 → 输出 `pg_waldump` 与归档清单。

恢复配置要点：

```conf
restore_command = 'cp /backup/wal/%f %p'
recovery_target_time = '2026-12-04T07:31:22.629662+00'
recovery_target_action = 'promote'
```

### 9.3 物理 restore drill（本地已实跑，非生产）

```bash
PGPORT=55501 WAL_DIR=/home/user/pg-drill/wal \
BACKUP_DIR=/home/user/pg-drill/restore/backup \
RESTORE_DIR=/home/user/pg-drill/restore/data REC_PORT=55503 \
OUTPUT_JSON=/home/user/pg-drill/json/restore-drill.json \
  bash scripts/pg_physical_restore_drill.sh
```

流程：造演练数据 → 归档 → `pg_basebackup` → `pg_verifybackup` → 模拟故障尾部事务（测 RPO）→ 新目录/新端口恢复 → 一致性查询（表数/行数/钱包合计/分录守恒）→ 输出 RTO/RPO 与校验结论。

2026-12-26 在 PostgreSQL 14.25 实跑结果：`restore_drill_ok=true`，RPO 窗口 11s，RTO 2s，8 项检查全部 true；同时验证 `deploy/production/pg-backup.sh` + `deploy/production/pg-restore-drill.sh` 物理备份/离线校验链路（修复 manifest 布尔值序列化 bug 后 `wal_verified=true`、RTO 11.7s）。

### 9.4 流复制主备故障切换演练（2026-12-26 本机真实 PG 已实跑）

```bash
PGPORT=55501 PRIMARY_PORT=55501 STANDBY_PORT=55511 \
PG_BIN=/usr/lib/postgresql/14/bin PRIMARY_DATA=/home/user/pg-drill/data \
STANDBY_DIR=/home/user/pg-drill/failover/standby RUN_DIR=/home/user/pg-drill/failover \
SOCKET_DIR=/home/user/pg-drill/run OUTPUT_JSON=/home/user/pg-drill/json/failover.json \
  bash scripts/pg_failover_drill.sh
```

流程：`pg_basebackup -R` 建流复制 standby → 等 `pg_stat_replication=streaming` 且 standby 回放预置行 → `pg_ctl stop -m immediate` 模拟主库故障 → `pg_ctl promote` 提升备库 → 验证旧行保留、提升后可写、timeline 前缀 `00000002`。本次 RTO 575ms，`failover_ok=true`。脚本会停止 primary，演练后需重新启动 55501。

### 9.5 保留策略建议（**数值待 `owner: dba`/`owner: ops` 按合规与容量确认**）

| 对象 | 建议策略（占位，需生产确认） | 责任 |
|---|---|---|
| WAL 归档 | 至少覆盖最近一次全量备份 + 一个完整备份周期；异地副本 | dba |
| 全量 basebackup | 每日/每周频率待定，保留 ≥ 2 个周期；备份后 `pg_verifybackup` | dba |
| PITR 窗口 | 保留可回放到割接前/最近备份点的 WAL；窗口长度按 RPO 目标定 | dba/ops |
| 演练备份 | 演练产物与生产备份分离，避免误用 | dba |
| 备份加密/权限 | 传输与静态加密、最小权限、审计 | ops/dba |

> 上述频率/保留天数/异地位置在本 vm 环境无真实生产容量与合规要求，**不得**视为已确定策略。

---

## 10. 恢复演练频率与验收标准

### 10.1 频率（建议，待 `owner: ops` 确认）

- **物理 restore drill**：建议每季度至少 1 次，重大版本升级/迁移前加练；
- **PITR 演练**：建议每半年至少 1 次，归档/备份策略变更后加练；
- **停写窗口 + 导入对账演练**：每次割接前在预发/演练环境执行；
- **回滚演练**：每次割接前确认 SQLite 快照回退与 PG 物理回退路径可用。

### 10.2 验收标准（本地演练口径；生产阈值由 `owner: dba`/`owner: ops` 签字）

- `pg_verifybackup` 退出码 0，备份清单与校验和通过；
- 恢复实例可查询，一致性查询全部通过：表数/行数与目标点一致、钱包合计相等、`SUM(ledger_entries.amount_minor)=0`、无不平衡 journal；
- RTO：从恢复启动到可查询的秒数 ≤ 约定阈值（本地实测见报告，**生产阈值待定**）；
- RPO：最后归档到故障点的时间差 ≤ 约定阈值（本地为实测窗口，**生产阈值与归档频率相关，待定**）；
- 恢复后应用冒烟（登录/消息/钱包）通过；
- 演练 JSON、日志、`pg_waldump`/归档清单归档到运维记录。

---

## 11. 剩余 blocker 表（owner/ops，生产无法在本环境完成）

| # | Blocker | owner | 需要什么输入 | 当前替代证据（vm 本地） |
|---|---|---|---|---|
| B1 | 生产真实 SQLite 快照获取、脱敏与传输 | `owner: ops` + `owner: dba` | 生产源库只读访问/快照窗口、脱敏规则、传输通道与校验和 | 合成代表快照 `build_representative_snapshot.py`（110 表/2293 行，非生产） |
| B2 | 生产停写信号与应用协调（维护页/网关摘流/连接池排空） | `owner: ops` | 变更窗口、值班与决策人、应用开关、连接池配置、回滚授权 | 自建实例 55501 上 `pg_stop_write_window.sh` 真实停写/拒绝 5/5/resume（非生产） |
| B3 | 真实生产拓扑（单主/副本/连接池/读写分离）下的停写、复制与恢复 | `owner: dba` + `owner: ops` | 拓扑图、主从/连接池配置、故障切换预案 | 单实例 55501/55502/55503 本地演练 |
| B4 | 生产 PITR 保留策略、异地 WAL/备份、加密与访问控制 | `owner: dba` | 保留天数、异地存储、加密密钥、备份权限与审计要求 | 本地 `archive_mode=on` + 本地归档目录 + `pg_pitr_drill.sh` |
| B5 | 生产备份演练窗口与生产 RTO/RPO 验收签字 | `owner: ops` + `owner: dba` | 演练窗口、RTO/RPO 目标值、验收 checklist 与签字人 | 本地 `pg_physical_restore_drill.sh` 实测 RTO/RPO（非生产阈值） |
| B6 | 生产回滚的应用开关、连接串/网关回切与 PG→SQLite 反向同步 | `owner: backend` + `owner: ops` | 应用回滚版本、双写/开关、流量回切步骤、数据反向同步方案 | SQLite 快照回退 `pg_sqlite_rollback.py`；PG 物理恢复脚本 |
| B7 | 生产迁移执行与 M013 真实账本数据核对 | `owner: dba` + `owner: backend` | 生产目标库、迁移窗口、真实钱包/流水与对账口径 | 专用库 `wxlike_drill` 上 M010–M024 迁移 + 三方对账差额 0 |
| B8 | 割接后观察期、巡检与告警（归档失败/复制延迟/对账漂移） | `owner: ops` + `owner: dba` | 监控告警接入、巡检表、值班排班 | 本地脚本输出 JSON 与日志，可作为巡检脚本雏形 |

> 以上 blocker 未关闭前，不得宣称“生产割接验收通过”；`G00-04-PG` 台账关闭由台账 owner 依据本报告与生产证据判定。

---

## 12. 附录：脚本与证据索引

| 脚本/产物 | 作用 | 证据 |
|---|---|---|
| `scripts/pg_apply_migrations.sh` | 按 CI 顺序应用 M010–M024 迁移 | `logs/01-migrations.log` |
| `scripts/pg_reconcile.py` | 三方对账 + 分录守恒 | `json/reconcile.json`、`logs/07-reconcile.log` |
| `scripts/pg_rowcount_check.py` | 108 表独立行数交叉核对（A1） | `json/rowcount-crosscheck.json` |
| `scripts/pg_stop_write_window.sh` | 受控停写窗口（非生产） | `json/stop-window.json`、`logs/11-stop-window.log` |
| `scripts/pg_sqlite_rollback.py` | SQLite 一致性快照回退 | `json/sqlite-rollback.json`、`logs/12-sqlite-rollback.log` |
| `scripts/pg_pitr_drill.sh` | PG19 PITR 时间点恢复 | `json/pitr.json`、`logs/13-pitr*.log`、`pitr/logs/` |
| `scripts/pg_physical_restore_drill.sh` | 物理备份 + pg_verifybackup + 恢复 | `json/restore-drill.json`、`restore/logs/` |
| `composition/data-import/import_all.py` 等 | 真实导入工具（未修改） | `json/import-report.json`、`json/table-import-detail.csv` |

> 所有日志与 JSON 位于 `/home/user/pg-drill/`；汇总报告见 `/home/user/pg-import-drill-report.md`。
