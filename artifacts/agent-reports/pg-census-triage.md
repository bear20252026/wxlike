# pg-migration CI 失败只读诊断：`pg_data_import_census` 口径裁决与 A/B 改法

- 仓库：`/home/user/Doubao/chats/38455306599034882/wt/prefill`（git worktree）
- 分支 / HEAD：`build/prefill-server` @ `263c0d5`（工作树干净，未改任何文件、未 commit）
- 诊断日期：2026-12-13
- 任务边界：**只读诊断**。仅在 `/tmp` 写过临时 SQLite/中间产物；仓库内唯一新增文件就是本报告。
- 结论速览见 §0；逐文件改法见 §4.4（A）与 §4.5（B）；实跑输出见 §1。

---

## 0. 结论（TL;DR）

1. **`call_session` 是运行期信令状态表，不是导入源业务真值。** 它由平台信令域在一通电话的 `invite/accept/decline/hangup` 时写入/条件更新（`crates/platform/src/domain/call_signaling.rs:177`、`:243`；`crates/platform/src/domain/repo/call_signaling.rs:34`、`:81`），生命周期=一通电话（`ringing→accepted→ended/declined/canceled/missed`），全仓**没有 DELETE、没有列表/历史读 API**，唯一读路径是参与者按 `cs_` id 查当前会话（`crates/platform/src/call.rs:72-86`）。它在 PG 侧**没有任何同名落点**（全仓 `*.sql` grep 为 0）；PG 设计里的通话历史是**异名异构**的 `calls` 表（`schema/proposals/G09/0001_calls.sql:4-20`），由 RTC 侧 `CallRecordSink` 写（`crates/rtc/src/call_store.rs:20-24,113-159`），并明确"数据丢失范围：仅通话历史（最近通话）。媒体与消息不受影响"（`G09/0001_calls.sql:36`）。丢失后进行中通话 404、主叫重新发起即生成新行自愈（`domain/call_signaling.rs:176`、`:222`）。**应从导入普查口径显式剔除并新增"运行期表清单"断言（方案 A）。**

2. **`group_mentions` 是服务端派生 @提及台账/投影，不是裸行拷贝意义上的独立真值，但它有 PG 同名落点。** 它由客户端在消息提交成功后调 `POST /api/groups/{id}/mentions` 补写（`crates/platform/src/groups_admin.rs:346-360`），`mention-all` 内部也落库（`crates/platform/src/domain/groups_admin.rs:369-376`）；`message_id` **没有外键到 mailbox**（`crates/platform/src/storage/migrate.rs:495`），普通群消息服务端不解析正文 @（既有报告 `artifacts/agent-reports/groups-server-report.md:388-394` 记载自动解析仍是剩余集成项），历史 @ 记录**不可完整重建**（同报告 `:170`："上线前的历史消息不补 @ 记录（无可靠提及元数据）"）。它在 PG 侧已有同名表+索引（`schema/proposals/G05/0003_content_pg_compat.sql:108-110`）。处置二选一：
   - **A1（推荐先落，CI 最小解锁）**：保留在导入计划内，由 census 形状校验把关 → 计划数 **108**；
   - **A2（产品确认不迁历史 @ 后）**：作为派生索引与 `call_session` 一起显式剔除 → 计划数 **107**（数字与旧断言巧合相同，但来源变为显式清单，且必须断言 skipped 精确集合）。
   - **不能**把断言从 107 直接改成 109/110 了事：`call_session` 无 PG 目标，`group_mentions` 的导入语义也未被论证。

3. **`schema_snapshot.txt` 是"全库 SQLite 结构清单"，不是"PG 数据导入表清单"。** 它由 Rust 快照测试对全部 `sqlite_master` 表逐列 `PRAGMA table_info` dump 生成（`crates/platform/tests/schema_snapshot.rs:26-63,69-118`），当前 **119 张表 / 764 列**（离线 `parse_snapshot` 实算）。census 把它当 `--snapshot` shape fixture 是 `census.py` 的**设计内用法**（`composition/data-import/census.py:54,68-75`；`wximport/snapshot.py:1-9` 自述"catalog fixture, not a data fixture"）；真正的"导入计划"由 `build_snapshot_database`（建空 SQLite）→ `build_plan`（`DEFAULT_SKIP`+mapping 过滤）→ `apply_catalog`（PG catalog 形状校验）三步决定。**用法本身正确，错误在于脚本把计划数硬编码成 107、注释仍写"110-table"，且 `assert payload["skipped"]` 只查非空、没有精确清单断言。**

4. **users 新增 `gender/region/phone` 不影响表计数**（列按表前缀聚合，`wximport/snapshot.py:87`；计划表数来自 `sqlite_master`，`wximport/plan.py:113`）：users 仍是 1 张表（18 列，快照 `:716-718`），全库表数仍为 119。**但列会进入 `apply_catalog` 形状校验**（`wximport/pg.py:198-203`）：PG 的 `users` 兼容视图（`schema/proposals/G02/0002_identity_pg_compat.sql:138-155`）与基表 `identity_user`（`:25-41`）都没有这三列，census 会报 `target 'users' has no columns for source data: ['gender','phone','region']`。这是除 107 计数外的**第三个独立红因**，A/B 都必须处理（补 PG 视图/基表列，或在普查口径中显式声明 users 走 M011 视图、新列属 PG 模型缺口另开任务）。

5. **推荐方案 A**：在 `wximport/plan.py` 建立带理由的显式"非导入源清单"（runtime / derived 两类），census shell 断言精确 skipped 集合与数量，Rust 侧 `storage.rs` / `pg_schema_parity.rs` 豁免常量同步（仓库已声明"三处消费者必须给同一答案"，`crates/platform/src/storage.rs:650-652`）。**方案 B（补齐 call_session PG landing 后断言 109）成本高且对运行期表语义错误**：要新建 PG DDL、CI DDL/断言、PG 应用仓库与 parity 测试，并在停写窗口拷贝可能陈旧的通话状态；不推荐。

---

## 1. 真实验证记录（只读，输出原文）

### 1.1 环境

- 执行机：云主机 `vm`（linux），`/opt/python3.12/bin/python3`；**无 `psql`、无 `sqlite3` CLI**；`127.0.0.1:5432` connection refused（无本地 PG）。
- 未修改脚本、未改任何仓库文件；临时产物仅 `/tmp/tmp*.sqlite`（脚本自身 `mktemp` 生成并 trap 删除）与 Python 内存计算。

