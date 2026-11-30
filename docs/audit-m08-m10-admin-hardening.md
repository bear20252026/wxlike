# M-08 / M-10：补账分录可删、后台页面可被 frame

审计基线 `60895e18`；本条对应 `AUDIT-60895e18.md` 的 M-08 与 M-10 两条 Medium。
两条都在 `crates/admin`，共享一次迁移版本升级，所以合成一批交付。

## M-08：`g14_journal` 可以整行 DELETE

### 根因

`crates/admin/migrations/0001_g14_ops.sql` 给 `g14_journal` 只建了
`g14_journal_no_update`（BEFORE UPDATE → `RAISE(ABORT,'g14_journal is append-only')`）。
`DELETE` 没有任何拦阻：一次 `DELETE FROM g14_journal` 就能把补账分录抹掉，
而 `g14_audit` 的哈希链不会因此变红——链只保证自己的行不被改，
不保证业务分录还在。`store.rs` 的模块文档与
`audit_and_journal_are_append_only_at_the_database_level` 测试也只覆盖了 UPDATE，
所以这个缺口既没被文档承认，也没被测试钉住。

### 修复

新增迁移 `0003_journal_no_delete.sql`，与 `0001` 同一个模式（数据库自己拦，不靠应用层自觉）：

```sql
CREATE TRIGGER IF NOT EXISTS g14_journal_no_delete
BEFORE DELETE ON g14_journal
BEGIN
    SELECT RAISE(ABORT, 'g14_journal is append-only');
END;

PRAGMA user_version = 3;
```

配套 `0003_journal_no_delete.down.sql`（只摘触发器，`PRAGMA user_version = 2`，不动 0001/0002 的对象与数据）。

`crates/admin/src/store.rs`：

- `SCHEMA_VERSION` 2 → 3；
- 新增 `UP_SQL_V3` / `DOWN_SQL_V3`（`include_str!`），`MIGRATIONS` 追加 `(3, UP_SQL_V3)`；
- `rollback_all()` 按反序多执行一条 `DOWN_SQL_V3`。

既有库（`user_version = 2`）启动时只跑 0003，不需要重建；
比 3 更新的库仍按原逻辑拒绝启动（`found > SCHEMA_VERSION`），这条拒绝路径没有放宽。

### 测试

`crates/admin/src/store.rs::audit_and_journal_are_append_only_at_the_database_level`
的直连 SQL 清单从 3 条扩到 4 条，新增：

```sql
DELETE FROM g14_journal
```

断言仍是"数据库自己报错且消息含 `append-only`"。这条测试在修复前会红（DELETE 成功），
修复后绿；`audit` 与 `journal` 的 UPDATE / DELETE 四种写法现在被同一条用例覆盖。

`rollback_then_migrate_again`（既有）会遍历 `MIGRATIONS` 重放，因此也顺带验证了
0003 在回滚后的空库上能重跑。

新增 `an_existing_v2_database_gains_the_no_delete_trigger`：文件库先建到 v3，
再把 `g14_journal_no_delete` 摘掉、`user_version` 降回 2 模拟老库；重新 `open` 后
断言版本变 3、既有分录还在、`DELETE` 被 `append-only` 拦下。这条钉住"升级只补触发器、
不重建表、不丢数据"，也钉住 `prepare()` 的按版本差量执行。

### 影响面

- 迁移只在 adminx 自己的库上执行；平台库不受影响（平台侧版本化在 M-01，独立实现）。
- 触发器是 `BEFORE DELETE` + `RAISE(ABORT)`：应用层任何 `DELETE FROM g14_journal`
  都会收到 SQLite 错误，不会静默变成 0 行。
- 没有数据迁移，没有回填，没有停机窗口需求。

## M-10：后台 SPA 无 CSP、可被任意站点 frame

### 根因

