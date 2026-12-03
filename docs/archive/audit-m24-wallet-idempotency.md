# M-24：转账强制幂等键

## 结论

`POST /api/wallet/transfer` 现在没有合法 `Idempotency-Key` 就返回 400，不再先扣款再考虑幂等；Tauri 桥的 `wallet.transfer` 也在发请求前拒绝缺键调用，避免“超时重试 = 第二笔”的默认路径。

## 根因

- 服务端 `crates/platform/src/wallet.rs::transfer` 用 `idem_key(&headers)` 得到 `Option<String>`，`None` 时 `replay_or_proceed` 直接放行；同一笔请求重试两次就是两条账本流水。
- 桥 `ui/src-tauri/src/core_bridge/wallet.inc::act_wallet_transfer` 把 `req.idempotency_key` 原样透传，缺省就是 `None`。
- 原测试 `ui/src-tauri/tests/bridge_wallet_auth.rs` 甚至把“两次无键转账产生两次 debit”写成预期。

## 修复

服务端：

```rust
let key = idem_key(&headers).ok_or_else(|| ApiError::new(
    StatusCode::BAD_REQUEST,
    "wallet transfer requires an Idempotency-Key header",
))?;
```

之后 `replay_or_proceed(..., Some(key.as_str()), ...)`、`store_idem(..., Some(key), ...)` 均使用这个必有的键；同键同参重放、同键异参 409 的既有逻辑不变。

桥：

```rust
let key = req.idempotency_key.as_deref()
    .filter(|key| !key.trim().is_empty())
    .ok_or_else(|| BridgeError::Validation("wallet.transfer 需要 idempotency_key".into()))?;
```

## 测试

- `crates/platform/tests/wallet.rs`：
  - 新增 `transfer_without_idempotency_key_is_rejected_before_moving_money`：无键 400，余额不动。
  - `idempotency_key_replays_one_transfer_and_rejects_param_drift` 的“无键”段由“成功扣第二笔”改为 400 且余额保持一次扣款。
  - 测试辅助 `common::req` 对 `POST /api/wallet/transfer` 自动补唯一键，避免每个正常用例都手写头；需要断言缺键的用例改用 `req_without_idem`。
- `ui/src-tauri/tests/bridge_wallet_auth.rs`：无键调用改断言 `validation`，余额和流水数不增加。

本机结果：

```
cargo test -p wxlike-platform --test wallet --locked
test result: ok. 23 passed; 0 failed
```

`ui/src-tauri` 是独立 crate，当前 Linux 环境缺 GTK3 开发包，无法本地编译该测试；CI 的 `desktop` job 仍会构建并运行它。首轮 CI 因此抓到 3 处旧断言：未登录转账在缺键时先报 VALIDATION、缺字段用例没带键。桥已把 `require_session` 提到缺键检查之前（未登录仍是 UNAUTHENTICATED），缺字段用例改用 `call_with(..., Some("lying-key"))`。

## 残余风险

- 幂等键的“稳定”最终取决于调用方：同一个用户操作的重试必须复用同一把键。当前桥只做到“没有键就拒绝”，不会替调用方编键；新桌面钱包 UI 接线时必须持久化这把键直到拿到确定结果。
- 键的存储/过期沿用 wallet_idem 表既有策略，未在本条内改动。
