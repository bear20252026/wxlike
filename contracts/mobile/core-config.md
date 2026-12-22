# `CoreHandle` 配置与运行期注入契约（`config_json` / `secrets_json` / token / outbox）

本文件逐字段描述 `CoreHandle` **真实读取/暴露**的配置与运行期能力。
唯一事实源：

- `crates/ffi/src/core_handle.rs`（FFI 层解析 JSON、构造器、token/outbox 方法、`MemSecrets`）；
- `crates/client-native/src/core.rs`（`NativeConfig` / `NativeCore::open` /
  `open_with_secrets` / `set_token` / outbox 方法）；
- `crates/client-native/src/transport.rs`（token 注入 `HttpTransport`）；
- `crates/client-native/src/secrets.rs`（文件密钥后端 `FileSecrets`）；
- `crates/client-core/src/runtime/router.rs`（`msg.send`、`media.upload.*` 路由）。

**没有在代码里读取的字段一律不写默认值、不臆造**（见 §5 缺口清单）。

---

## 1. 构造器签名

| 语言 | 签名 |
|---|---|
| Rust | `CoreHandle::open(config_json: String) -> Result<Arc<CoreHandle>, WxlikeError>`（`#[uniffi::constructor]`） |
| Rust | `CoreHandle::open_with_secrets(config_json: String, secrets_json: String) -> Result<Arc<CoreHandle>, WxlikeError>`（`#[uniffi::constructor]`） |
| Kotlin | `CoreHandle.Companion.open(configJson: String): CoreHandle`；`CoreHandle.Companion.openWithSecrets(configJson: String, secretsJson: String): CoreHandle`（均 `@Throws(WxlikeException)`） |
| Swift | `CoreHandle.open(configJson: String) throws -> CoreHandle`；`CoreHandle.openWithSecrets(configJson: String, secretsJson: String) throws -> CoreHandle` |

两个构造器都同步阻塞（建目录、抢单实例锁、打开 SQLite、加载/生成缓存密钥、起 worker 线程），
壳应在后台线程调用，不要在主线程执行。

- `open`：**文件密钥后端回退**（`data_dir/secrets.tsv`，明文，仅开发/调试），打开时向
  stderr 打一条明文警告（见 §4）。
- `open_with_secrets`：**内存密钥后端**（FFI 层 `MemSecrets`），密钥只在进程内存，
  不写 `secrets.tsv`；生产壳应把密钥放在 Android Keystore / iOS Keychain，每次启动注入（见 §3）。

---

## 2. `config_json` 字段表（仅两个字段被读取）

| 字段 | 类型 | 必填 | 默认 | 校验 / 失败行为 | 说明 |
|---|---|---|---|---|---|
| `base_url` | `string` | 是 | 无 | 缺失或不是字符串 → `WxlikeError::Invalid("缺少 base_url")` | 服务端 HTTP 基址，如 `http://127.0.0.1:8080` 或 `https://api.example.com`。原样传给 `NativeConfig::base_url` → `HttpTransport::new` → `wxlike_client::Http::new`。HTTP 客户端全局超时 10s（`REQUEST_TIMEOUT_SECS`）、显式关闭系统代理（`proxy(None)`，回环/内网直连）、4xx/5xx 不抛传输异常而由调用层按状态分流。 |
| `data_dir` | `string` | 是 | 无 | 缺失或不是字符串 → `WxlikeError::Invalid("缺少 data_dir")` | 应用私有可写目录的绝对路径。`NativeCore::open` 会 `create_dir_all` 创建；目录内文件见 §2.1。 |

解析方式：FFI 层先 `serde_json::from_str` 解析整个字符串（非法 JSON →
`Invalid("配置不是合法 JSON：{err}")`），再只取 `base_url`、`data_dir` 两个键；
**其余未知键被静默忽略**（不报错、不生效）。

> 注意：**token 不是 `config_json` 字段**。登录令牌通过 `set_token` / `clear_token`
> 运行期注入（§6）；secrets 通过独立的 `secrets_json` 参数注入（§3）。

### 2.1 `data_dir` 下实际创建/使用的文件

`NativeConfig` 把 `data_dir` 拼出三个固定路径（`crates/client-native/src/core.rs`）：

