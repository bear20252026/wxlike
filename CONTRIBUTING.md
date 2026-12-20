# 贡献指南（CONTRIBUTING）

提交 PR 前请先读 issue #671（Phase 0 架构地基）与 #668（双轨架构 RFC 总纲）。

## Phase 0 双轨冻结规则（#671，Reviewer 强制人工审查）

在媒体平面 / PG 双后端 / client-core 动作面正式收敛前，以下三条为**冻结红线**。
它们由 Reviewer 按 #657「反 Goodhart 四问」**人工审查**，**不引入脆弱的正则门禁**
（正则无法理解语义，容易被绕过或误伤）：

1. **禁新增 `pg_sql` / `pg_upsert` 调用点。**
   新的 PostgreSQL 访问一律走既有仓储端口、迁移与 `crates/platform` 的 PG 实现，
   不得在业务代码里新铺裸 `pg_sql` / `pg_upsert` 调用面；需要新查询时先在既有
   仓储/端口上扩展并补测试。

2. **禁在 `migrations/` 目录之外新增内联 `CREATE TABLE`。**
   所有建表/改表 DDL 必须落在 `migrations/`（含编号、幂等与回滚说明）；
   测试夹具的临时建表应使用内存库、独立 schema 或 `TEMPLATE template0` 隔离
   （见 `docs/postgres-test-isolation.md`），不得把生产 DDL 内联进 Rust/脚本。

3. **禁向 `ui/src-tauri` 堆业务逻辑；新动作面向 `client-core`。**
   `ui/src-tauri`（Tauri 壳 / core_bridge）只做薄转发、序列化与宿主能力适配；
   新的业务动作、状态机与持久化逻辑放在 `crates/client-core`（及既有 domain crate），
   壳层通过动作分发调用，不得在 `.inc` / 命令处理里内联业务规则。

### Reviewer 四问（#657，人工）

- 这条改动是否**真的需要**新增调用点 / DDL / 壳层逻辑，还是可以复用既有路径？
- 是否带了**补偿测试**（新行为有负向/边界用例；删除旧断言时有等价覆盖）？
- 是否靠**清空护栏、放宽基线、加 `#[allow]` / `#[ignore]` / `continue-on-error`** 过关？
- 是否按**内聚**拆分提交，而不是为凑指标/行数硬拆或混装无关改动？

冻结期内确需突破某条红线，须在 PR 描述写明跨范围理由与后续收敛 issue，由维护者显式
批准，不得静默绕过。

## 提交与验证

- 本地提交即可，不 push；提交按内聚拆分（建议 1–3 个 commit），工作树保持干净。
- 改动后至少跑：`python3 scripts/dep_graph_guard.py`、
  `python3 scripts/quality-gate.py --diff --slack 5`、受影响的
  `python3 -m unittest`、`python3 ci/jobs/compose.py --check --check-live`、
  `git diff --check`。Rust 改动由 CI 编译与 `cargo test` 验证；本机无 cargo 编译条件时
  在回报中注明，不得伪造编译结果。
- 不新增 `#[allow]` / `#[ignore]` / `continue-on-error`，不放宽既有测试断言，
  不新增 `.ok()` / `unwrap_or_default()` 吞错。