`crates/admin/src/http.rs::page` 只设 `Content-Type: text/html; charset=utf-8`。
`web.rs` 的模板是一个内联脚本 + 内联样式的单页应用，会话令牌存在 `sessionStorage`，
页面没有任何 CSP / `X-Frame-Options`。后果有两个：

1. 任意站点可以把后台放进 iframe 做点击劫持（用户已登录时，一次点击就能触发写操作）；
2. 页面里一旦出现注入点（现在没有），没有 CSP 作为第二道边界。

### 修复

`http.rs` 新增 `security_headers` 中间件，作为 router 的一层（在 `auth::gate` 内层，
所以拒绝响应也带这些头），对每个响应写入：

| 头 | 值 |
| --- | --- |
| `Content-Security-Policy` | `default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'` |
| `X-Frame-Options` | `DENY` |
| `X-Content-Type-Options` | `nosniff` |
| `Referrer-Policy` | `no-referrer` |

**为什么允许 `'unsafe-inline'`**：SPA 是单文件内联脚本/样式（`web.rs`），
改成外部资源需要拆构建产物，超出本条 Medium 的范围。折衷后的边界仍然有效：
`default-src 'none'` 关掉一切未列出的资源类型，`connect-src 'self'` 禁止外连，
`form-action 'none'` 禁止表单外发，`frame-ancestors 'none'` 关掉 framing。
这条限制写进文档，避免后来者误以为"有 CSP 就等于没有内联脚本风险"。

### 测试

`crates/admin/tests/d1_read_only.rs::page_is_served_with_the_right_type_and_no_data_leak`
（既有，`oneshot(GET "/")`）在读完 `Content-Type` 后追加断言：

- CSP 存在，且包含 `default-src 'none'`、`frame-ancestors 'none'`、`connect-src 'self'`；
- `X-Frame-Options: DENY`；
- `X-Content-Type-Options: nosniff`。

断言在 `resp.into_body()` 之前取头，不改动原有的"页面不含令牌/口令"检查。

## 验证

- `cargo test -p wxlike-admin --lib --locked`：**147 passed / 0 failed**。
  其中 M-08 直接相关两条：`audit_and_journal_are_append_only_at_the_database_level`
  （四条直连 SQL，含 `DELETE FROM g14_journal`）与
  `an_existing_v2_database_gains_the_no_delete_trigger`（v2 老库只跑 0003 升级，
  既有分录保留、DELETE 被拦）。
- `cargo test -p wxlike-admin --test d1_read_only page_is_served -- --nocapture`：
  **1 passed**（真实 router + `oneshot(GET "/")`，CSP / XFO / nosniff 三条断言在本机跑过，
  构建耗时 11m18s 属于这台机器链接慢，不是测试本身）。
- `cargo clippy -p wxlike-admin --all-targets --locked -- -D warnings`：通过（仅剩既有的 workspace manifest 提示：`x25519-dalek` 未被直接引用，与本次改动无关）。
- `cargo fmt --all -- --check`：通过。
- `python3 scripts/count_unwraps.py --fail-on-increase --details`：70 → 70（无新增）。
- `python3 scripts/platform_surface_audit.py --max-pub 0 --check-facades`：Platform 281 / pub=0（未动 platform）。
- `PYTHONPATH=tools/source-audit python3 -m sourceaudit authz check --root .`：252 routes / 252 matrix rows（未新增路由，中间件不是路由）。
- `python3 scripts/adr28_async_db_guard.py`：311 个生产文件 / 0 违规（中间件不碰 DB，`security_headers` 只在响应上写头）。

## 已知边界

- `'unsafe-inline'` 是当前 SPA 形态的硬约束；要收紧需把 `web.rs` 的内联脚本拆成静态资源并改用 nonce/hash，属于独立改造。
- 中间件给 API 的 JSON 响应也加了同一组头：对 JSON 无副作用，目的是让将来新增的页面默认被覆盖，而不是每加一个页面记得加一层。
- M-09（audit failure counter 重启归零）不在本批，仍在待办。
