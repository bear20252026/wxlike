# M-01：SQLite 迁移链版本化、单事务与并发启动

审计证据：`crates/platform/src/storage/migrate.rs:13-27`（当时行号）——顺序跑
13 个迁移函数，没有 schema 版本表、没有外层事务；`migrate.rs:38-43,122-147`
先 `has_column` 再 `ALTER TABLE`。

## 根因

1. **没有版本概念**：每次打开库都从第 1 步跑到第 13 步，靠每一步自己
   `IF NOT EXISTS` / `has_column` 兜底。步骤之间的"是否已应用"只存在于代码
   形状里，不在数据里——新加一步时，没人能回答"线上这个库跑到哪了"。
2. **没有外层事务**：任何一步失败（磁盘满、被锁、DDL 冲突），前面的建表/
   `ALTER TABLE` 已经落盘，留下半套 schema；下次启动再从第 1 步跑，靠幂等
   兜，但"半套 schema + 版本未知"期间进程已经拿这个库服务过。
3. **并发启动没有串行化**：两个进程同时打开同一个库，各自按同一顺序执行
   DDL，第二个会在 `ALTER TABLE ... ADD COLUMN` 上拿到 duplicate column 或
   `database is locked`，启动直接失败。

## 修复

- **版本表**：`schema_migrations(version INTEGER PRIMARY KEY, name TEXT,
  applied_at INTEGER)`。`MIGRATIONS` 把 13 个历史步骤固化成
  `(version, name, apply(&Connection))`，版本号只追加、不改旧号；重启只跑
  `MIGRATIONS - 已记录版本` 的差集。
- **单事务**：`apply_migrations` 用 `transaction_with_behavior(Immediate)`
  包住"建版本表 + 逐步执行 + 写版本行"，任何一步返回 `Err` 就整链回滚；
  版本行与 DDL 同生共死，不会出现"表建了、版本没记"或反过来。
- **并发启动**：`BEGIN IMMEDIATE` 先拿 SQLite 写锁，后到的进程在
  `busy_timeout`（`configure_sqlite` 已设 5s）内等锁，拿到锁时版本表已经
  记好，差集为空，直接返回。不需要额外的文件锁；SQLite 的写锁就是权威锁，
  跨进程有效。
- **老库基线**：M-01 之前的库没有版本表。所有历史步骤本来就是幂等的，所以
  老库走同一条路径：整链执行一次（重复的 `IF NOT EXISTS`/`has_column` 是
  no-op），成功后一次性记满 13 条，等价于"基线到 13"。不猜、不回填假版本。
- 迁移函数从 `impl SqliteStorage` 的 `&self` 方法改成
  `fn(&Connection) -> Result<()>`：执行器决定连接与事务边界，步骤本身不再
  自己 `lock()`，也就不会在事务里二次加锁。

## 测试

`crates/platform/src/storage/migrate.rs` 新增 5 条（本模块内测试，直接操作
连接，不需要起服务）：

- `the_chain_records_every_version_once`：空库跑完整链 → 版本 1..13 各一行，
  且 `users` 表真的存在（不是只写台账）。
- `a_recorded_version_is_never_applied_again`：已记录的版本再跑必须被跳过
  （用一个"执行就 panic"的步骤证明它没被执行）。
- `a_failing_step_rolls_the_whole_chain_back`：第 2 步失败 → 第 1 步建的表
  与 `schema_migrations` 都不存在；随后用干净链重跑仍能成功（连接没被弄坏）。
- `an_old_database_is_upgraded_and_baselined`：模拟 M-01 之前的库（旧链前 8
  步、无版本表）→ 重开跑新链 → 记满 13 条，第 12 步的 `users.deleted_at`
  确实补上。
- `concurrent_startups_serialise_on_one_chain`：4 个线程各自打开同一个文件库
  并跑迁移 → 全部成功，版本表只有 13 行（重复跑 3 次均稳定）。

## 影响面

- `SqliteStorage::open` 的调用方零改动：迁移仍然在打开时一次跑完；新增的
  只是"版本表 + 事务 + 锁"。
- 老库首次用新二进制启动会多一次整链扫描（13 步都是 no-op 级别的
  `PRAGMA table_info`/`CREATE IF NOT EXISTS`），实测内存库 <10ms、文件库
  同量级；之后每次启动只查 13 行版本表。
- 迁移链里没有任何 `BEGIN`/`COMMIT`/`VACUUM`，全部语句都能进事务（已在
  5 条测试里覆盖）；未来新增步骤同样必须遵守"不得自开事务"。
- 只做向上迁移。回滚仍靠备份/旧二进制读新库（新列只增不删，既有约定不变）；
  没有 down migration，也不打算加。
- PostgreSQL profile 仍是受控错误（未实现），本批不触碰 PG 路径。

## 验证

- `cargo test -p wxlike-platform --lib --locked`：79 passed / 20 ignored
  （含新增 5 条；旧库升级与并发启动都在内）。