| 文件 | 来源 | 用途 |
|---|---|---|
| `client.db` | `data_dir/client.db` | `SqliteStore` SQLite 主库（本地缓存、outbox、会话状态等） |
| `client.lock` | `data_dir/client.lock` | `FileLockPlatform` 跨进程单实例锁（原子 `create_new`；崩溃残留锁超过 10 分钟 `STALE_AFTER_MS` 可被兜底清理） |
| `secrets.tsv` | `data_dir/secrets.tsv` | **仅 `open`（文件后端）使用**：`FileSecrets` 密钥文件（不存在则创建空文件；`key<TAB>hex` 文本行，Unix 下权限收紧到 0600），存放缓存加密密钥 `cache-key`。`open_with_secrets` 走内存后端，**不创建/不读写此文件**。 |

`open` 顺序：打开 `secrets.tsv` → `create_dir_all(data_dir)` →
打开 `client.db` → `CacheCipher::load_or_create`（无密钥则生成并写回 `secrets.tsv`）
→ 构造 `HttpTransport` → `Session::open`（含抢锁）。任一步失败都返回
`WxlikeError::Unexpected`（`NativeError` 的 Display 文本）。

`open_with_secrets` 顺序：`create_dir_all(data_dir)` → 打开 `client.db` →
`CacheCipher::load_or_create(MemSecrets)`（注入了 `cache-key` 就用它；没注入则在**内存**
随机生成一把，进程退出即丢失，见 §3.2）→ 构造 `HttpTransport` → `Session::open`。

### 2.2 示例

```json
{
  "base_url": "https://api.example.com",
  "data_dir": "/data/data/com.wxlike.app/files/core"
}
```

- Android：`data_dir` 建议取 `context.filesDir` 下的子目录（如
  `filesDir/wxlike-core`），不要放公共存储或外部存储。
- iOS：建议取沙盒 `Application Support/wxlike-core`（或 `Documents/wxlike-core`，
  注意备份策略），不要放临时目录（系统可能清理）。
- 本地调试：`base_url` 可用 `http://127.0.0.1:<port>`（模拟器/真机需用宿主机
  可达地址，Android 模拟器用 `10.0.2.2`）。

---

## 3. `secrets_json` 注入契约（`open_with_secrets`）

### 3.1 形状与字段

`secrets_json` 是一个**扁平 JSON 对象字符串**：`{ "key": "string-value", ... }`。
FFI 层把每个值放入内存 `MemSecrets`（`Mutex<HashMap<String, Vec<u8>>>`），
再交给 `NativeCore::open_with_secrets`。

| 键 | 值类型 | 必填 | 编码 / 校验 | 说明 |
|---|---|---|---|---|
| `cache-key` | `string` | 否（但生产强烈建议） | **64 个十六进制字符 = 32 字节**；FFI 层 `hex::decode` 后必须恰为 32 字节，否则 `WxlikeError::Invalid` | 本地加密缓存（`s:<key>`）的 XChaCha20-Poly1305 主密钥，对应 `CACHE_KEY_NAME = "cache-key"` / `KEY_LEN = 32`。与文件后端 `secrets.tsv` 里的 `cache-key<TAB>hex` 同形。 |
| 其他任意键 | `string` | 否 | 按 **UTF-8 原始字节**存入内存 | 预留给未来的密钥/凭据；当前核心只消费 `cache-key`，其余键不会被读取。 |

错误行为：

- `secrets_json` 不是合法 JSON 对象 → `Invalid("secrets_json 不是合法 JSON 对象：...")`；
- 某个值不是字符串 → `Invalid("secrets[<key>] 必须是字符串")`；
- `cache-key` 非 hex 或解码后长度 ≠ 32 → `Invalid("secrets.cache-key 必须是合法十六进制（64 个字符 = 32 字节）")` /
  `Invalid("secrets.cache-key 必须是 32 字节，实际 N 字节")`。

### 3.2 生命周期与壳侧职责（重要）

- `MemSecrets` 只在 `CoreHandle` 进程内存中存活，**不写盘、不进 `secrets.tsv`**；
  `CoreHandle.dispose()` / Drop 后随对象释放。
- 若 `open_with_secrets` **没有**提供 `cache-key`，`CacheCipher::load_or_create` 会
  随机生成一把 32 字节密钥并 `put` 进 `MemSecrets`——但它只在本次进程内存里，
  **重启后丢失**，导致上一次用它加密的 `s:*` 本地缓存无法解密。因此生产壳必须：
  1. 首次启动生成 32 字节随机密钥（或从服务端/Keychain 取得），以 64-hex 形式存入
     Android Keystore / iOS Keychain；
  2. 每次 `open_with_secrets` 都把该 `cache-key` 放进 `secrets_json` 注入；
  3. 不要把它写进 `data_dir` 下的明文文件。