### 1.2 原样运行 `ci/jobs/build/pg_data_import_census.sh`

**Run 1：无 `DATABASE_URL`（脚本第 8 行 `: "${DATABASE_URL:?...}"` 立即退出）**

```text
$ bash ci/jobs/build/pg_data_import_census.sh
ci/jobs/build/pg_data_import_census.sh: line 8: DATABASE_URL: DATABASE_URL is required
exit=1
```

**Run 2：给一个假 DSN（`postgresql://postgres:postgres@127.0.0.1:5432/wxlike`），无 psql**

```text
$ DATABASE_URL='postgresql://postgres:postgres@127.0.0.1:5432/wxlike' bash ci/jobs/build/pg_data_import_census.sh
snapshot: 118 tables -> /tmp/tmph39v5qzi.sqlite
Traceback (most recent call last):
  File "/home/user/Doubao/chats/38455306599034882/wt/prefill/composition/data-import/census.py", line 96, in <module>
    raise SystemExit(main())
  File "/home/user/Doubao/chats/38455306599034882/wt/prefill/composition/data-import/census.py", line 80, in main
    payload = census_payload(plan, Psql(dsn, binary=binary).catalog())
  File "/home/user/Doubao/chats/38455306599034882/wt/prefill/composition/data-import/wximport/pg.py", line 376, in __init__
    raise PsqlError("psql is not on PATH; install the PostgreSQL client tools")
wximport.pg.PsqlError: psql is not on PATH; install the PostgreSQL client tools
exit=1
```

要点：

- 离线部分（`--snapshot` 建空 SQLite）**可以跑**，且打印 `snapshot: 118 tables`（119 张快照表剔除 `schema_migrations` 后的数量，见 §3.2）。
- 完整 census **不能离线跑**：`census.py:80` 必须 `Psql(dsn).catalog()` 连真实 PG 取 `pg_class/pg_attribute` 目录（`wximport/pg.py:27-63,460-461`），且 `Psql.__init__` 先要求 `psql` 二进制（`pg.py:374-376`）。CI 由 `postgres:19.0` service 提供（`ci/jobs/build/job.yml:319-334`）。
- `census.py --help` 确认参数：`--snapshot/--sqlite/--mapping/--psql/--output`，DSN 只从 `WXLIKE_PG_URL` 环境变量读（`census.py:60-62`，argv 不接受 DSN）。

### 1.3 离线复算计数链（同一套生产代码，不连 PG）

```text
snapshot distinct tables : 119
snapshot total columns   : 764
users columns            : 18 -> ['gender', 'region', 'phone']
after engine-bookkeeping exclusion (build_snapshot_database): 118
plan.tables (census payload tables/verified): 109
plan.skipped: 9
  SKIP identity_qr_create_counter :: ephemeral QR rate-limit buckets, expired rows are GC'd
  SKIP identity_session_token :: M017 migrated the sid sidecar into identity_session_meta
  SKIP ledger :: M013 replays ledger entries into journals, never copies rows
  SKIP local_history_cursor :: device-local read watermark of the local history copy
  SKIP local_history_message :: device-local offline copy; server truth is the mailbox table
  SKIP local_history_retention :: device-local retention policy (days/max messages)
  SKIP session_local_delete :: device-local delete tombstones with a recover window
  SKIP session_unread_flag :: device-local manual unread baseline; server keeps read_cursor
  SKIP wallets :: M013 derives ledger_accounts from immutable ledger entries
call_session in import plan: True
group_mentions in import plan: True
A1 exclude call_session only -> planned: 108
A2 exclude call_session+group_mentions -> planned: 107
B keep both -> planned: 109
```

复算方法：`PYTHONPATH=composition/data-import` 调 `wximport.snapshot.parse_snapshot/build_snapshot_database` 与 `wximport.plan.build_plan`，临时 SQLite 写在 `tempfile.TemporaryDirectory()`。

### 1.4 既有 Python 单测实跑（过期断言，佐证口径漂移）

```text
$ cd composition/data-import && PYTHONDONTWRITEBYTECODE=1 PYTHONPATH=. \
    python3 -m unittest tests.test_snapshot -v
...
FAIL: test_platform_snapshot_has_all_117_tables (tests.test_snapshot.SnapshotDatabaseTest)
  File ".../tests/test_snapshot.py", line 72, in test_platform_snapshot_has_all_117_tables
    self.assertEqual(len(tables), 117)
AssertionError: 119 != 117
Ran 6 tests in 0.009s
FAILED (failures=1)
```

`composition/data-import/tests/test_snapshot.py:72-73` 仍断言 **117 表 / 742 列**（旧基线），当前 119 / 764，同样会红（该 Python 测试未被 CI 调用，CI 只跑 `python -m unittest discover -s ci/jobs/tests`，见 `ci/jobs/generated/ci.yml:505`，但它是仓库内的口径证据，A/B 都应同步）。

### 1.5 未执行项（如实说明）

- 未跑真实 `census.py`（缺 `psql` + PG19 实例）；CI 内 `apply_catalog` 的 `verified` 终值需在 PG 环境确认。
- 未编译运行 `cargo test -p wxlike-platform --test pg_schema_parity`（避免长编译）；改用与该测试同口径的离线正则复刻：非豁免快照表 112 张，**唯一在 `schema/proposals/**/*.sql` 中找不到 `CREATE TABLE/VIEW` 的是 `call_session`**；`users/sessions/media` 是 M011/M012 兼容视图（`G02/0002_identity_pg_compat.sql:138` 等 `CREATE OR REPLACE VIEW`），`group_mentions` 命中 `G05/0003:109`。权威结论以 cargo 实跑为准。

---

## 2. 问题一：`call_session` 与 `group_mentions` 在语义上是不是"导入源数据"

### 2.1 `call_session`：运行期信令状态表（裁决：**不是导入源**）

**(a) 谁写入、何时写入**

- 建表迁移注释自述为"服务端权威状态机，持久化"：`crates/platform/src/storage/migrate.rs:507-508`
  > `/// P2 通话信令：1v1 通话会话表（服务端权威状态机，持久化）。`
  > `/// 媒体面不在此表：SFU/DTLS-SRTP 与 TURN 凭据由独立媒体平面承接（见报告）。`
- 主叫发起时插入一行 `ringing`：`crates/platform/src/domain/call_signaling.rs:176-189`
  > `let id = format!("cs_{}", crate::auth::random_hex(16));`
  > `repo::insert_session(&conn, &repo::CallSessionRow { id: id.clone(), ..., state: CallState::Ringing.as_str().to_string(), ... ended_at: 0 })`
