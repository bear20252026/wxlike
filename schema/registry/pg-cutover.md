# PG 割接登记（G00-04）

本文件是 G00-04（SQLite → PostgreSQL，issue #104）的登记与口径说明。它不引入
新的编号规则：**PG 迁移沿用 `schema/registry/migrations.json` 的同一编号线**
（`M001` 起递增，一组同批 DDL = 一个编号，编号永不复用、永不重排）。

## 编号线沿用

- 编号事实源：`schema/registry/migrations.json` 的 `migrations` 数组与 `next_id`。
- 政策（`migrations.json` 的 `policy`）：`append_only`（已发布编号内容不可修改，
  要改就新编号 + 前向修正迁移）、`idempotency`（每个迁移必须可重入，中断重跑安全）、
  `rollback`（破坏性变更必须附回滚说明）、`registration`（编号由 G00 串行分配）。
- SQLite 侧 M001–M009 已发布且内容冻结；PG 侧从 `M010` 起继续追加，不复用、不重排。
- 编号与 SQLite 条目共用一条线，便于「同一编号在两种存储上各有一份实现/入口」对账。

## M010 = ledger / commerce PG DDL

- 编号：`M010`（`next_id` 已推进到 `M011`）。
- DDL 唯一来源：`schema/proposals/G06/0001_ledger_commerce.sql`。该提案即 **CI 可执行入口**：
  它已自带 `BEGIN;` / `COMMIT;`，并全部使用 `CREATE TABLE/INDEX IF NOT EXISTS`、
  `CREATE OR REPLACE FUNCTION`、`DROP TRIGGER IF EXISTS` + `CREATE TRIGGER`、
  `INSERT ... ON CONFLICT DO NOTHING`，因此可被 `psql` 直接连跑两次而不改结构。
  正因为提案已具备事务与可重入包装，本次**没有**再新建 `schema/registry/pg/*.sql`
  包装层（改动面最小）；若将来提案失去可重入性，再补一个只做 `BEGIN; \i 提案; COMMIT;`
  的执行入口，DDL 仍只有一份。
- 覆盖对象：`ledger_accounts` / `ledger_journals` / `ledger_entries` / `ledger_holds` /
  `ledger_closings` / `ledger_closing_balances`，以及 `commerce_*` 共 26 张表。
- 不可变兜底：`ledger_entries` / `ledger_journals` / `ledger_closings` /
  `ledger_closing_balances` 四张表有 `UPDATE`/`DELETE` 触发器；`ledger_entries` 另有
  「入账分录集冻结」触发器（`entry_count` 在入账时声明，事后追加分录被拒）。
  `ledger_closing_balances` 复用 `ledger_closings_immutable()`，报错文案与日结快照同源。
- CI 验证：`ci/jobs/build/job.yml` 的 `pg-migration` 作业（gate matrix C12）在
  `postgres:19.0` service container 上连跑两次 DDL，再用
  `ci/jobs/build/pg_migration_asserts.sql` 断言表/触发器/函数存在与不可变性。
  这只证明 DDL 在稳定版 PostgreSQL 上成立，**不代表**生产 PG profile 已落地。
- 回滚：全部为新增对象，无 down migration；说明见 `schema/proposals/G06/ROLLBACK.md`。

## S3 端口化进度（2026-11-26）

- 平台 `Db` 已有 Postgres profile（sqlx 池 + 事务端口）；`StorageProfile::dialect()`
  是唯一方言判据，`StorageConnection` 亦暴露只读 `dialect()` 供少数表名差异分派。
- 平台域写入已全部改走 `StorageConnection`：notes / stickers / recovery / status /
  friends / live / articles / moments / video_feed / wallet / account / 会话轮换 /
  关系闸门（`may_message`、`shared_group_ids`）。旧 `content_index::*_tx`、
  `favorites::revoke_source_tx`、`inbox::notify_tx` 与
  `StorageConnection::sqlite_tx` 已删除。