- 注入的 `cache-key` 必须与历史加密缓存所用密钥一致；换密钥会使旧 `s:*` 缓存解密失败
  （核心按 `SecretError` 上抛，壳可选择清空加密缓存后重建）。
- **壳侧落地状态（Q-23，Android）**：`apps/mobile-android` 已在
  `CoreGateway.open(baseUrl, dataDir, KeyStoreProvider)` 强制走 `open_with_secrets`：
  `AndroidKeyStoreCacheKeyProvider` 用 AndroidKeyStore 内不可导出的 AES-256/GCM 主密钥包裹
  32 字节 cache-key（`iv || 密文` Base64 存入私有 SharedPreferences），`SecretsInjection`
  负责长度校验 / hex 编码 / `secrets_json` 组装并调用 `CoreHandle.openWithSecrets`；壳侧不再
  保留无注入的 `open` 重载，Android 生产路径不产生明文 `secrets.tsv`。注入编排由 JVM 单测
  `SecretsInjectionTest`（内存 `KeyStoreProvider` 替身）覆盖生成/读取、hex、JSON 与调用参数；
  **AndroidKeyStore 真机/仪器验证 NOT_IMPLEMENTED**（Linux 云主机无模拟器/设备），需在真机
  复验首次生成落盘、二次读取一致、篡改密文被拒、Keystore 失效行为。iOS Keychain 壳侧仍未落地。

### 3.3 文件后端回退（`open`，明文仅开发）

`CoreHandle::open(config_json)` 固定走 `NativeCore::open` → `FileSecrets`：

- 文件：`data_dir/secrets.tsv`，每行 `key<TAB>hex`，Unix 下权限收紧到 `0600`
  （Android/iOS 沙盒内）；Windows 依赖用户目录默认 ACL。
- 打开时 FFI 层向 **stderr** 打印一条警告（不影响返回值）：

  ```
  [wxlike-ffi] 警告：CoreHandle::open 使用明文 secrets.tsv 文件后端，仅适合开发/调试；生产请改用 open_with_secrets 注入 Android Keystore / iOS Keychain。
  ```

- **安全定位**：`secrets.tsv` 是文件明文（仅靠沙盒/0600 与目录权限保护），
  **不得视为系统级安全存储**；生产移动端必须用 `open_with_secrets` + Keystore/Keychain。

---

## 4. 运行期令牌（`set_token` / `clear_token`）

`CoreHandle` 暴露两个同步方法（不经过 `dispatch` 队列，直接作用于共享传输层）：

| Kotlin | Swift | 语义 |
|---|---|---|
| `setToken(token: String)` | `setToken(token: String) throws` | 设置登录令牌；此后 `dispatch` 的鉴权请求头走该 token |
| `clearToken()` | `clearToken() throws` | 清除令牌；此后 `dispatch` 回到未登录（不带 `Authorization` 头） |

- 传输层：`NativeCore::set_token(Option<String>)` → `HttpTransport::set_token` →
  `wxlike_client::Http::set_live_token`，写入 `Arc<Mutex<Option<String>>>` 共享槽，
  worker 线程与 FFI 调用线程共用同一个 `Http` 实例，**设置后立即对后续 `dispatch` 生效**。
- 请求头：`Http::prepare` 在 token 为 `Some` 时注入 `Authorization: Bearer <token>`；
  `clear_token`（或传空串给 `set_token`）后槽位置 `None`，不再带该头。
- **持久化**：token 只在内存共享槽，**不写任何文件**；进程重启后需重新 `set_token`
  （或由壳在登录成功后保存到 Keystore/Keychain，启动时注入）。
- 与 `WxlikeClient` 的关系：`WxlikeClient` 是另一套独立对象与凭据存储；`CoreHandle`
  的 token 只作用于 `CoreHandle.dispatch` 通道，两者不共享。
- 句柄已 `dispose()` 后调用 → `WxlikeError::Disposed`。

---

## 5. 当前**不读取**的 `config_json` 字段（缺口，禁止编造默认值）

以下字段在 `core_handle.rs` / `client-native` 中**没有对应读取逻辑**，写进 JSON 也会被
忽略；壳侧不要假设它们生效：