- `cargo test -p wxlike-platform --lib storage::migrate --locked`：5 passed。
- `cargo fmt --all -- --check`、`cargo clippy -p wxlike-platform --lib -- -D warnings`：
  见提交后的 CI（本机 4 核 + 网络盘，platform 全量 clippy 链接时间不可控，
  本地只做 `cargo test` 编译级别的检查）。
- 未在真实部署库上做升级演练；本批证据是连接级测试（含文件库），部署验收
  仍需一次"拿线上库副本启动新二进制"的演练。

## CI 收尾：表结构快照（`281ab18` 之后）

批 96 推送后 `ci` 在 ubuntu / macos 的 `test` job 红在
`crates/platform/tests/schema_snapshot.rs::schema_matches_the_committed_snapshot`，
原因很直接：版本表 `schema_migrations` 是新表，而
`crates/platform/tests/schema_snapshot.txt` 仍是旧结构的快照。

这条测试存在的意义就是"改表必须显式改快照"，所以不该绕开。按测试头部写的
更新方式重新生成：

```bash
WXLIKE_UPDATE_SCHEMA=1 cargo test -p wxlike-platform --test schema_snapshot --locked
```

diff 只有三行，正好是版本表的三列（排在 `reports.*` 与 `secret_settings.*` 之间）：

```
schema_migrations.version INTEGER notnull=0 pk=1
schema_migrations.name TEXT notnull=1 pk=0
schema_migrations.applied_at INTEGER notnull=1 pk=0
```

不带 `WXLIKE_UPDATE_SCHEMA` 重跑：`1 passed`。
快照只记录表结构（列名/类型/非空/主键），不记录索引与触发器，因此本次
M-01 没有别的快照影响面；`schema_migrations` 的 `version` 是主键，
`name`/`applied_at` 都非空，与 `apply_migrations` 的建表语句一致。

## CI 收尾二：PG 侧的两个快照消费者（`d503068` 之后）

同一份 `crates/platform/tests/schema_snapshot.txt` 还有第二个读者：
`crates/platform/src/storage.rs::required_pg_objects()` / `required_pg_columns()`——
PG profile 打开时要求 `public` schema 里存在快照里的**每一个**表与列。
`schema_migrations` 是 SQLite 迁移链自己的账本，PG 侧没有、也不该有
（PG 的迁移由 `pg-migration` 与导入控制表负责），所以这两个函数现在跳过
`ENGINE_BOOKKEEPING_TABLES = ["schema_migrations"]`，并新增
`engine_bookkeeping_tables_are_not_required_from_postgres` 用例钉住：
`required_pg_objects()` 不含 `schema_migrations`、`required_pg_columns()` 不含
它的列，同时 `users` 仍在。

第三个读者是 `crates/platform/tests/pg_schema_parity.rs`：它断言快照里每张表
在 `schema/proposals/**/*.sql` 里都有对应 `CREATE TABLE/VIEW`。同一条豁免
（`ENGINE_BOOKKEEPING_TABLES`）在这里也必须存在，否则"M-01 加了版本表"会被
判成"忘了写 PG 迁移"。为此该文件：

- 过滤掉记账表后再比对；
- 新增 `bookkeeping_exemptions_still_exist_in_the_snapshot`：豁免项必须真的还在
  快照里，表哪天被删了而豁免没删，会立刻红——否则豁免会悄悄挡住真正的漂移。

本地验证：`cargo test -p wxlike-platform --test pg_schema_parity --locked` 3 passed；
`cargo test -p wxlike-platform --lib --locked` 80 passed / 20 ignored。

## CI 收尾三：SQLite→PG 导入器（`1764cb1` 之后）

`pg-migration` job 在 `static` 步骤红在
`FAIL schema_migrations: target 'schema_migrations' is missing from PostgreSQL public schema`。
这次不是测试守卫，而是真的导入计划：`composition/data-import/wximport/sqlite_source.py::list_tables`
把快照里的每张表都当成待导入对象，于是 M-01 的版本表也被排进计划，
`pg.py::apply_catalog` 在 PG 目录里找不到同名目标就拒绝执行——这正是它该做的事
（宁可拒绝，也不猜一个落点）。

修法：把"引擎自己的账本"变成一个显式常量，而不是在各处零散过滤。

- `sqlite_source.py` 新增 `ENGINE_BOOKKEEPING_TABLES = frozenset({"schema_migrations"})`，
  `list_tables()` 统一跳过（census / plan / preflight 都走这一个入口，
  所以 `preflight.py` 的"110 张表"检查仍然是 110，不会因为版本表变成 111）；
- `snapshot.py::build_snapshot_database` 建 shape 库时同样跳过，并保持
  "建出来的表集合 == 返回的表集合"，不制造第二套口径；
- 测试：`test_sqlite_source.py` 新增"建了 `schema_migrations` 也不出现在
  `list_tables` 里"；`test_snapshot.py::test_platform_snapshot_has_all_110_tables`
  改成断言快照本身 111 张表 / 707 列，并显式要求 `schema_migrations` 在快照里
  （它该被记录、不该被导入）。

本地：`cd composition/data-import && python3 -m unittest discover -s tests -q` → 69 tests OK。