- 会话表存在物理名差异：SQLite 用平台 `sessions`，PG 用 M011/M014 的
  `identity_session_token`；`repo::sessions` 的设备名/设备 id/sid 更新/旧会话清理
  均按 `dialect()` 选表（2c40147f）。
- 身份治理的读路径已端口化：admin 鉴权、用户视图、设备读取/撤销、登录闸门、
  会话鉴权与会话签发都走 `SqlExec`（`9ecf5b24..035cee65`）；自增审计 `seq` 由
  `SqlExec::insert_returning` 在 SQLite 用 `last_insert_rowid()`、在 PG 补
  `RETURNING seq`，调用方 SQL 不写方言。
- 治理三表**已在 M011**（`identity_user_governance` / `identity_governance_audit` /
  `identity_governance_label`）；M015 不重复建治理表，只补 identity 域此前遗漏的
  `identity_retry`（跨重发累计试错预算）与过期索引。M016 再补
  `identity_session_token` 的侧车四列（`auth_level` / `features` / `serial` /
  `issued_at`），让刷新轮换能读 `features` 判断临时认证；M011 已有访问行按
  `auth='auth'`、`features=''`、`serial=0`、`issued_at=0` 解释。治理写路径已端口化：
  `suspend` / `unsuspend` / `set_disabled` / `settle_expired` / `revoke_device`
  由 `*_tx` 在同一 `SqlExec` 事务内完成，平台 `Db::with_tx` 提交后才镜像与派发
  事件；群治理 `admin_govern_group` 的 admin 鉴权与 `govern_with` 共用同一事务。
- 身份域其余可复用面也已端口化：同意回执、找回令牌、限速桶与重试预算、设备读取/
  心跳/信任设置、会话列表/心跳/单会话登出/过期清扫、刷新链查询、step-up 只读校验、
  扫码换码都提供 `*_with`（`5863e5c..c57df46`）。SQLite 旧入口保留为薄包装。
- **会话侧车形状仍有差异**：SQLite 的 `identity_session_token` 以 `sid` 为主键、
  与平台 `sessions` 分表；PG 的 M011 表以 `token` 为主键，把访问会话与侧车合并。
  M016 补列后读路径可用，但 `session::open_with` 的侧车写入仍是 SQLite-only，
  PG 上真正签发新会话前需要拆表或改写入形状，未在本轮完成。
- 平台 `domain` 层已经**没有** `self.db().lock()` 生产调用；`Db::lock` 只剩测试
  与过渡辅助在用。服务端偏好也收敛到 identity `preferences::*_with` 一份 SQL
  （`343542f`）。
- `login_challenge` 的下发/校验/重发仍是 SQLite-only，且平台生产路径未直接调用；
  属于可选清理，不阻塞当前切换。
- 因此 `G00-04-PG` 保持 open：剩余工作是真实 SQLite 快照的全量导入、生产 PG
  版本/拓扑裁决与生产环境 restore/drill 演练；治理面端口化与「51 个旧 repo
  函数」不再是未完成项。S4 导入工具链已落地（见下节），但尚未对生产快照执行。

## S4 数据导入工具链（2026-11-26）

- 目录：`composition/data-import/`；入口 `import_all.py`；包内按
  盘点/计划/目标 catalog/CSV 编码/装载/回读摘要/状态续跑/停写窗口分层。
- 默认同名复制；`wallets` / `ledger` 仍跳过，由 M013 导入器做严格回填。
  `users` / `sessions` 按 M011 可写兼容视图写入；`media` 旧 M012 兼容视图已在 #683
  退役（媒体统一到 wxlike-media v1，PG 原生 media 轨道与数据导入器的 media catalog
  映射待 wxlike-media 获得 PG 仓储后补齐）。
- 复制前先校验目标：缺表、物化视图、源独有列、目标独有 NOT NULL 无默认列、
  类型族不兼容都会拒绝；不允许“先复制再发现丢列”。
