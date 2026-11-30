# M-46：令牌结构体的 Debug 输出脱敏

## 结论

`SessionGrant` 与 `Rotated` 不再 `derive(Debug)`，改为手写 `Debug`：`sid/user_id/device_id/audience/expires_at` 等非敏感字段照常显示，`access_token` / `refresh_token` 一律输出 `<redacted>`。

## 根因

```rust
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionGrant { pub access_token: String, pub refresh_token: String, ... }

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rotated { pub refresh_token: String, ... }
```

任何 `tracing::debug!(?grant)`、`format!("{grant:?}")` 或错误上下文都会把明文令牌带进日志。

## 修复

- `crates/features/identity/src/session.rs`：去掉 `Debug` derive，手写 `impl fmt::Debug`，两个 token 字段固定 `<redacted>`。
- `crates/features/identity/src/refresh.rs`：同上，对 `Rotated.refresh_token` 脱敏。
- 单测：
  - `session.rs::tests::debug_output_redacts_tokens`
  - `refresh.rs::tests::rotated_debug_output_redacts_refresh_token`

  两条都断言输出含 `sid`、不含真实 token 值、含 `<redacted>`。

## 证据

```
$ cargo test -p wxlike-identity --lib --locked
test result: ok. 95 passed; 0 failed; ...
```

全仓 grep 未发现对这两个结构体的 `tracing`/`format!` 日志调用；脱敏是防御性兜底。

## 残余风险

- `PartialEq/Eq` 仍保留，测试或业务比较仍会触碰明文；这是功能需要，不是日志面。
- 其他 crate 的 token 类型未在本条内逐个审计，后续可加一条“敏感类型禁止 derive Debug”的静态检查。

## 供应链登记

`SessionGrant` / `Rotated` 是 adapted 文件；改完后 `sourceaudit provenance check`
因 `local_sha256` 不符报 2 条 CRITICAL（M-46 的 CI 首次运行即被拦下）。
`third_party/reviews/registry.json` 已把这 2 个文件的 `local_sha256` 更新为
committed blob 的 SHA-256，并记录 `updated_at=2026-11-30`；本地
`python3 -m sourceaudit provenance check --root .` → `PASS fail=0 ... pass=78`。