- 接听/拒绝/挂断走条件 UPDATE 推进状态机：`crates/platform/src/domain/call_signaling.rs:219-253`（`repo::advance_state`，`crates/platform/src/domain/repo/call_signaling.rs:81-93`，`WHERE id=? AND state=?` 乐观并发）。
- 仓储层只有 `insert_session / get_session / advance_state`（`repo/call_signaling.rs:34,55,81`），**全仓 grep 无 `DELETE FROM call_session`**。

**(b) 生命周期多长**

- 状态机定义在 `domain/call_signaling.rs:5-11`：`ringing → accepted → ended`，或 `ringing → declined/canceled/missed`；终态动作非法（`:13-16,71-77`）。一行对应一通电话，终态写 `ended_at`（`:242`）。
- 代码层无 TTL/GC/清理作业，终态行物理保留；但**没有任何列表/历史读 API**：唯一读路径是参与者按 id 查详情，非参与者 404（`domain/call_signaling.rs:197-204`），HTTP 入口仅 `GET /api/call/{conv}` 对 `cs_` 前缀分派（`crates/platform/src/call.rs:69-86`）。即"持久化的运行期状态机快照"，终态后无业务消费者。

**(c) 能否从源库/上游数据重建**

- **不能从 mailbox/消息重建**：它记录的是实时信令状态（振铃/接听/挂断/超时），消息表不含通话信令事件；`conv_id` 只是关联键（`migrate.rs:513`）。
- 丢失后的**自愈路径**：进行中的通话在 `call_advance` 里 `get_session` 为 `None` → `NotFound`（`domain/call_signaling.rs:222`），客户端重新发起 `call_invite` 即生成新的 `cs_` 行（`:176-189`）；无下游表外键引用它（建表 DDL 只有指向 `users` 的出站 FK，`migrate.rs:514-515`；全仓无 `REFERENCES call_session`）。

**(d) PG 侧落点与"丢失后 PG 侧自愈"**

- **PG 无同名对象**：`grep -rln --include='*.sql' call_session schema/ ci/` 为 `NONE`；CI `pg-migration` 的 DDL 序列（`ci/jobs/build/job.yml:349-412`）也不创建它。
- PG 设计里的通话历史是**另一张异名异构表 `calls`**：`schema/proposals/G09/0001_calls.sql:4-20`（`call_id/caller_device/answer_device/reason/started_at_ms...`），由 RTC 侧 `CallRecordSink` 持久化（`crates/rtc/src/call_store.rs:20-24,113-159`），与平台 `call_session` 不是同一张表、也不是同一套写入路径。该提案明确回滚/丢失范围：`G09/0001_calls.sql:36`
  > `--   * 数据丢失范围：仅通话历史（"最近通话"）。媒体与消息不受影响。`
- 因此把 `call_session` 当割接行拷贝源会得到一个**PG 侧无目标、无应用仓库、无消费者**的休眠表；正确方向是"PG 侧信令状态从空开始、新呼叫写 PG"，通话历史走 G09 `calls` 独立迁移，而不是 COPY 这张运行期表。

**裁决：运行期状态表（runtime state），不属于导入源数据。** 与仓库已有的 `identity_qr_create_counter`（60s 限流桶，`wximport/plan.py:42-43`）、`session_unread_flag/session_local_delete`（本机态，`plan.py:39-41`）同属"操作/运行态而非可迁移用户真值"，只是它在服务端而非设备端，需要单独的服务端运行期清单（见 §4.4 第 7、8 项）。

### 2.2 `group_mentions`：派生 @提及台账/投影（裁决：**非裸行拷贝真值；有 PG 落点，处置需产品拍板**）

**(a) 谁写入、何时写入**

- 建表迁移注释：`crates/platform/src/storage/migrate.rs:488-490`
  > `/// P0 群聊端到端：@提及服务端台账（新表，老库幂等创建）。`
  > `/// SQLite 与 PG 双兼容：DDL 只用 TEXT/INTEGER 与 IF NOT EXISTS，`
  > `/// PG 对应提案见 schema/proposals/G05/0003_content_pg_compat.sql。`
- 域层写入：`crates/platform/src/domain/groups_admin.rs:402-440` `record_group_mentions`，逐被提及者调仓储 `insert_group_mention`（`crates/platform/src/domain/repo/groups_admin.rs:275-296`，`ON CONFLICT(group_id,message_id,mentioned_user_id) DO NOTHING` 幂等）。
- 两个入口：
  1. `POST /api/groups/{group_id}/mentions`，**发送侧在消息提交成功后由客户端调用**：`crates/platform/src/groups_admin.rs:346-360`
     > `/// POST /api/groups/{group_id}/mentions：@提及落库（发送侧在消息提交成功后调用）。`
  2. `@所有人` 内部"先落库再扇出"：`domain/groups_admin.rs:369-376`（构造 `kind:"mention"` Custom 帧，`payload` 带 `all/user_ids`，随后 `self.record_group_mentions(...)`）。

**(b) 生命周期与读取面**

- 读取：`GET /api/groups/{id}/mentions` 增量拉取"发给我的 @"（`domain/groups_admin.rs:442-458`；仓储 `repo/groups_admin.rs:298-314`，`created_at > since_ms`，limit 1..=200；HTTP 层 `groups_admin.rs:372-386`）。
- 无 `DELETE FROM group_mentions`（grep 为 0）；行随 `groups/users` 外键 `ON DELETE CASCADE` 清理（`migrate.rs:494,496-497`）。它是**持久台账**，不像 `call_session` 那样随单次通话结束而失效。

**(c) 能否从源数据重建 / 丢失后自愈**

- 消息正文的权威源是 `mailbox`（服务端真值），但 `group_mentions.message_id` **只是裸 TEXT，没有外键到 mailbox**（`migrate.rs:495`：`message_id TEXT NOT NULL`）。
- 普通群消息的 @ 元数据**不由服务端解析正文生成**：既有交付报告明确把"发送成功后自动解析正文 @uid 并调用 `record_group_mentions`"列为**剩余集成项**，在接线完成前由客户端显式 POST（`artifacts/agent-reports/groups-server-report.md:388-394`）。
- 历史不可完整回填：`groups-server-report.md:170`
  > `- group_mentions 为新台账，无需历史回填；上线前的历史消息不补 @ 记录（无可靠提及元数据）。`