- M023（`schema/proposals/G00/0001_import_control.sql`）新增
  `import_run` / `import_table`，记录源 SHA、data_version、逐表行数/摘要/状态，
  支撑 `--resume` 与失败表重跑。
- M025（`schema/proposals/G00/0003_import_run_lease.sql`）给 `import_run`
  补 `lease_token` / `lease_expires_at`：导入进程创建/恢复 run 时原子认领，
  每次表状态迁移续租，活动租约属于别的进程时拒绝 resume，finish 释放；
  旧库由本迁移补列（`ADD COLUMN IF NOT EXISTS`），新库 0001 直接带列；复跑 0001 也可自愈旧库。
  当前 `next_id=M026`。
- CI：`pg-migration` 在 M023 断言后跑 `pg_data_import_smoke.sh`（合成五表：
  父子外键、identity、空表、bytea/CRLF/numeric），验证清空旧行、NULL/空串、
  摘要、续跑和序列复位。`composition/data-import/**` 属于完整矩阵触发路径。
- 装载原子性：本轮 pending 表先全部导出，再用一个 `psql -f -` 脚本执行
  `BEGIN → 逆序 DELETE → 逐表 \\copy → COMMIT`；任一语句失败由
  `ON_ERROR_STOP` 退出并让服务端回滚整批，不再留下半清空/半装载目标。
  `--resume` 只把非 `verified` 表放进这一批。
- 启动 schema 守卫：`PgStorage::open` 在 `SELECT 1` 之后校验
  `schema_snapshot.txt` 的每个表/视图都存在于 `public`，缺一个即拒绝启动；
  列形状仍由 `pg-migration` 断言与 `pg_schema_parity` 守卫。
- 停写窗口：`window.json` 记录源 SHA、SQLite data_version、逐表/总耗时；
  前后 SHA 与 data_version 不变才算 `quiescent`，`--max-window-seconds` 可设上限。
- M024（`schema/proposals/G00/0002_import_compat_backfill.sql`）补齐 110 表
  普查发现的四张目标：`channel_role` 角色列改为 TEXT 并补 `granted_by`/
  `created_at`，新增 `friend_tag`、`group_governance_audit`、`relations_audit`。
- 全量形状普查：`composition/data-import/census.py` 可从
  `crates/platform/tests/schema_snapshot.txt` 生成空形状库，逐表校验目标
  catalog；CI `pg_data_import_census.sh` 断言 A1 计划 **108** 张表全部通过
  （120 快照表 − 引擎账本 − 10 张既有 skip − `call_session` 运行期表；skipped
  为精确集合且理由非空，`group_mentions` 保留在计划内），
  `pg_data_import_full_shape.sh` 再对空快照执行真实清空/装载/回读，
  108 张目标表全部 `verified`（`run_id=ci-shape`）。
- 目标外键排序：catalog 读取 `pg_constraint`，父表先于子表；`identity_user`
  等兼容视图基表映射回 `users` 源表，`users` 身份根固定最先，避免推演顺序
  漏掉 PG-only 外键。
- 边界（2026-12-04 更新）：**空库形状 + 合成数据 + 真实 PG 19.0 上的行导入/对账/恢复演练**
  已有证据（见下节 S5）；仍缺的是**生产快照、生产停写窗口、生产拓扑与备份/PITR**。
  旧 `pg-table-map.json` 已 stale。
- 详细口径与回滚见 `docs/g00-04-s4-data-import.md`。

## S5 真实 PostgreSQL 19.0 验收证据（2026-12-04）

