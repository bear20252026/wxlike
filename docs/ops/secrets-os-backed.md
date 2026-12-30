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
- 移动端已加入 Rust `Secrets` 端口桥接（B3，见第 5 节）：Rust FFI 导出 `SecretStore` 回调接口与 `new_wxlike_client_with_secrets`，会话状态机自动持久化/恢复/登出清理；Android 壳用 `AndroidKeystoreSecretStore`（AndroidKeyStore AES-GCM + 私有 SharedPreferences `commit()`），iOS 壳用 `KeychainSecretStore`（Keychain generic password）。桥接代码尚未完成 Kotlin/Swift 编译与 runner/真机证据，见第 4 节。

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
- **Android Keystore / iOS Keychain 已接入 Rust `Secrets` seam，但尚无 runner/真机证据**：Rust FFI 新增 `crates/ffi/src/secrets.rs`（UniFFI `SecretStore` callback → `client_core::ports::Secrets` 适配）与 `new_wxlike_client_with_secrets`；`crates/ffi/src/client/session_secrets.rs` 让会话状态机在登录/恢复/轮换后自动持久化 `session.credentials.v1`、登出/拒绝恢复时删除，并暴露 `restore_session()` / `session_persistence_error()`。Android 新 `AndroidKeystoreSecretStore`（AndroidKeyStore AES-GCM + 私有 SharedPreferences `commit()`）经 `WxlikeCore.open(..., secretStore)` 注入；iOS 新 `KeychainSecretStore`（Keychain generic password，设备专属可访问性）经 `WxlikeClientGateway.open` 注入。三条 Rust 单测（登录→恢复→轮换→登出删除、损坏密文拒绝并删除、存储失败仅上报表错误但内存登录保留）在本地 Linux `cargo test -p wxlike-ffi --lib session_secrets` 通过；Kotlin/Swift 壳代码尚未编译，且没有 Android/iOS runner 或真机证据。旧 `EncryptedSessionStore`/`KeychainStore` 的壳侧恢复路径仍保留用于兼容回退。
- **2026-12-27 iOS 壳会话凭据补齐**：`apps/mobile-ios/WxlikeMobile/Support/KeychainStore.swift` 新增 `SessionCredential`（access/refresh/expiresAtMs）单条 JSON 密文存取，使用 `kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`，不写 UserDefaults/SQLite、不打印 token；`WxlikeClientGateway` 暴露 `sessionToken/sessionRefreshToken/sessionExpiresAt/setSessionCredentials/refreshSession/clearToken` 薄封装；`AppState` 登录后经 `persistCurrentSession` 写入 Keychain，冷启动经 `restoreSessionIfNeeded` 调 FFI `set_session_credentials` 注入三槽，access 已过期时调 FFI `refresh_session` 续期并回写新凭证，退出登录清 Keychain 条目与内核内存 token；保存/恢复/续期失败写入 `sessionPersistenceError` 并在连接页如实展示。网关业务的统一入口 `runAuthorized` 对等 Android `SessionRequestRetry`：业务调用首次抛 `WxlikeError.unauthorized` 时调 FFI `refresh_session()`（Rust `refresh_kernel` 单飞/轮换），续期成功把轮换后的凭证覆盖写回 Keychain 并用新 token 重试原调用恰好一次；网络/5xx 瞬时失败抛 `Network` 临时不可用并保留 Keychain 凭证，`logout_required` 清 Keychain 后上抛 401 不循环刷新。静态守卫 `verify_swift_static.py`、`verify_actions.py`（要求网关含会话凭据/续期接线）通过；此改动只改善壳侧持久化，不等于接入 Rust `Secrets` 端口，也没有真机/Xcode 编译证据。
- 当前没有 Android Keystore/iOS Keychain 真机或 runner 证据；移动端支持仍按 `mobile-support.json` 标记为 unsupported（见 `MOBILE-DEVICE-EVIDENCE` / `MOBILE-NATIVE-SHELLS`）。
- 因此 `SECRETS-OS-BACKED` 保持 `open`：桌面 legs 已有真实 runner 证据；移动端已有 Android Keystore 与 iOS Keychain 的壳侧会话持久化，但仍需把 Keystore/Keychain 接入 Rust `Secrets` seam 并跑出 runner/真机证据。