- 丢失后的自愈：新消息由客户端重新 POST / `mention-all` 重新落库；但**历史 @ 收件箱无法从 mailbox 可靠重建**（缺结构化提及元数据）。

**(d) PG 侧落点**

- **已有同名 PG 表+索引**：`schema/proposals/G05/0003_content_pg_compat.sql:108-110`
  > `-- group_mentions (P0 群聊端到端：@提及服务端台账；SQLite 权威 DDL 见 crates/platform/src/db/schema.rs)`
  > `CREATE TABLE IF NOT EXISTS group_mentions ( group_id TEXT NOT NULL, message_id TEXT NOT NULL, sender_id TEXT NOT NULL, mentioned_user_id TEXT NOT NULL, created_at BIGINT NOT NULL, PRIMARY KEY (group_id, message_id, mentioned_user_id) );`
  > `CREATE INDEX IF NOT EXISTS idx_gm_mention_user ON group_mentions (mentioned_user_id, created_at);`
- 离线 parity 复刻：它是 112 张非豁免快照表中唯一能在 `schema/proposals` 命中 `CREATE` 的新表之一（`call_session` 是唯一缺失项）；`crates/platform/tests/pg_schema_parity.rs:131-138` 守卫"每张非豁免 SQLite 表都有 PG 对象"。
- 但 CI 的 PG 形状断言 SQL **未覆盖** `group_mentions`（`grep group_mentions ci/jobs/build/*.sql` 为 NONE）；`crates/persistence` 下无独立 PG 仓储（grep NONE），repo 函数走 `StorageConnection` 通用端口（`crates/platform/src/storage.rs:356-360`，SQLite/Postgres 双变体 + 占位符方言转换 `:77`）。

**裁决：派生投影/台账（derived projection），不是独立业务真值。** 它与 `wallets/ledger` 同属"非裸行拷贝"类——`wallets/ledger` 因 M013 双分录派生而被 `DEFAULT_SKIP`（`wximport/plan.py:20-27`），`group_mentions` 则是客户端补写的提及索引；差别是 `wallets/ledger` 有确定性重放路径（ledger entries → accounts/journals），而 `group_mentions` **没有完整重放路径**。因此：

- 若割接要保留"@ 我的"历史收件箱 → 它**应留在导入计划**（PG 目标已存在，census 形状校验可过），即 **A1，计划数 108**；
- 若产品确认割接不迁历史 @（接受 `groups-server-report.md:170` 的"不回填"口径）→ 应像 `wallets/ledger` 一样**显式 skip 并写明理由**，即 **A2，计划数 107**，PG 表保留供未来回填/重建。

### 2.3 运行期状态表 vs 业务真值表（判定维度对照）

| 维度 | `call_session`（运行期状态） | `group_mentions`（派生台账） | 对照：`mailbox`（业务真值）/ `wallets`（派生但可重放） |
|---|---|---|---|
| 写入方/触发 | 信令域，通话动作实时写（`domain/call_signaling.rs:177,243`） | 客户端发消息后补写 / mention-all（`groups_admin.rs:346`；`domain/groups_admin.rs:375`） | 消息提交管线 / M013 资金分录 |
| 生命周期 | 一通电话，终态后无消费者（无列表 API） | 持久，随群/用户 CASCADE；有增量拉取 API | 长期保留，多端同步/对账 |
| 独立读 API | 仅参与者按 id 查当前会话（`call.rs:72-86`） | `GET /groups/{id}/mentions` 增量收件箱（`domain/groups_admin.rs:442`） | mailbox 历史/搜索；钱包余额聚合 |
| 能否从源数据重建 | 不能（实时信令事件）；丢失靠重新呼叫自愈 | 部分不能：普通消息无结构化 @ 元数据，历史不可完整重建（`groups-server-report.md:170,388-394`） | mailbox 即源；wallets 可由 ledger 重放（`plan.py:20-24`） |
| 丢失后自愈 | 新 `cs_` 行，进行中通话 404（`domain/call_signaling.rs:222`） | 新消息重新 POST；历史收件箱缺失 | 从上游/备份恢复 |
| PG 同名落点 | **无**（`*.sql` grep NONE）；PG 历史是异名 `calls`（`G09/0001_calls.sql:4`） | **有**（`G05/0003:108-110`） | mailbox 走 G03；wallets 走 M013 视图/分录 |
| 割接行拷贝语义 | 错误：拷贝陈旧运行态到休眠表 | 可选：有目标、有用户价值，但属派生索引 | 真值/确定性派生，按各自迁移策略 |
| 普查处置 | **显式剔除 + 运行期清单断言（A）** | A1 保留（108）或 A2 显式剔除（107） | 既有 `DEFAULT_SKIP`/导入计划 |

---

## 3. 问题二：`schema_snapshot.txt` 的口径与 census 用法

### 3.1 快照到底是什么口径

- 生成器是 Rust 集成测试 `crates/platform/tests/schema_snapshot.rs`：`dump_schema` 对 `sqlite_master` 中全部用户表执行 `PRAGMA table_info`，输出 `表.列 类型 notnull= pk=` 一行一列（`:26-63`）；测试 `schema_matches_the_committed_snapshot` 打开临时库跑全部迁移后逐字节比对（`:69-118`），`WXLIKE_UPDATE_SCHEMA=1` 时重写快照（`:92-98`）。
- 测试头注释明确范围：**只记录结构（列名/类型/非空/主键），不记录索引与触发器**（`schema_snapshot.rs:22-23`）。
- 因此它是**全库 SQLite 结构清单（catalog inventory）**，当前 **119 张表 / 764 列**（§1.3），**不是**"PG 数据导入的表清单"，也不含任何行数据。

### 3.2 census 如何使用它（计数链离线实算）

`ci/jobs/build/pg_data_import_census.sh` 的数据流：

1. `census.py:13-15` 调 `census.py:74` `build_snapshot_database(--snapshot ...)`：`wximport/snapshot.py:112-163` 把快照解析成空 SQLite 库；`snapshot.py:119-123` 先剔除 `ENGINE_BOOKKEEPING_TABLES`（仅 `schema_migrations`，`wximport/sqlite_source.py:42`）。→ **119 − 1 = 118**（实跑打印 `snapshot: 118 tables`，§1.2）。
2. `census.py:78` `build_plan(sqlite_path, mapping)`：`wximport/plan.py:105-154` 读 `sqlite_master`（`plan.py:113`），合并 `DEFAULT_SKIP`（`plan.py:25-44`，9 张：`wallets/ledger/identity_session_token` + 6 张本机态）与 mapping skip，产出 `plan.tables`。→ **118 − 9 = 109**（§1.3）。
3. `census.py:80` `Psql(dsn).catalog()` 取 PG 目录，`census_payload` 对每张计划表单表 `apply_catalog`（`census.py:25-38`）：目标缺失/列缺失/类型不兼容都记 failure（`wximport/pg.py:187-233`）。
4. 输出 `payload["tables"]=len(plan.tables)`、`payload["verified"]=len(plan.tables)-len(failures)`（`census.py:43,45`）；shell 断言 `tables==107`、`verified==107`（`pg_data_import_census.sh:23-24`）。