本节只登记**实际跑出来**的结果，命令与原始日志在 `C:\Users\17296\pg-evidence\`
（A/B/C 三份 md 与 logs），未跑的一律不写。

- **版本**：本地用 EDB `postgresql-19.0-1-windows-x64-binaries`，`select version()` =
  `PostgreSQL 19.0 on x86_64-windows`，`server_version_num` = 190000，端口 55432；
  CI 用 `services.postgres: image: postgres:19.0`，容器日志
  `starting PostgreSQL 19.0 (Debian 19.0-2.pgdg13+1) on x86_64-pc-linux-gnu`。
  **16 的历史 run 不作为 19 的证据。**
- **PG repo 测试去 ignore（S3 收尾）**：`crates/platform/src/db.rs` 与
  `domain/repo/{account,account_jobs,communities,content_index,governance,inbox,qr_login,qr_state,report,sessions,users}.rs`
  共 **20 个** `#[ignore]` PG 测试全部改为「有 `WXLIKE_TEST_PG_URL` 就连真实 PG 跑、
  没有就在开头 `return`」的普通 `#[test]`（沿用 `storage.rs` 既有约定），
  `crates/platform` 内已无 `#[ignore]`。真实 19.0 上
  `cargo test -p wxlike-platform --lib -- postgres_ pg_ --test-threads=1` =
  **27 passed / 0 failed / 0 ignored**（20 个目标 + 7 个被名字命中的相邻 PG 测试）；
  未设置 `WXLIKE_TEST_PG_URL` 时全量 `--lib` 仍 **100 passed / 0 failed / 0 ignored**。
  唯一基线失败（`postgres_repo_covers_insert_list_touch_and_revoke`，期望 1 实得 2）
  根因是 `ci/jobs/build/pg_m017_backfill_fixture.sql` 播种的 `expires_at=200` 行被
  全局 `delete_expired_batch(200,10)` 计入——属**测试隔离**问题，修复是在该测试播种前
  按同一截止线前置清理，断言原样保留，未改业务 SQL。
  CI 步骤：`pg-migration` 内 `bash ci/jobs/build/pg_platform_tests.sh`（放在
  restore drill **之前**，避免 drill 种子数据污染全局计数断言）。
- **真实 SQLite 快照全量导入（S4 行导入）**：仓库内可复现生成器
  `composition/data-import/build_representative_snapshot.py`（固定 seed=20261204，
  二次生成字节级一致，sha256 `ff0027e8…a787`）产出 **110 表 / 2293 行**
  代表性快照（**非生产**）；导入器计划 **107 表**（跳过 `wallets`/`ledger` 由 M013 处理、
  `identity_session_token` 由 M017 sidecar 处理），实际 **107/107 `verified`**，
  装载 **2243 行**，三方（SQLite 计数 / PG 实时计数 / `import_table` 台账）**0 不一致**。
- **钱包/账本对账**：M013 严格模式（无补差）8 钱包 / 36 流水 → 36 日记账、72 分录、
  0 hold；不变量 I1–I10 全绿（每笔双分录配平、无孤儿分录、无悬空 hold、无负余额、
  全局净额 0）；钱包余额合计 **5,348,548 minor**，SQLite 钱包 = 带符号流水汇总 =
  PG `wallet_balances` 视图，逐户 8/8 相等。
- **`--resume`**：verify 阶段 `taskkill /T /F` 真实中断（中断快照 64 表 verified /
  43 表 loaded），清 30 分钟租约后同 work-dir/run-id `--resume`，只补跑 42 表、
  与已 verified 的 64 表 **overlap=0**，60.4s 收尾，最终 107/107 verified。
- **停写窗口测量**：`window.json` 记录 `quiescent=true`、窗口 **145,741 ms**、
  前后源 sha 与 `data_version` 不变、逐表 658–1367 ms；已显式标注
  `evidence_class=non_production` / `production_cutover_claim=false`，
  **不得**当作生产停写窗口。
- **Windows 导入器缺陷（真缺陷，已修）**：`composition/data-import/wximport/pg.py`
  的 `iter_copy_rows` 在 Windows 上把 `psql.exe` 的 `COPY … TO STDOUT` 管道里的
  字段内 `\n` 翻成 `\r\n`，导致 `\r\n` 变 `\r\r\n`、`users` 视图摘要不一致；
  修复为 win32 走 `\copy … TO <临时文件>`（二进制安全），Linux 保持流式原路径。