## 5. B3：移动端接入 Rust `Secrets` seam（2026-12-29）

- **Rust seam**：`crates/ffi/src/secrets.rs` 定义 UniFFI `#[uniffi::export(callback_interface)] SecretStore`（`get/put/delete`），`CallbackSecrets` 把同步平台回调适配成 `client_core::ports::Secrets`；`new_wxlike_client_with_secrets(base, db_path, secret_store)` 构造持有该端口的 `WxlikeClient`。
- **状态机持久化**：`crates/ffi/src/client/session_secrets.rs` 固定 key `session.credentials.v1`，JSON 载荷包含版本/服务端/user_id/access/refresh/expires_at_ms。登录与恢复及刷新轮换成功后写入，登出/清除访问令牌/拒绝恢复时删除；`restore_session()` 校验 JSON/版本/服务端/token 合法性，坏条目删除并报错；`session_persistence_error()` 暴露最近一次存储失败。
- **Android**：`AndroidKeystoreSecretStore.kt` 通过 `AndroidKeyStoreSessionCipher` AES-256-GCM 加密后写私有 SharedPreferences（独立文件 `wxlike_secrets_os_v1`，`commit()` 落盘）；`WxlikeCore.open` 有 store 时调用新构造器，`AppContainer.openCore` 注入实例（创建失败回退旧路径），`restoreSessionFromSecretsSync()`/`sessionPersistenceError()` 暴露给壳层；`AppContainer.restoreSession()` 优先 Rust `restore_session()`，仅无条目时回退旧 `SessionRestoreCoordinator`，回退恢复成功后调用 `persistSessionNow()` 迁移并清旧 `EncryptedSessionStore`。
- **iOS**：`KeychainSecretStore.swift` 使用 Keychain `kSecClassGenericPassword`（service `com.wxlike.mobile.rust-secrets`、`kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`），`put` 先删后加，`delete` 幂等；`WxlikeClientGateway.open` 调用新构造器并暴露 `restoreSessionFromSecrets()` / `sessionPersistenceError()`。
- **已验证 / 未验证**：`cargo test --offline -p wxlike-ffi --lib session_secrets` 4 passed（本地 Linux；新增 `persist_session_now_migrates_legacy_memory_session` 覆盖旧壳回退迁移）；`cargo check --offline -p wxlike-ffi --lib` 通过；`bash crates/ffi/regenerate.sh debug` 生成 Kotlin/Swift 绑定成功，`persistSessionNow` 已生成并登记 `contracts/mobile/ffi-surface.json`。Kotlin/Swift 尚未做 xcodebuild/gradle 编译，没有 Android/iOS runner 或真机运行证据；iOS `AppState` 与 Android `AppContainer` 冷启动均优先调用 `restore_session()`（仅无条目时回退旧 `KeychainStore`/`EncryptedSessionStore` 并迁移）。这些缺口关闭前 `SECRETS-OS-BACKED` 保持 open。

### 5.1 B3 收口（2026-12-30）：壳侧旧凭据路径已删除

- Android 删除旧 `EncryptedSessionStore`（含 `SessionStore`/`UnavailableSessionStore`/`SessionRestoreResult`）、`SessionRestoreCoordinator`、`SessionCredentialCodec`、旧 SharedPreferences 密文 blob 存储与配套单测；`AppContainer` 冷启动/登录/刷新/登出只走 Rust `Secrets` seam（`AndroidKeystoreSecretStore` 是唯一 `SecretStore` 实现），不再有“Rust 优先 + 壳侧回退”或旧条目迁移分支；`persistSessionNow` 壳侧迁移包装已移除（Rust FFI 导出保留未动）。
- iOS 删除旧 `KeychainStore`（凭据存取部分）；`App`/`AuthViewModel`/`WxlikeClientGateway` 不再回退旧 Keychain 条目或做迁移；`KeychainSecretStore` 是唯一 `SecretStore` 实现。非敏感偏好（deviceId、服务端地址）迁入 `AppPreferences`（UserDefaults）。
- 本节 4、5 中描述“旧 store 保留作兼容回退/迁移”的文字是 2026-12-27/29 时点的历史状态；当前代码以 5.1 为准。Kotlin/Swift 编译与真机/runner 证据缺口仍 open，`SECRETS-OS-BACKED` 继续保持 open。