**结论：把快照当 shape fixture 是 census 的设计内用法**（`census.py:1-6`、`snapshot.py:1-9` 均自述"catalog-only / shape fixture"）。**用法本身正确**；错误在三处：

- **硬编码 107 与口径漂移**：`pg_data_import_census.sh:23-24` 写死 107，而快照已从旧基线 117 表增至 119（新增 `call_session/group_mentions`），计划数变为 109；`pg_data_import_full_shape.sh:42` 还有第二处 `<> 107`（空快照真实导入的 `import_table` 行数断言）。
- **注释/文档仍写 110**：`pg_data_import_census.sh:2-5`（"reviewed 110-table snapshot"）、`census.py:5`（"all 110 SQLite tables"）、`wximport/snapshot.py:5,113`（"110 business tables"）、`pg_data_import_full_shape.sh:3`、`ci/jobs/build/job.yml:435,437` 步骤名"110 表"、`composition/data-import/build_representative_snapshot.py:4`。
- **skip 断言太弱**：`pg_data_import_census.sh:25` 仅 `assert payload["skipped"]`（非空即可），无法防止"随手加一个 skip 糊过去"；没有精确清单、理由与"清单内表仍存在于快照"的守卫（仓库已有同款守卫范式：`crates/platform/tests/pg_schema_parity.rs:142-153`）。

### 3.3 users 新增 `gender/region/phone` 是否影响表计数

**不影响表计数，脚本没有把列算成表。** 证据：

- 解析按 `table.column` 前缀聚合：`wximport/snapshot.py:73-87`（`table, column = qualified.split(".",1)`，`tables.setdefault(table, [])`）；表数 = 去重前缀数（离线 `awk -F. '{print $1}' | sort -u | wc -l` = 119）。
- 计划表数来自 SQLite `sqlite_master` 物理表（`wximport/plan.py:113` → `sqlite_source.py:45-57`），与列数无关。
- 离线实算：users 表 18 列（含 `gender/region/phone`，快照 `crates/platform/tests/schema_snapshot.txt:716-718`），全库仍 119 表 / 764 列（§1.3）。

**但列会影响形状校验（verified/failures）**，这是容易被"表计数不受影响"掩盖的独立红因：

- `apply_catalog` 对源列做子集校验：`wximport/pg.py:198-203`
  > `source_only = sorted(source_names - set(target_columns))`
  > `if source_only: raise PlanError(f"target {table.target!r} has no columns for source data: {source_only}")`
- PG 侧 `users` 是 M011 兼容视图，列只有 15 个：`schema/proposals/G02/0002_identity_pg_compat.sql:138-155`（`id/name/pw_*/totp_*/avatar/signature/created_at/deleted_at/suspended/disabled/suspended_until_ms`），基表 `identity_user` 同样 15 列（`:25-41`）；全仓 `*.sql` grep `gender` 为 NONE。
- 因此 census 跑到 users（依赖排序被强制置首，`pg.py:304-307`）时会记 failure：`target 'users' has no columns for source data: ['gender','phone','region']`。**只把 107 改成 109/108 而不处理这三列，census 仍会红。** 处置：要么给 `identity_user` 与 `users` 视图补 `gender/region/phone`（含插入触发器兜底，参照 `0002_identity_pg_compat.sql:167+`），要么在普查口径中显式声明 users 走 M011 视图、这三列属 PG 模型缺口并在 census 中以显式、带理由的列级豁免处理（不允许静默忽略）。

### 3.4 CI 失败控制流的精确说明（与"失败在 23-24 行"的关系）

`pg_data_import_census.sh` 开了 `set -euo pipefail`（`:6`）：若 `census.py` 非零退出（`census.py:92` `return 0 if payload["ok"] else 1`），shell 在 `:13-15` 即中止，**不会执行到 `:23-24` 的 assert**。离线无 PG 时已复现更早的失败点（§1.2 Run 2，`pg.py:376`）。在 CI 的 PG19 service 上，`census.py` 可能因 `call_session` 缺目标（`pg.py:193-194`）或 users 缺列（`pg.py:200-203`）非零退出；只有当 `census.py` 成功（PG catalog 全部通过）时，`:23-24` 的 `107` 断言才会成为失败点（实际计划数 109）。**两层红因都由同一组根因（快照口径与导入计划口径未对齐 + 两张新表/三列的 PG 缺口）造成，修复必须同时覆盖计数与形状。**

---

## 4. 收口方案：A / B 对比与推荐

### 4.1 方案 A（推荐）：重定义"导入源表清单"口径 + 显式清单 + 运行期断言

**思路**：census 的职责是"**裸行拷贝计划**的 PG 形状普查"（`census.py:1-6`、`pg_data_import_census.sh:2-5`），不是全库 schema 普查。把不参与裸行拷贝的表按 **runtime（运行期状态）/ derived（派生投影）** 两类显式登记到带理由的清单，`build_plan` 合并进 skip；shell 断言**精确 skipped 集合 + 数量 + 理由非空**；Rust 侧启动守卫与 parity 测试的豁免常量同步（`storage.rs:650-652` 已声明三处消费者同一答案）。

**两个子变体（group_mentions 的处置）**：

| 子方案 | 剔除表 | 计划数（算式） | census/full_shape 断言 | 适用前提 |
|---|---|---:|---|---|
| **A1（推荐先落）** | 仅 `call_session`（runtime） | 119 − 1（schema_migrations）− 9（既有 skip）− 1 = **108** | `tables==verified==108` | group_mentions 保留，PG 目标 `G05:109` 已存在，census 形状校验可过；产品认可迁移 @ 台账 |
| **A2（口径最干净）** | `call_session` + `group_mentions`（runtime + derived） | 119 − 1 − 9 − 2 = **107** | 数值仍 107，但**必须**同时断言 skipped 精确集合=11 项且理由非空 | 产品确认割接不迁历史 @（接受 `groups-server-report.md:170` 的不可回填口径）；PG 表 `G05:108-110` 保留供未来回填 |