| 期望字段 | 现状 |
|---|---|
| 账号 / 用户标识（`user_id`、`account`、`uid`） | 不读取。`CoreHandle` 无账号入参；登录态由 `set_token`（鉴权头）或 `WxlikeClient` 的 `login`/`identity_login_verify`/`qr_login_exchange` 管理。 |
| 设备标识（`device_id`、`device_name`、`platform`） | 不读取。设备注册走 `WxlikeClient::register_push_token(platform, token)`；QR bind 的 `device_id/platform` 是方法入参，不来自本配置。 |
| 日志级别 / 日志目录（`log_level`、`log_dir`、`verbose`） | 不读取。FFI `open` 不初始化日志订阅；Rust 侧日志由宿主自行初始化。 |
| 超时（`timeout_ms`、`request_timeout`） | 不读取。HTTP 全局超时固定为 crate 内常量 10s。 |
| 代理（`proxy`、`http_proxy`） | 不读取且显式禁用系统代理（`Http::new` 内 `proxy(None)`）。 |
| TLS / CA（`tls`、`ca_cert`、`danger_accept_invalid_certs`） | 不读取。使用 ureq 默认 TLS 校验，无自定义 CA 注入入口。 |
| 访问令牌（`token`、`access_token`、`auth_token`） | **不作为 config 字段读取**；改用运行期 `set_token`（§4）。 |
| 数据目录之外的库路径（`db_path`、`database_path`） | 不读取。`CoreHandle` 固定使用 `data_dir/client.db`；单文件 `db_path` 是 `WxlikeClient::new(base, dbPath)` 的参数，二者不要混用。 |

---

## 6. outbox 运行期方法（`CoreHandle` 导出）

`CoreHandle` 复用 client-core 的 outbox 存储（`data_dir/client.db` 的 `outbox` 表），
壳不必自己排队列。四个方法均为同步 FFI 调用（内部在进程级共享 tokio runtime 上 `block_on`）：

| Kotlin | Swift | 返回 | 语义 |
|---|---|---|---|
| `outboxStatus(): String` | `outboxStatus() throws -> String` | JSON 数组字符串 | 读取全部待发/退避记录（含被退避到很远未来的记录）。元素为 `OutboxRecord`：`idempotency_key`、`action_id`、`params`、`attempts`、`next_attempt_at_ms`、`created_at_ms`、`last_error`。 |
| `outboxFlush(limit: UInt): String` | `outboxFlush(limit: UInt32) throws -> String` | JSON 报告字符串 | 立刻补发一轮；`limit` 被夹到 `1..=200`。报告 `{"attempted":N,"sent":N,"deferred":N,"failed":N}`。 |
| `outboxRetry(taskId: String): Boolean` | `outboxRetry(taskId: String) throws -> Bool` | `true`/`false` | 手动重试一条（重置重试预算与退避时间）；`taskId` 即幂等键；找不到返回 `false`。 |
| `outboxDrop(taskId: String): Boolean` | `outboxDrop(taskId: String) throws -> Bool` | `true`/`false` | 从 outbox 删除一条（**不发送**）；找不到返回 `false`。 |

- `task_id` 就是写命令顶层的 `idempotency_key`（`msg.send` 等写动作必须带，见
  `ffi-binding.md` §4）。
- worker 线程在空闲节拍（每 5s，`PUMP_INTERVAL_MS`，每批 20 条）也会自动补发；
  `outboxFlush` 是壳侧的显式立即触发，二者共用同一 `Session`/存储，SQLite 锁串行化。
- 句柄已销毁 → `WxlikeError::Disposed`；存储错误 → `WxlikeError::Unexpected`。

---

## 7. 媒体分片动作（经通用 `dispatch`，不是独立 FFI 方法）

`media.upload.*` 走 `CoreHandle.dispatch(request_json)` 的 `action_id` 通道；
`CoreHandle` 没有为它们生成独立类型化方法（`WxlikeClient` 另有一套类型化
`mediaUploadBegin/Part/Complete/Status/BlobGet`，见 `ffi-binding.md` §2.3）。

| `action_id` | 路由 | 端点 / 说明 |
|---|---|---|
| `media.upload.begin` | 别名 → `media.upload.start` | `POST /api/v1/uploads`，body `purpose,name,size,mime,digest?` |
| `media.upload.part` | 复合通道（二进制） | `PUT /api/v1/uploads/{upload_id}/chunks?offset=N`，原始字节 body + 可选 `x-chunk-sha256` 头；参数见下 |
| `media.upload.complete` | 路由 | `POST /api/v1/uploads/{upload_id}/complete`，body `digest?` |
| `media.upload.status` | 别名 → `media.upload.get` | `GET /api/v1/uploads/{upload_id}` |
| `media.upload.cancel` | 路由 | `POST /api/v1/uploads/{upload_id}/cancel` |

