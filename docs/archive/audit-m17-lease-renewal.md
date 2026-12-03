# M-17：跨 tab 租约续约不验证所有权

审计基线 `60895e18`；对应 `AUDIT-60895e18.md` 的 M-17（Medium）。

## 根因

`crates/client-web/src/platform.rs` 的租约是 `localStorage` 上的
`{tab_id}|{expires_at_ms}`，有效期 15 秒。抢锁（`acquire_instance_lock`）做了
"读—写—读回确认"，但**续约（`renew_lease`）直接 `write_lease`**：

```rust
// 旧实现
write_lease(&storage, tab_id).is_ok()
```

于是出现这种情况：tab A 的页面被挂起，租约过期，tab B 抢到并开始跑核心；
A 恢复后第一次心跳不检查归属就把键改回自己，B 下一轮发现"租约不是自己的"
而退出，A 又因为过期/竞态被 C 抢走——两个 tab 轮流写，15 秒过期机制失效。

另外 `apps/desktop-web/src/shell/adapters/wasm-core.ts` 里没有任何续约胶水：
`renew_lease` 在 Rust 侧存在，但页面从来没调过，租约必然在 15 秒后过期。

## 修复

### 续约 CAS（Rust）

`renew_lease` 改为调用新的 `renew_lease(storage, tab_id)`：

1. 读当前租约；持有者不是自己且 `expires > now` → `Ok(false)`（**不写**）；
2. 否则写入自己的租约；
3. 读回确认持有者是自己，才算续上。

返回 `false` 的语义不变（调用方据此降级为只读），但不再可能覆盖别人的有效租约。
释放路径 `LeaseRelease::release` 本来就只删自己的键，无需改动。

### 心跳胶水（TypeScript）

`createWasmCore` 在 `WxlikeCore.new` 之后装一个 5 秒的 `setInterval`：

- 调用 `instance.renew_lease()`；
- 返回 `false` → `clearInterval`（租约已被接手，不无限重试）；
- 抛异常 → 忽略，下一轮再试（一次异常不等于失去租约）；
- `pagehide` 时清理定时器。

`LEASE_RENEW_MS = 5_000` 与 Rust 的 `LEASE_RENEW_MS` 对齐（15 秒有效期，
留两次重试）。`renew_lease` 在 `WasmCoreInstance` 上是**可选**方法：旧 wasm
产物没有它就不装心跳，不会因为版本不匹配直接崩。

## 测试

- `crates/client-web/tests/browser.rs::renewing_a_lease_owned_by_another_tab_is_refused`
  （wasm-browser，CI 的 `wasm-browser` job 跑）：
  1. 本 tab 抢到租约后续约成功；
  2. 伪造成另一个 tab 在有效期内持有 → `renew_lease() == false`，且
     `localStorage` 里的键**逐字未变**（没覆盖对方）；
  3. 对方过期 → 本 tab 可以接手，续约后持有者变成 `tab-` 前缀。
- `apps/desktop-web/src/shell/adapters/wasm-core.test.ts`（vitest，2 条）：
  - 5 秒调用一次；返回 `false` 后停止，再推进 30 秒也不再调用；
  - 旧产物（没有 `renew_lease`）不装任何定时器。
  本机 `npx vitest run`：**24 个文件 / 273 条全部通过**。

## 残余风险

- `localStorage` 租约本来就不是强互斥（模块头已写明）。浏览器会节流后台 tab
  的定时器（可能到分钟级），所以"隐藏但仍在跑"的 tab 可能错过续约窗口；
  它恢复后第一次续约会拿到 `false` 并停止心跳，但在恢复前的一小段时间里
  仍可能与新 tab 双活。核心侧的幂等键与游标 CAS 是第二道闸。
- 心跳只覆盖 `createWasmCore` 这一条装配路径；测试替身或其它宿主若绕过
  适配器，需要自己按 `LEASE_RENEW_MS` 调 `renew_lease`。
- 强一致的单实例语义要靠 Web Locks（`navigator.locks`）或 BroadcastChannel
  选主，属于独立改造，不在本条范围。