> 说明：A2 的 107 与旧断言数字相同，但**语义完全不同**——旧 107 是"旧快照 117 − 1 − 9"的历史巧合；新 107 是"119 − 1 − 9 − 显式剔除 2"且清单被断言锁定。若只改数字不加清单断言，仍属"allowlist 糊"，不满足红线。

**A 方案风险**：

- A2 下割接后 PG 侧无历史 @ 提及收件箱（不可重建，`groups-server-report.md:170`），需产品/割接负责人书面确认并写入 runbook；`G05:108-110` 表保留，未来可从 skip 移除并同步计数升级为导入。
- Python `plan.py` 与 Rust `storage.rs`/`pg_schema_parity.rs` 清单需保持同步；用"清单内表仍存在于快照"的测试防过期豁免（范式 `pg_schema_parity.rs:142-153`）。
- A1 下 `group_mentions` 虽有 PG 表，但 CI 形状断言 SQL 未覆盖（§2.2d），建议补列/索引断言（非阻塞 census）。

### 4.2 方案 B：补齐 PG landing 后按真实导入数断言 109

**思路**：两张表都作为同名裸拷贝表保留，补齐 PG DDL/CI/校验，断言改为真实计划数 **109**（119 − 1 − 9 = 109）。

**需要做的事**：

1. `call_session` PG DDL：新增 `schema/proposals/G09/0002_call_session.sql`（或并入 `G05/0003`），8 列 + 2 索引对齐快照 `:34-41` 与 SQLite DDL `migrate.rs:511-524`（`id TEXT PK, conv_id, caller_id, callee_id, kind CHECK, state, created_at, ended_at`）。
2. CI DDL 序列：`ci/jobs/build/job.yml:353-366` 的 G02/G05/G03 循环后加 `call_session` 首次 + 重跑（幂等）；新增 `ci/jobs/build/pg_migration_asserts_call_session.sql`（参照 `pg_migration_asserts_content.sql` 的断言模式）。
3. `group_mentions` 目标已存在（`G05:108-110`），但需补 CI 形状断言（列/主键/索引）。
4. 断言更新：`pg_data_import_census.sh:23-24` → **109**；`pg_data_import_full_shape.sh:42` → **109**；`composition/data-import/tests/test_snapshot.py:72-73` → 119/764。
5. users 三列 PG 缺口（§3.3）在 B 下同样必须补：`identity_user`（`G02/0002:25-41`）加 `gender/region/phone`，`users` 视图（`:138-155`）加列并补插入触发器兜底。
6. 行数校验：通用 importer 同构拷贝（`composition/data-import/import_all.py`、`preflight.py:99` catalog 校验）；空快照全形状导入由 `pg_data_import_full_shape.sh:33-56` 跑 DELETE/COPY/回读/序列；真实数据用 `scripts/pg_rowcount_check.py`（只读逐表 count 交叉校验，文件头 docstring）与 `scripts/pg_reconcile.py`（资金三方对账，与这两表无关）。

**B 方案风险 / 不推荐理由**：

1. **语义错误（核心）**：`call_session` 是运行期信令状态，割接停写窗口拷贝 `ringing/accepted` 行到 PG，而 PG 侧没有通话应用仓库（`crates/persistence` 无 `call_session`；`domain/repo/call_signaling.rs` 虽走 `StorageConnection` 通用端口但无 PG DDL/parity 测试），导入后是休眠表；旧 SQLite 服务在窗口外继续写会造成陈旧/双写状态。运行期表的正确 PG 策略是"PG 侧从空开始 + 新呼叫写 PG"，而非 COPY。
2. **工作量大**：除 DDL/CI/断言外，若要让 PG 真正服务通话，需补 PG 仓储与 parity 测试（参照 `crates/ledger/tests/pg_ledger_parity.rs`、`crates/admin/tests/pg_commerce_parity.rs`），远超本次 CI 解锁。
3. **users 三列缺口**必须同步补，否则 `verified<109`。
4. `group_mentions` 历史不可完整重建（§2.2c），拷贝的是客户端补写的派生台账，迁移价值需产品确认。
5. 断言 109 必须在真实 PG 上由 `verified==109` 证明"数字是真的"，不能只改常量。

### 4.3 推荐

**采用方案 A，先落 A1 解锁 CI**：`call_session` 作为服务端运行期状态表显式剔除并新增清单断言；`group_mentions` 保留在导入计划（PG 目标已存在，由 census 形状校验把关），计划数 108。并行处理 users 三列 PG 视图缺口（§3.3）。若割接产品确认不迁移历史 @ 提及，再升级到 A2（剔除 `group_mentions`，断言 107 + 精确 skipped 集合）。**方案 B 仅在产品明确要求"割接即迁移通话信令行与 @ 台账"且 PG 应用仓库就绪时采用。**

### 4.4 方案 A 逐文件改动清单（file:line → 现在 → 改成什么）

> 行号基于 HEAD `263c0d5`；"约 +N/-M"为估算，实施时以实际 diff 为准。A1/A2 差异在第 1、3 项标注。

