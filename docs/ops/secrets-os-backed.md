# 桌面 OS 钥匙串真实后端与 runner 证据（2026-12-26）

本文记录 `SECRETS-OS-BACKED` 的桌面 legs（macOS Keychain / Windows Credential Manager）如何从「隐性 mock」修为真实平台后端，以及在 GitHub 托管 runner 上跑出的真实往返证据。移动端 legs 仍未收口，见文末。

## 1. 发现的生产缺陷

`crates/client-native/Cargo.toml` 之前声明 `keyring = "3"` 且关闭了 default features（为了不引入 Linux 的同步 dbus 依赖），但没有显式打开平台后端。`keyring` 3 在没有任何平台 feature 时会退化为**内存 mock credential store**：写入返回成功，但新建 `Entry` 后读不回，桌面实际一直走 AEAD `secrets-file.json` 回退，而不是系统钥匙串。

2026-12-27 安全更新：keyring 3 的 `async-secret-service` 链锁 `zbus 4.4.0`，命中新公告
`RUSTSEC-2026-0724`（未知 D-Bus header 可让连接停止读取，修复版本 `zbus >= 6.9.0`），
且 `keyring 4` 兼容层固定依赖 `zbus 5.19.0` 同样未修复。因此不再依赖 `keyring` 兼容层，
改为直接接 `keyring-core 1` + 各平台 store（`crates/client-native/Cargo.toml`）：

```toml
[target.'cfg(target_os = "linux")'.dependencies]
keyring-core = "1"
zbus-secret-service-keyring-store = { version = "2", features = ["crypto-rust"] }

[target.'cfg(target_os = "macos")'.dependencies]
keyring-core = "1"
apple-native-keyring-store = { version = "1", features = ["keychain"] }

[target.'cfg(target_os = "windows")'.dependencies]
keyring-core = "1"
windows-native-keyring-store = "1"
```

- macOS → `apple-native-keyring-store`（Keychain）
- Windows → `windows-native-keyring-store`（Credential Manager）
- Linux → `zbus-secret-service-keyring-store 2` → `secret-service 6.0.0` / `zbus 6.9.0`（纯 Rust Secret Service，不依赖 `libdbus-1-dev`；无 Secret Service 的环境仍快速跳过并回退 AEAD 加密文件）
- `crates/client-native/src/secrets/os.rs` 内 `keyring` 适配层在首次 `Entry::new` 时通过 `OnceLock` 显式调用各平台 `Store::new()` 并 `set_default_store`，初始化失败返回 `NoDefaultStore`，不会静默退化为内存 mock。
- 桌面独立工程 `ui/src-tauri` 同步移除 `tauri-plugin-notification 2.x`（其 Linux 目标固定 `zbus 5.19.0`，无修复版）：`platform.notification.permission/request` 保持桌面恒为 `granted`（与插件桌面实现一致），`platform.notification.show` 改为 `wxlike-desktop-core` 直接调用 `notify-rust 4.19`（解析到 `zbus 6.9.0`），`capabilities/default.json` 移除 `notification:default`。
- 移动端未启用 keyring：Android/iOS 原生壳自行保存会话凭据，未接入 Rust `Secrets` 端口（见第 4 节）。

同时 `crates/client-native/src/secrets/os.rs` 的 `write_durable` 已区分「回读不一致」与「回读失败」并返回真实错误，不再把 keyring 写入失败静默当成成功。

### 锁链防护（2026-12-26 二次修复）

macOS 默认 keychain 在无 UI 会话/未解锁时，Security framework 的 `SecItem*` 调用不会立即返回错误，而是**阻塞等待解锁**：CI `test (macos-latest, shard 0)` 的 `secrets_injection::default_open_never_writes_plaintext_secrets_tsv` 因此挂起超过 60 秒并拖到 job 45 分钟超时。

修复：`RealKeyring` 的 read/write_durable/delete 以及 `probe_keyring_os_backed` 统一经 `run_keyring_op` 在独立线程执行，**3 秒超时**即返回「钥匙串不可用/超时」，由 `OsSecrets` 降级到 AEAD 加密文件（不写明文、不阻塞启动/测试）。超时线程被分离，不会卡住调用方。单测 `keyring_timeout_wrapper_falls_back_without_blocking` / `keyring_timeout_wrapper_returns_quick_value` 覆盖超时与快速返回两条路径。

## 2. 真实 runner 测试

测试：`crates/client-native/src/secrets/os.rs::tests::real_os_keyring_roundtrip_persists_and_deletes`（`#[ignore]`，只在有真实桌面钥匙串的 runner 显式运行）。

断言内容：