- **restore drill（S5）**：`ci/jobs/build/pg_restore_drill.sh` 在原有
  dump→过滤→建库→restore→回放 10 个 `pg_migration_asserts*.sql` 之上新增
  **数据级断言**：15 张表 `count(*)` 源 vs 恢复、6 项金额标量汇总、
  8 个不可变表 UPDATE/DELETE 必须报 **SQLSTATE P0001**。本地 19.0 连跑两次
  exit 0（dump 263,616 bytes，26.95s / 36.28s），新增静态结构测试
  `ci/jobs/tests/test_restore_drill_pg.py` 8/8 OK。CI 侧同一脚本已在
  run 47189413224（job `pg-migration`，SHA `419a01a3`）的 `postgres:19.0` 服务容器上
  打印 `restore drill: OK`。
- **仍不能证明**：生产快照与生产数据分布；生产停写窗口与外部停写信号；
  生产拓扑（单主/副本）、备份与 PITR（`deploy/production/backup.sh` 只有 SQLite
  `.backup`，全仓无 WAL 归档，`backup-restore.md:91` 仍 defer PG）；
  PG-only 表（`ledger_holds`/`commerce_orders`/`commerce_refunds`）的非空业务不变量；
  生产规模性能/锁等待；`PostgresPool` 的 `max_connections(8)` 仍是硬编码。

## S6 commerce/ledger PG repository 与 vm Linux 侧 19.0 复验（2026-12-04）

本节同样是**实际跑出来才写**。与 S5 的区别：S5 是 Windows 本地 19.0 + CI 容器，
本节是 **vm Linux 上 `postgresql-19`（PGDG `19.0-2.pgdg22.04+1`，`127.0.0.1:5432`）**
上重新采集的独立证据，数字不复用 S5。

- **commerce / ledger 的 PG repository（补齐 S2 的最后两个域）**
  - 端口定义：`crates/persistence/src/{commerce,ledger}.rs`（`CommerceRepo` / `LedgerRepo`
    trait + DTO），与既有 `UsersRepo` 同风格。
  - ledger 实现：`crates/ledger/src/repo/{mod,pg}.rs`（`SqliteLedgerRepo` 委托既有
    `store::*`，`PostgresLedgerRepo` 为 sqlx 实现），后端按 `StorageConnection` 选择。
  - commerce 实现：`crates/admin/src/commerce/{backend,pg,sqlite_repo,repo_error}.rs`，
    后端选择器 `CommerceBackend`，SQLite 侧委托既有 `service/*` 语义。
  - 并发正确性：SQLite 的 `IMMEDIATE` 串行等价物在 PG 侧用 `SELECT … FOR UPDATE`
    行锁 + 唯一约束 `ON CONFLICT`；幂等键摘要 `request_digest_hex` 两后端共用一份实现
    （`posting.rs` 导出，避免摘要漂移）。
- **真实 PG19 parity 测试（不是 ScriptedExec）**：`crates/ledger/tests/pg_ledger_parity.rs`
  （2 passed）与 `crates/admin/tests/pg_commerce_parity.rs`（2 passed），测试开头读
  `WXLIKE_TEST_PG_URL`，未设置则 `return`（与 platform 既有约定一致）。同一业务脚本
  分别在 SQLite 临时库与 PG 临时 schema 上跑，整体快照（余额/分录/journal/日结 checksum）
  逐字段相等。实测并发：ledger 20 线程 × 100 笔恰 10 成功 / 10 `Insufficient`，
  同键 1 `Applied` / 9 `Replayed`；commerce 10 × 2000 恰 5 成功 / 5 容量拒绝（used=10000），
  同键 1 插入 / 9 重放。临时 schema 用完 `DROP SCHEMA … CASCADE`。