| # | 文件:行 | 现在 | 改成什么 | 估算 |
|---|---|---|---|---|
| 1 | `composition/data-import/wximport/plan.py:25-44`（`DEFAULT_SKIP`） | 9 张表的 `DEFAULT_SKIP` 字典（wallets/ledger/identity_session_token + 6 本机态） | 在 `:44` 后新增两个带理由的显式清单常量：`RUNTIME_STATE_TABLES = {"call_session": "...runtime 1v1 signaling state machine; no PG same-name landing; PG call history is separate G09 calls..."}` 与 `DERIVED_PROJECTION_TABLES = {"group_mentions": "...derived @-mention index written after message submit; not a plain row-copy source; PG landing retained in G05/0003..."}`；在 `build_plan` 的 `:121-122` `skip = dict(DEFAULT_SKIP); skip.update(mapping["skip"])` 处合并：**A1** 只合并 `RUNTIME_STATE_TABLES`；**A2** 合并两者。理由字符串必须非空（`load_mapping` 已有 reason 校验范式 `:57-59`）。 | +16/-0 |
| 2 | `composition/data-import/census.py:39-48`（payload） | `skipped` 已在 `:44` 序列化 `[{table,reason}]` | A1 可零改动复用 `payload["skipped"]`；若要区分 runtime/derived，在 `census_payload` 返回体增加 `"non_import_source": [{"table","kind","reason"}]`（kind 取自第 1 项常量分类），约 +6 行。 | +0~6 |
| 3 | `ci/jobs/build/pg_data_import_census.sh:23-25` | `assert payload["tables"] == 107` / `assert payload["verified"] == 107` / `assert payload["skipped"]` | **A1**：`:23-24` 改 `108`；**A2**：数值保留 `107` 但必须加精确清单断言。`:25` 强化为：`skipped = {s["table"]: s["reason"] for s in payload["skipped"]}`；`assert "call_session" in skipped and skipped["call_session"]`；A2 再加 `assert "group_mentions" in skipped`；`assert len(skipped) == 10`（A1：9 既有 + call_session）/ `== 11`（A2：再加 group_mentions）；`assert all(skipped.values())`。`:2-5` 头注释"110-table"改为"快照全库结构清单（当前 119 表）；计划数=快照−引擎账本−显式 skip，见断言"。 | +8/-3 |
| 4 | `ci/jobs/build/pg_data_import_full_shape.sh:42` | `IF (SELECT count(*) FROM import_table ...) <> 107 THEN RAISE EXCEPTION 'full-shape: expected 107 planned tables'` | 与 census 同一 `build_plan`，同步改为 **A1=108 / A2=107**（`import_table` 行数=计划表数）；`:3` 注释"110-table"更新；建议在异常信息里打印实际计数便于排障。 | +2/-1 |
| 5 | `composition/data-import/tests/test_snapshot.py:68-73` | `assertEqual(len(tables), 117)`、`assertEqual(sum(...columns), 742)`，注释"117 = 110 业务 + 账本 + 6 本机态" | 更新为 **119 表 / 764 列**（离线 `parse_snapshot` 实算，§1.3），注释改为当前算术：119 快照表（含 `schema_migrations`）；或改为从 `parse_snapshot` 动态断言并单独锁定关键表存在（`call_session/group_mentions/users.gender`），避免下次再加表又硬编码。 | +4/-3 |
| 6 | `composition/data-import/tests/test_plan.py`（新增测试） | 现有用例只覆盖合成 SQLite（`:13-93`） | 新增：①`call_session`（A1）在 `DEFAULT_SKIP`/合并后 skip 且 reason 非空；A2 另断言 `group_mentions`；②清单中每张表仍存在于真实 `schema_snapshot.txt`（防过期豁免，镜像 `pg_schema_parity.rs:142-153`）；③A1 下 `group_mentions` 不在 skip（保留导入）。约 +18 行。 | +18/-0 |
| 7 | `crates/platform/src/storage.rs:637-665` | `ENGINE_BOOKKEEPING_TABLES`（`:635`）、`DEVICE_LOCAL_TABLES`（`:653-660`）、`needs_pg_counterpart`（`:663-665`） | 新增 `pub const SERVER_RUNTIME_TABLES: &[&str] = &["call_session"];`（语义区别于设备本机态：服务端运行期信令状态）；`needs_pg_counterpart` 改为 `!ENGINE_BOOKKEEPING_TABLES.contains(&table) && !DEVICE_LOCAL_TABLES.contains(&table) && !SERVER_RUNTIME_TABLES.contains(&table)`。否则 PG profile 启动守卫 `require_objects`（`:707`）会因 `call_session` 缺表拒绝启动。`group_mentions` 有 PG 对象，**不**加入豁免。 | +8/-2 |
| 8 | `crates/platform/tests/pg_schema_parity.rs:16,109-117,142-153` | `use wxlike_platform::storage::{DEVICE_LOCAL_TABLES, ENGINE_BOOKKEEPING_TABLES};`；`sqlite_tables()` 过滤两类（`:114-115`）；豁免存在性测试遍历两类（`:144`） | `:16` import 增加 `SERVER_RUNTIME_TABLES`；`:114-115` 过滤链加入 `!SERVER_RUNTIME_TABLES.contains(...)`；`:144` 迭代集合加入 `SERVER_RUNTIME_TABLES`（保证豁免项仍在快照里，删表后忘删豁免会被抓）。 | +6/-2 |
| 9 | `ci/jobs/build/job.yml:435,437` + `ci/jobs/generated/ci.yml:337-340` | 步骤名"110 表全量导入 catalog 普查"/"110 表全量导入（空快照…）" | 仅文案更新为当前口径（如"全量导入 catalog 普查（计划数见脚本断言）"）；若改了 job.yml 步骤，需用 `ci/jobs/compose.py` 重新生成 `ci/jobs/generated/ci.yml`（`ci/jobs/tests/test_ci.py` 校验生成一致性）。 | +2/-2 |
| 10 | 文档/注释（建议） | `census.py:5`、`wximport/snapshot.py:5,113`、`pg_data_import_full_shape.sh:3`、`composition/data-import/build_representative_snapshot.py:4` 的"110-table/110 SQLite tables"；`ci/jobs/README.md:27`（"110 表形状普查…107 表逐表回读 verified"） | 统一改为"快照全库结构清单（当前 119 表）；导入计划数由 `build_plan` 与显式 skip 决定"，README 的 107 表描述同步为 A1=108/A2=107；在 `docs/ops/pg-cutover-runbook.md`（`known-gaps.json:32` 提及）记录 A1/A2 裁决与 `group_mentions` 产品决策。`ci/jobs/policy/known-gaps.json:32` 是 2026-12-04 历史证据，**不修改**。 | +8/-8 |

**A 方案实施后 CI 断言数字为什么是真的**：

- **A1 = 108**：`census.py:43` `tables=len(plan.tables)`、`:45` `verified=len(plan.tables)-len(failures)`；离线同一套代码复算计划数 109，再剔除 `call_session` 1 张 = 108（§1.3）。CI 中 `verified==108` 还要求 PG catalog 对 108 个目标 `apply_catalog` 全部通过（`group_mentions` 目标 `G05:109` 已在 CI DDL 序列 `job.yml:361`；**users 三列缺口须先按 §3.3 处理**，否则 users 失败会使 `verified<108`）。
- **A2 = 107**：119 − 1（`schema_migrations`，`snapshot.py:119-123`）− 9（`DEFAULT_SKIP`，`plan.py:25-44`）− 2（`call_session`+`group_mentions` 显式清单）= 107；`skipped` 精确集合=11 项被 shell 断言锁定，防止数字巧合或漏剔。
- 数字真实性的最终证据是 CI 实跑 `census.py` 输出 `census: tables=108 verified=108 failures=0`（`census.py:84-87`）；本地无 PG 无法替代这一步。