1. `OsSecrets::write` 返回 `SecretsBackend::OsKeychain`（不是加密文件回退）；
2. `read` 立即返回 `SecretRead::OsFound`；
3. 数据目录中不得生成 `secrets-file.json` 或明文 `secrets.tsv`；
4. 用全新 `OsSecrets::new(service, None)` / 全新 keyring `Entry`（不共享内存态）仍能读回同一值，证明落在真实持久层；
5. `erase` 成功删除 keyring 条目，随后读取为 `OsMissing`。

CI 接线（由 `ci/jobs/build/job.yml` 生成到 `.github/workflows/ci.yml`）：

- macOS：先创建并解锁专用临时 keychain（`$RUNNER_TEMP/wxlike-os-keyring.keychain-db`），设为默认 keychain；
- Windows：直接使用 runner 的 Credential Manager；
- 两个 runner 都执行：

  ```bash
  cargo test -p wxlike-client-native --lib --locked real_os_keyring_roundtrip -- --ignored --nocapture
  ```

- Linux native job 明确跳过该步骤（托管 Ubuntu runner 无桌面 Secret Service）。

## 3. Runner 证据

GitHub Actions run `51948407734`（head `51980edb`，`arch/converge-ffi-storage`）：

| Job | Step | 结果 |
|---|---|---|
| `native (windows-latest)` | `OS keyring real runner evidence (macOS Keychain / Windows Credential Manager)` | success |
| `native (macos-latest)` | `Prepare unlocked macOS keychain for OS keyring evidence` | success |
| `native (macos-latest)` | `OS keyring real runner evidence (macOS Keychain / Windows Credential Manager)` | success |
| `native (ubuntu-latest)` | build only（keyring 步骤按设计跳过） | success |

同一 run 中 `desktop`、`audit-python`、`audit-rust`、`mobile-android` 均通过；本次 run 尾部另有无关的 clippy / Windows 回退断言 / 并发 flake 修复，随后新 run 复核。

## 4. 仍未收口（gap 保持 open）

- `secrets_os_backed` 是桌面 `core_bridge` 的运行时探针（`platform/part1.rs` 起后台线程探测并回填 `CoreState`），不是硬编码；桌面已在真实 macOS/Windows runner 证明 OS 后端成立。
- **Android Keystore / iOS Keychain 未接入 Rust `Secrets` 端口**：`apps/mobile-android` 的 `EncryptedSessionStore` + `AndroidKeyStoreSessionCrypto`（AES-256-GCM，主密钥在 AndroidKeyStore 不可导出）与 `apps/mobile-ios` 的 `KeychainStore` 都在各自原生壳里保存 token，Rust FFI 客户端并未持有 `Secrets` 注入。旧注释里提到的 `SecretsCallback` 已在 2026-12-25 删除，本仓库当前不存在该接口。
- **2026-12-27 iOS 壳会话凭据补齐**：`apps/mobile-ios/WxlikeMobile/Support/KeychainStore.swift` 新增 `SessionCredential`（access/refresh/expiresAtMs）单条 JSON 密文存取，使用 `kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`，不写 UserDefaults/SQLite、不打印 token；`WxlikeClientGateway` 暴露 `sessionToken/sessionRefreshToken/sessionExpiresAt/setSessionCredentials/refreshSession/clearToken` 薄封装；`AppState` 登录后经 `persistCurrentSession` 写入 Keychain，冷启动经 `restoreSessionIfNeeded` 调 FFI `set_session_credentials` 注入三槽，access 已过期时调 FFI `refresh_session` 续期并回写新凭证，退出登录清 Keychain 条目与内核内存 token；保存/恢复/续期失败写入 `sessionPersistenceError` 并在连接页如实展示。网关业务的统一入口 `runAuthorized` 对等 Android `SessionRequestRetry`：业务调用首次抛 `WxlikeError.unauthorized` 时调 FFI `refresh_session()`（Rust `refresh_kernel` 单飞/轮换），续期成功把轮换后的凭证覆盖写回 Keychain 并用新 token 重试原调用恰好一次；网络/5xx 瞬时失败抛 `Network` 临时不可用并保留 Keychain 凭证，`logout_required` 清 Keychain 后上抛 401 不循环刷新。静态守卫 `verify_swift_static.py`、`verify_actions.py`（要求网关含会话凭据/续期接线）通过；此改动只改善壳侧持久化，不等于接入 Rust `Secrets` 端口，也没有真机/Xcode 编译证据。
- 当前没有 Android Keystore/iOS Keychain 真机或 runner 证据；移动端支持仍按 `mobile-support.json` 标记为 unsupported（见 `MOBILE-DEVICE-EVIDENCE` / `MOBILE-NATIVE-SHELLS`）。
- 因此 `SECRETS-OS-BACKED` 保持 `open`：桌面 legs 已有真实 runner 证据；移动端已有 Android Keystore 与 iOS Keychain 的壳侧会话持久化，但仍需把 Keystore/Keychain 接入 Rust `Secrets` seam 并跑出 runner/真机证据。