`media.upload.part` 参数（与 `crates/cmd` catalog 一致）：

| 参数 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `upload_id` | `string` | 是 | 上传会话 id（字母数字/`_`/`-`，否则 `invalid_argument`） |
| `offset` | `number`（u64） | 是 | 本片在整文件中的**字节偏移**（不是 part_no） |
| `sha256` | `string` | 否 | 本片 SHA-256 hex；非空时带 `x-chunk-sha256` 头，服务端校验不符返回 400 |
| `data_base64` | `string` | 二选一 | 分片原始字节的标准 base64；核心解码后走 `Http::upload_chunk` |
| `file` | `string` | 二选一 | 本地路径。**核心（含 wasm/移动端 FFI）不读文件系统**：传 `file` 会返回 `invalid_argument`，提示壳先读文件再以 `data_base64` 传入。CLI 执行器才直接读 `file`。 |

- 成功回包为服务端 `UploadProgress{upload_id,offset,declared_size,complete}`；
  HTTP 4xx/5xx 由传输层映射为规范 `DomainError`（404 会话不存在、409 offset 错位/
  字节冲突、413 分片超限等），不返回假分片回执。
- `media.upload.part` 是写动作，`dispatch` 请求顶层必须带 `idempotency_key`。

---

## 8. 错误返回（构造期）

| 情况 | `WxlikeError` 变体 | `detail` 示例 |
|---|---|---|
| `config_json` 不是合法 JSON | `Invalid` | `配置不是合法 JSON：...` |
| 缺 `base_url` 或不是字符串 | `Invalid` | `缺少 base_url` |
| 缺 `data_dir` 或不是字符串 | `Invalid` | `缺少 data_dir` |
| `secrets_json` 不是合法 JSON 对象 | `Invalid` | `secrets_json 不是合法 JSON 对象：...` |
| `secrets[<key>]` 不是字符串 | `Invalid` | `secrets[cache-key] 必须是字符串` |
| `cache-key` 非 hex / 长度不对 | `Invalid` | `secrets.cache-key 必须是合法十六进制（64 个字符 = 32 字节）` |
| tokio 运行时创建失败 | `Unexpected` | `运行时创建失败：...` |
| `data_dir` 不可创建/不可写、`client.db` 打不开、`secrets.tsv` 不可读写、单实例锁被占用、Session 打开失败、密钥加载失败 | `Unexpected` | `NativeError` 的 Display（如 `数据目录不可用：...`、`密钥存储不可用：...`） |

`open` / `open_with_secrets` 成功后返回的 `CoreHandle` 由壳持有；`dispose()` 幂等，
`Drop` 也会自动 `dispose`。同一 `data_dir` 同时只允许一个 `CoreHandle` 实例
（`client.lock`）。

---

## 9. 与 `WxlikeClient` 的存储区分

- `CoreHandle.open`：目录形态，`data_dir/client.db` + `client.lock` +（仅文件后端）`secrets.tsv`。
- `WxlikeClient.new(base, dbPath)`：单文件形态，`dbPath` 一个 SQLite 文件承载
  outbox 队列与渲染缓存（`Outbox::open(Some(db_path))` + `Cache::open(path)`）。

两者是独立对象、独立存储，**不要把 `data_dir` 直接当作 `WxlikeClient` 的
`dbPath` 文件路径**，也不要让两者指向同一个 SQLite 文件，避免写锁与表结构冲突。

---

## 10. 移动端安全备注

- **生产**：用 `open_with_secrets` 注入 Keystore/Keychain 中的 `cache-key`（§3），
  令牌用 `set_token` 保存在内存（§4）；不要把密钥/token 写入 `data_dir` 明文文件。
- **开发/调试**：`open` 的 `secrets.tsv` 为文件明文（Unix 0600、沙盒内），
  打开时 stderr 有明文警告；不得用于生产构建。
- 本环境（Linux 云主机）未做 Android/iOS 真机与 Keystore/Keychain 联调；
  上述注入面已在 Rust 侧用回环 HTTP + 真实 SQLite 测试覆盖（见 `ffi-binding.md` §8）。