### 4.5 方案 B 逐文件改动清单（摘要，不推荐）

| 文件:行 | 改动 |
|---|---|
| 新增 `schema/proposals/G09/0002_call_session.sql` | 对齐快照 `:34-41` / `migrate.rs:511-524` 的 8 列 + `idx_call_session_callee/conv`，`IF NOT EXISTS` 可重入 |
| `ci/jobs/build/job.yml:353-366` | DDL 序列加入 call_session 首次+重跑；`:435-438` 步骤断言数改 109 |
| 新增 `ci/jobs/build/pg_migration_asserts_call_session.sql` | 参照 `pg_migration_asserts_content.sql` 做列/索引/约束断言；`group_mentions` 补 `G05:108-110` 的 CI 断言 |
| `ci/jobs/build/pg_data_import_census.sh:23-24` | `107 → 109` |
| `ci/jobs/build/pg_data_import_full_shape.sh:42` | `107 → 109` |
| `composition/data-import/tests/test_snapshot.py:72-73` | `117/742 → 119/764` |
| `schema/proposals/G02/0002_identity_pg_compat.sql:25-41,138-155,167+` | `identity_user` 与 `users` 视图补 `gender/region/phone` 及插入触发器兜底（否则 users 形状校验失败） |
| （语义完整所需）`crates/platform/src/domain/repo/call_signaling.rs` + PG 仓储/parity 测试 | 让 PG profile 真正服务通话信令；否则导入的 call_session 是休眠表 |
| 割接 runbook | 停写窗口拷贝策略、终态通话清理/PG 侧从空开始的取舍、`scripts/pg_rowcount_check.py` 行数校验 |

B 的 109 算式：119 − 1（schema_migrations）− 9（DEFAULT_SKIP）= 109，两张新表均作为同名裸拷贝保留；`verified==109` 必须由真实 PG catalog 校验通过证明。

---

## 5. 风险与未决事项

1. **`group_mentions` 产品决策未决**：A1（保留导入，108）vs A2（剔除，107）取决于割接是否迁移历史 @ 收件箱；技术证据显示历史不可完整重建（`groups-server-report.md:170,388-394`），建议割接负责人书面确认。
2. **users 三列 PG 缺口**（§3.3）：`gender/region/phone` 在 PG 侧零落地，A/B 都必须处理；`phone` 属敏感个人信息，补 PG 列时需同步评估加密/脱敏与 `identity_challenge.phone_e164`（`G02/identity.sql:84`）的关系，不在本次只读诊断范围内拍板。
3. **清单同步漂移**：Python `plan.py`、Rust `storage.rs`/`pg_schema_parity.rs` 三处豁免需保持一致（`storage.rs:650-652` 已声明契约）；用快照存在性测试兜底（§4.4 第 6、8 项）。
4. **CI 实跑未在本地复现**：本机无 psql/PG19，`verified` 终值与 `apply_catalog` 细节需在 CI 或本地 PG19 环境确认；本报告所有计数均由仓库内同一套离线代码复算，未编造 CI 日志。
5. **`pg_data_import_smoke.sh:239-240` 会串联重跑 census + full_shape**：改断言时两处脚本与 smoke 串联顺序需一起验证，避免 smoke 内二次调用仍红。
6. **`ci/jobs/generated/ci.yml` 是生成产物**：改 `job.yml` 后需经 `ci/jobs/compose.py` 再生并通过 `ci/jobs/tests/test_ci.py`。

---

## 6. 关键证据索引（file:line）

- 普查脚本：`ci/jobs/build/pg_data_import_census.sh:8`（DSN）、`:13-15`（census.py 调用）、`:23-25`（107/107/skipped 断言）
- 全形状导入：`ci/jobs/build/pg_data_import_full_shape.sh:3`（110 注释）、`:33-42`（导入 + 107 断言）
- 普查实现：`composition/data-import/census.py:22-49`（payload）、`:68-80`（快照建库+plan+PG catalog）、`:84-92`（输出/退出码）
- 计划过滤：`composition/data-import/wximport/plan.py:20-44`（DEFAULT_SKIP 9 张）、`:105-154`（build_plan）、`:121-122`（skip 合并）
- 快照建库：`composition/data-import/wximport/snapshot.py:1-9`（口径自述）、`:54-109`（解析校验）、`:112-163`（建空库+剔引擎账本）
- PG 形状校验：`composition/data-import/wximport/pg.py:187-233`（apply_catalog）、`:198-203`（源列缺失报错）、`:371-376`（psql 依赖）
- 快照生成器：`crates/platform/tests/schema_snapshot.rs:22-23,26-63,69-118`
- PG parity 守卫：`crates/platform/tests/pg_schema_parity.rs:16,109-117,131-138,142-153`
- 启动守卫：`crates/platform/src/storage.rs:635,650-665,707-708`
- call_session：`crates/platform/src/storage/migrate.rs:507-527`；`crates/platform/src/domain/call_signaling.rs:176-189,197-204,219-253`；`crates/platform/src/domain/repo/call_signaling.rs:34-53,81-93`；`crates/platform/src/call.rs:69-86`；PG 历史异表 `schema/proposals/G09/0001_calls.sql:4-20,36`；RTC 历史写入 `crates/rtc/src/call_store.rs:20-24,113-159`
- group_mentions：`crates/platform/src/storage/migrate.rs:488-505`；`crates/platform/src/domain/groups_admin.rs:369-376,402-440,442-458`；`crates/platform/src/domain/repo/groups_admin.rs:275-314`；`crates/platform/src/groups_admin.rs:346-386`；PG 落点 `schema/proposals/G05/0003_content_pg_compat.sql:108-110`；不可回填证据 `artifacts/agent-reports/groups-server-report.md:170,388-394`
- users 三列与 PG 视图缺口：`crates/platform/tests/schema_snapshot.txt:716-718`；`schema/proposals/G02/0002_identity_pg_compat.sql:25-41,138-155`
- CI 编排：`ci/jobs/build/job.yml:312-334`（PG service）、`:349-412`（DDL 序列）、`:435-440`（census/full_shape/smoke）；`ci/jobs/generated/ci.yml:337-340`
- 基线 107/107 历史证据：`ci/jobs/policy/known-gaps.json:32`（2026-12-04 代表快照 110 表 → 107/107 verified）
