# M-16：IndexedDB 持久性 / 原子性不足

审计基线 `60895e18`；对应 `AUDIT-60895e18.md` 的 M-16（Medium）。

## 根因

`crates/client-web/src/idb.rs` 的每个操作都**各开一个事务**，并且只 `await`
到 `IdbRequest.success` 就返回：

- `put` / `delete` 在 request success 后返回，但 IndexedDB 的持久化在
  **transaction complete** 才成立；浏览器崩溃/被杀时可能丢最后一批写。
- 没有观察 `abort`：事务被配额或内部错误中止时，调用方仍拿到 `Ok(())`。
- `append_event` 是 `get` → `put` 两个事务：两个 tab 同时收到同一条事件，
  都能读到"不存在"，都返回 `true`，后写覆盖先写。
- `put_cursor` 是"读当前游标 → 检查 → 写"三个事务：检查与写入之间可被插队，
  旧游标能覆盖新游标（事件重复交付）。
- `defer_outbox` 的读—改—写同样跨事务，两个 tab 会互相覆盖 `attempts`。
- `purge` 对 `kv`、`events` 各开一个事务：中途失败留下半清状态。
- `prune_events` 依赖"await 续体仍在同一事务的微任务里"这一隐式约定
  （审计原文：microtask 内 transaction 活跃），跨任务就删不动。

## 修复

### 统一的 `Tx`：请求 + `oncomplete` 一起等

新增 `Tx`（`idb.rs`）：

- `Tx::new(db, stores, mode)` 用
  `transaction_with_str_sequence_and_mode` 一次打开**多个 store**；
- 创建后立刻把 `oncomplete` / `onabort` 包成 promise（`transaction_promise`）；
- `request()` 等单个请求；`commit()` 等事务真正完成；
- abort 时优先取 `transaction.error` 交给 `policy::classify`（配额仍映射
  `QuotaExceeded`），拿不到才用通用错误。

所有写方法在返回前都 `commit().await`：**返回 `Ok` 即已持久化**。

### 需要原子性的路径改成单事务

| 操作 | 事务内完成 |
| --- | --- |
| `put_outbox` / `mark_outbox_done` | put/delete + complete |
| `defer_outbox` | get → 改 attempts/next_retry → put + complete |
| `append_event` | get（判重）→ put → prune（索引读 + 批量删）+ complete |
| `put_cursor` | get → `check_cursor_advance` → put + complete |
| `purge` | 同一 readwrite 事务里 clear `kv` 与 `events` + complete |
| `prune_events` | 变成 `prune_within(&Tx, &IdbObjectStore)`，只在 `append_event` 的事务里跑 |

`get` / `all` / `cursor` / `get_cache` 这些只读路径也等 complete，避免读到
"请求成功但事务还没结束"的中间态（并让 abort 能被看见）。

## 测试

- `crates/client-web/tests/browser.rs::concurrent_appends_of_one_event_have_exactly_one_winner`
  （wasm-browser）：两个 `IdbStore` 连接（= 两个 tab 的等价物）同时
  `append_event` 同一条事件，断言结果恰为 `[false, true]`、库里只有一行。
  旧实现会得到 `[true, true]`。
- 既有浏览器用例继续覆盖持久性/游标：
  - `idb_survives_a_reopen_which_is_what_refresh_replay_needs`：写后重开连接
    仍能读到；
  - `idb_is_idempotent_on_event_id_and_cursor_never_rewinds`：重复事件返回
    false、游标回退报 `Corrupt`；
  - `idb_cursors_and_replay_are_per_conversation`。
- 本机 `cargo check -p wxlike-client-web --target wasm32-unknown-unknown
  --tests` 通过；浏览器测试需要匹配版本的 ChromeDriver，本机自带
  ChromeDriver 158 / Chromium 146 不匹配，实跑由 CI 的 `wasm-browser` job
  完成（`wasm-pack test --headless --chrome`）。

## 残余风险

- 事务完成只保证"浏览器认为已提交"。操作系统掉电时仍可能丢最后若干毫秒
  （IndexedDB 的 durability 提示未强制 `strict`）；这是浏览器存储的边界，
  真正的账在服务端，事件可按游标重放。
- 跨 tab 的串行化依赖 IndexedDB 对同一 store 的 readwrite 事务排队；这不是
  跨进程强一致，但足以消除"读—改—写"竞态。
- 没有做"进程被杀"的自动化测试（需要浏览器级故障注入）；本次用
  "事务完成才返回 + 并发写"覆盖了可测的部分。
- `prune_within` 在 append 的同一事务里删除旧事件：大量删除会让单次 append
  的事务变长，但上限是 500 条事件，最坏一次删 1 条（每次 append 只多 1 条），
  不会出现长事务。