- **回归基线**：`cargo test -p wxlike-ledger` **27 passed**、
  `cargo test -p wxlike-admin` **238 passed**（lib 150 + 集成 87 + doctest 1），
  均 0 failed；`cargo clippy -p wxlike-ledger -p wxlike-admin --all-targets -- -D warnings`
  RC=0。
- **真实导入与对账（vm 复验）**：`build_representative_snapshot.py` 固定 seed 产出
  **110 表 / 2293 行**（sha256 `94995fcc…aaa63dd1`）→ `import_all.py`
  **107/107 verified / 2243 行**、failures=[]；三方对账 A（SQLite 钱包）= B（PG
  `wallet_balances`）= C（PG 钱包侧分录）= D（SQLite 带符号流水）= **5,348,548 minor**，
  差额全 0，全局分录合计 0、0 不平衡 journal、8 户逐户 diff=0；M013 重跑与
  `--resume`（52 ms）均幂等。
- **停写窗口（非生产）**：`scripts/pg_stop_write_window.sh` 在自建 19.0 实例上实跑，
  `duration_ms=11102`，5/5 写入被 **SQLSTATE 25006** 拒绝，resume 后探针写入成功，
  前后行数一致；`evidence_class=non_production`，不构成生产窗口。
- **回退快照 / PITR / 物理 restore（脚本可复用）**：
  `scripts/pg_sqlite_rollback.py`（`VACUUM INTO` 快照 sha256 `c7aeac26…`，污染后
  回滚到字节一致 + 余额 5,348,548 复原）；`scripts/pg_pitr_drill.sh`
  （`archive_mode=on` + 本地归档 52 段 + `recovery_target_time`，**RTO=3 s**，
  恢复后 25 行 / 298,785 与目标一致，`pg_waldump` 命中 25 条 Heap INSERT）；
  `scripts/pg_physical_restore_drill.sh`（`pg_basebackup` + `pg_verifybackup`
  `backup successfully verified`、新端口恢复 **RTO=4 s / 模拟 RPO=52 s**、8 项一致性检查全过）。
- **runbook**：`docs/ops/pg-cutover-runbook.md`（前置检查、停写信号、导入校验、
  回退触发与决策人、PITR 保留、restore 验收、演练频率、`owner` 占位）。
- **默认存储**：仍为 **SQLite**。`WXLIKE_STORAGE=postgres` 需显式开启，
  `max_connections(8)` 仍硬编码；**未做生产验收前不切默认**。
- **本节仍不能证明**（逐条 `owner/ops` 阻塞，详见
  `/home/user/pg-import-drill-report.md` 第十一节 B1–B8）：生产快照获取与脱敏、
  生产停写信号与应用协调、真实生产拓扑（单主/副本/池）、生产 PITR 保留与异地备份、
  生产备份演练窗口与 RTO/RPO 签字、生产回滚开关与 PG→SQLite 反向同步、
  生产迁移执行与真实账本核对、割接后巡检告警。

## S2 设计决策（开工前需拍板）
- **PG 驱动**：`sqlx`（编译期校验、自带池）vs `tokio-postgres`（更贴近现有手写 SQL 风格）。现有 `crates/platform/src/domain/repo/*.rs` 是手写 SQL，`tokio-postgres` 迁移成本可能更低；`sqlx` 的编译期查询校验在 132K 行手写 SQL 上收益有限。
- **双实现策略**：trait 双实现（`PlatformXxxRepo for SqliteRepo / PgRepo`）vs 条件编译 vs 单一 `Storage` 端口。trait 双实现类型与编译时间翻倍；条件编译会让"同一份逻辑两种方言"难以对账；单一端口需在 repo 层引入方言抽象。**建议先做单一 `Storage` 端口 + SQLite 实现跑通，再落 PG 实现**——方向性决策，需 owner 拍板。
- **停写窗口**：切换必须"停写 > 导入 > 影子读对账 > 切读 > 启用写"；窗口时长要有测量（`composition/data-import` 的 `window.json` 产出），不允许无测量的在线双写。当前只有源侧 SHA/data_version/耗时测量，生产窗口长度与外部停写信号仍需 owner 评审。
- **真实版本**：已拍板 PostgreSQL **19.0**（2026-11-19 GA，官方当前最新稳定版）；
  CI 冒烟目标同步切到 `postgres:19.0`。部署拓扑（单主 / 单主+只读副本）仍未拍板。

## 后续待办（未落地，属 G00-04 剩余工作）

1. **PG repository**：platform 的 `StorageProfile` / `Db` PG profile、平台域
   repo 端口化、identity 可复用面与 relations 治理写路径均已落地，
   且 20 个 PG 测试已在真实 19.0 上跑通（S5）。**2026-12-04 已补齐 commerce/ledger
   两个域的 PG repository 与真实 19.0 parity 测试（S6）**，S2 端口化范围内不再有
   未接后端的域。服务端默认仍是 SQLite（`WXLIKE_STORAGE` 未设为 postgres），
   PG 不是默认路径，默认切换需等生产验收（S6 末段 blocker）。
2. **数据导入**：`composition/data-import/` 工具链已落地（S4），
   覆盖盘点/计划/CSV/装载/回读摘要/中断续跑/停写窗口；110 表形状普查在
   PostgreSQL 空库全绿；2026-12-04 已对**可复现的非生产代表性快照**完成
   107/107 全量行导入、三方对账与钱包账本不变量（S5）。
   仍需对**生产快照**执行同一流程，并在生产停写窗口演练。
3. **restore drill**：2026-11-27 起 CI 用 `postgres:19.0` 服务容器 + 容器内 pg_dump；
   2026-12-04 已在 19.0 上实跑并补数据级断言（行数/金额/不可变 P0001，S5），
   CI run 47189413224 打印 `restore drill: OK`。
   生产部署环境的 drill 仍需在割接窗口前实跑：`deploy/production/backup.sh` 只有
   SQLite `.backup`，无 PG 生产备份脚本、无 WAL 归档（不具备 PITR），
   `deploy/runbooks/backup-restore.md:91` 仍 defer。
4. **真实版本/拓扑**：生产 PG 大版本已定为 19.0（已实测）；连接池实现是 sqlx
   `PgPoolOptions`，**`max_connections(8)` 硬编码**；单主 vs 单主+只读副本、
   池参数化、备份/PITR、割接回滚预案均属 **owner 决策**，未拍板、不构成验收通过。

## 与 SQLite 的一致性对账口径

- 对账目标是「同一编号、同一业务语义在 SQLite 与 PG 上等价」，而不是逐字节相同。
- 计数与摘要：按域表对齐行数、关键唯一键（`business_key` / `operation_id` /
  `request_digest`）与金额汇总；余额只能由 `ledger_entries` 聚合导出，不存余额列。
- 不变量：分录不可变（四表 UPDATE/DELETE 被数据库拒绝）、journal 配平
  （`SUM(amount_minor) = 0`，按 currency 分组）、日结快照与逐账户余额一致。
- 编号口径引用 `migrations.json` 的 `policy`；工作顺序与验收依赖引用
  `integration-requests/G00/G00-04.yaml`（`plan_after_unblock` 五步、`acceptance_carryover`）。
- 发布门槛：`ci/jobs/policy/known-gaps.json` 的 `G00-04-PG`（`blocks_release=false`）
  与 `integration-requests/G16/G16-05.yaml` 的 `G16-05-PG` 需对齐；`G00-04-PG` 的
  `close_when` 是「PG profile 落地 + restore drill 跑 PostgreSQL」，本文件完成
  M010 与 CI 冒烟**不等于**该 gap 关闭。
