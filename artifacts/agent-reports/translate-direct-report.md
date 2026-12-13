# 翻译架构第二轮报告：客户端直连腾讯混元（local_direct 默认）

- 分支 / worktree：`build/prefill-server` @ `/home/user/Doubao/chats/38455306599034882/wt/prefill`
- 轮次：第二轮（在第一轮 `crates/translation` 翻译内核 + 服务端 `ai_mount` 组合根之上改造）
- 日期：2026-12-12（UTC+8）
- 执行：子代理 `s_000BV5yhk9g`（父代理 `o_000BV5yobdo`）
- 范围红线：**不跑 bindgen、不做任何 git 写操作（add/commit/push/checkout/reset/stash）、不删 `server/src/ai_mount.rs`、不改被并行代理占用的共享文件正文（仅最小追加）**。

> 口径澄清（父代理最高优先级）：本轮「本地」= 安装包客户端经 FFI/Tauri 在**进程内直接 HTTPS 调腾讯混元**，**不是**离线本地模型、不要求断网可用、不做设备推理。无网必须诚实报「无网络」；禁止离线词表/本地模型/缓存译文冒充直连、禁止无网降级成功、禁止样例译文/空串假成功。Android 走 FFI/Rust（Kotlin 不拼 HTTP、不碰 token），Windows 走 Tauri Rust command（JS 不碰 token）。WxLike 服务端默认**不参与**翻译转发、不记录原文/译文；`server/src/ai_mount.rs` 仅保留为可选 `server_proxy`/企业回退。

---

## 1. 结论摘要

1. **默认链路已改为 `local_direct`**：客户端进程内复用第一轮唯一翻译实现 `wxlike_translation::HunyuanProvider`（同步内核 `translate_blocking`）直连 `https://translate.hunyuan.tencent.com`，不经过我方服务器。
2. **三模式开关落地**：`local_direct`（默认）/ `server_proxy`（保留服务端回退）/ `off`，核心、FFI、Tauri、桌面 TSX、Android Kotlin 五层均有入口与错误映射。
3. **真实联网 example 一次成功**（见 §7）：`mode=local_direct provider=hunyuan elapsed_ms=1422`，译文 `你好，世界！这是一次直接的混元翻译冒烟测试。`，未打印/落盘 token。
4. **离线测试全绿**：`wxlike-translation` **55 passed / 1 ignored**；`wxlike-ffi --test translation` **7 passed**；`cargo fmt` 与 `cargo clippy --all-targets -- -D warnings` 均退出 0。
5. **两端真实入口已写**：Android FFI 薄封装 + Compose 底部弹层；Windows Tauri command + 桌面设置开关 + 聊天翻译弹层。**UI 挂载点（ChatScreen/消息操作菜单）按红线未改**，精确挂载 diff 见 §6，由父代理/对应代理落地。
6. **遗留 BLOCKED**：bindgen 重生成、APK/MSI 重出与真机/Windows 点击由父代理/CI 负责；本机 Linux 缺 `gdk-3.0` 系统库无法编译 Tauri crate（命令与单测已写，待 Windows/CI 验证）；`server ai_mount` 集成测试被并行代理 WIP `server/src/history/conv_search.rs:135` 编译错误阻塞（与本任务无关，`ai_mount.rs` 未改动）。

---

## 2. 目标架构与调用链

```
                         客户端进程（安装包）
 ┌──────────────────────────────────────────────────────────────────────┐
 │ Android:  Compose TranslateSheet.kt                                  │
 │             └─ TranslationDirectClient.kt (Dispatchers.IO 薄封装)    │
 │                  └─ uniffi FfiTranslationClient (同步 FFI)            │
 │ Windows:  translate-sheet.tsx / translate-direct-settings.tsx         │
 │             └─ invoke("translate_local", …)                          │
 │                  └─ Tauri command translate_local (spawn_blocking)    │
 │                                        │                             │
 │              wxlike_translation::DirectTranslationClient             │
 │   模式路由 + 本地 consent(10min) + 滑动限流(30/min) + 取消 + 错误映射 │
 │        ┌───────────────────────┴────────────────────────┐           │
 │  local_direct（默认）                              server_proxy      │
 │  HunyuanProvider::translate_blocking（唯一实现）   ServerProxyClient  │
 │        │  HTTPS 直连腾讯混元（X-ID/X-Token，token 仅内存）│           │
 └────────┼─────────────────────────────────────────────────┼──────────┘
          │                                                   │
          ▼                                                   ▼
   translate.hunyuan.tencent.com              我方 WxLike 服务端 /api/v1/translation
                                              └─ server/src/ai_mount.rs（保留，可选回退）
                                                 └─ HunyuanProvider（同一内核，服务端 async 包装）
```

- **`local_direct`（默认）**：`DirectTranslationClient::translate` 先做入参校验 → 本地 consent 闸门 → 本地滑动限流 → 取消检查，随后调 `HunyuanProvider::translate_blocking`。原文/译文/token 均不经过 WxLike 服务端。
- **`server_proxy`（可选回退/企业模式）**：客户端经 `ServerProxyClient` 调我方 `POST /api/v1/translation`；服务端 `server/src/ai_mount.rs` 仍用同一个 `HunyuanProvider` 调混元。此模式客户端不持有混元 token。未配置 `WXLIKE_TRANSLATION_SERVER_URL`/`server_url` 时诚实返回 `TRANSLATION_SERVER_PROXY_UNCONFIGURED`，**不静默回退直连、不假成功**。
- **`off`**：`translate` 直接返回 `TRANSLATION_DISABLED`，不发任何请求。

### 2.1 唯一翻译实现复用（不得另起第二套）

- 第一轮 `crates/translation/src/hunyuan.rs::HunyuanProvider` 是**唯一**混元实现。本轮把传输层与核心改为同步：
  - `HttpTransport` trait 与 `UreqTransport` 改为同步 `post_json`；
  - 核心方法 `HunyuanProvider::translate_blocking(...) -> Result<Translation, HunyuanError>`；
  - 原有 async `TranslationProvider::translate` trait 实现改为 `tokio::task::spawn_blocking` 包同一同步内核，服务端编排（`TranslationService`）不变；
  - `auth` 与 `login_lock` 改为 `Arc<Mutex<_>>`（std Mutex），结构体 `#[derive(Clone)]`，使 async 包装把 `self` clone 进 `spawn_blocking` 时**不丢匿名登录去重与 token 缓存**。
- `direct.rs` 只做模式路由/consent/限流/错误映射/代理薄客户端，**不重新实现混元 HTTP/SSE/鉴权**。

---

## 3. 异步边界结论（任务书要求必写）

FFI 层 `crates/ffi` 的 `WxlikeClient` 所有 `#[uniffi::export]` 方法**全是同步**（网络走阻塞 `self.http()`），crate 内没有导出 async 方法；`HunyuanProvider` 原仅 async 且 `UreqTransport` 内部 `spawn_blocking`，在无 tokio runtime 的 FFI 调用线程会 panic。据此确定统一边界：

| 入口 | 调用方式 | 阻塞 IO 落点 | 说明 |
|---|---|---|---|
| **Android FFI** | `FfiTranslationClient` 导出**同步**方法，直接调 `translate_blocking` | Kotlin `TranslationDirectClient.run { withContext(Dispatchers.IO) }` | Kotlin 薄封装必须在 `Dispatchers.IO` 调用，禁止主线程；FFI 无需 runtime |
| **Windows Tauri** | `#[tauri::command] async fn translate_local` | `tauri::async_runtime::spawn_blocking(move || client.translate_now(req)).await` | 命令在 Tauri 线程池执行，webview 不阻塞；consent/模式/取消为纯内存操作，同步命令直接调用 |
| **服务端 async** | `TranslationProvider::translate` | `tokio::task::spawn_blocking` 包同一 `translate_blocking` | `server/src/ai_mount.rs` 编排不变，`TranslationService` 语义不变 |

> 结论：**同步内核是唯一实现**，三个异步/同步边界都只是「把阻塞调用放到合适线程池」的薄包装，不存在三套翻译逻辑。

---

## 4. 模式开关与配置位置

### 4.1 客户端模式（本轮新增，勿与服务端开关混淆）

- 环境变量：`WXLIKE_TRANSLATION_MODE=local_direct|server_proxy|off`，缺省/未知 → `local_direct`（`TranslationMode::from_env`，支持 `local/direct/server/proxy/disabled/0` 等别名）。
- Rust 核心：`crates/translation/src/direct.rs` 的 `TranslationMode`、`DirectTranslationClient::set_mode`。
- FFI：`FfiTranslationClient::new(mode, server_url)` 构造、`set_mode(mode)`、`mode()`、顶层 `translation_default_mode()`。
- Tauri：`translate_get_mode` / `translate_set_mode` 命令；`TranslationState::new()` 启动读环境变量，`server_proxy` 可选读 `WXLIKE_TRANSLATION_SERVER_URL`。
- 桌面设置：`apps/desktop-web/src/win/pages/settings/translate-direct-settings.tsx`（`invoke` 读写模式 + consent），已挂载进 `settings-real.tsx` 的「翻译目标/自动翻译」之后。
- Android：`TranslationDirectClient.create(mode, serverUrl)`、`setMode(mode)`；设置页 UI 由父代理在既有设置屏接入（本轮只交付数据层 + 弹层）。

### 4.2 服务端开关（第一轮保留，语义不同）

- `WXLIKE_TRANSLATION_PROVIDER=off` 仅控制 `server/src/ai_mount.rs` 的服务端装配（默认注入 `HunyuanProvider::new()`，见 `ai_mount.rs:171`；`off` 回到诚实 503 面）。
- 客户端默认 `local_direct` **不依赖**服务端开关；即使服务端 `off`，客户端直连仍可用（直连不经过服务端）。

### 4.3 本地默认值

- consent TTL：10 分钟（600_000 ms），`LocalConsent` + `ConsentStore` trait + `MemoryConsentStore`；Kotlin/TS 可把「已同意」布尔持久化到各自设置存储，启动时重新 `grant_consent`（token 仍只在 Rust 内存）。
- 本地限流：30 次 / 60 s / 进程，滑动窗口（`LocalRateLimiter`），防误触上游 429。
- 超时：60 s；上游 429/5xx/网络错误不重试，401/403 仅强制重登一次并重试一次（沿用 `hunyuan.rs` 内核）。

---

## 5. 可区分错误态与安全口径

### 5.1 稳定错误码（`DirectErrorCode`，SCREAMING_SNAKE，中文静态 `user_message`，不含原文/token）

| 码 | 触发 | 用户文案要点 |
|---|---|---|
| `TRANSLATION_CONSENT_REQUIRED` | 未授权/过期（先于网络） | 请先同意翻译上传授权 |
| `TRANSLATION_RATE_LIMITED` | 本地滑动窗口超限 | 操作过于频繁（本地限流） |
| `TRANSLATION_INVALID_ARGUMENT` | 空文本/超 10000 Unicode 字符/缺目标语言 | 内容为空或超长 |
| `TRANSLATION_TIMEOUT` | 上游/请求超时（504 语义） | 请求超时，请检查网络 |
| `TRANSLATION_CANCELLED` | 协作式取消（发请求前/返回后阶段边界） | 翻译已取消 |
| `TRANSLATION_NO_NETWORK` | DNS/连接失败（诚实无网，不做离线兜底） | 当前无网络连接，翻译需要联网 |
| `TRANSLATION_UPSTREAM_RATE_LIMITED` | 上游 429（客户端 IP 直接受上游限流） | 翻译服务繁忙（上游限流） |
| `TRANSLATION_UPSTREAM_UNAVAILABLE` | 上游 5xx/空结果/内容过滤（503 语义） | 服务暂时不可用 |
| `TRANSLATION_UNAUTHORIZED` | 重登一次后仍 401/403 | 鉴权失败 |
| `TRANSLATION_BAD_RESPONSE` | 响应无法解析/代理成功体无译文 | 返回无法识别的结果 |
| `TRANSLATION_DISABLED` | 模式 off | 翻译功能已关闭 |
| `TRANSLATION_SERVER_PROXY_UNCONFIGURED` | server_proxy 未配置地址 | 未配置服务器地址 |
| `TRANSLATION_INTERNAL` | 锁中毒等内部错误 | 客户端内部错误 |

`server_proxy` 回退把服务端 `{"error":"CODE"}` 映射到上表（`CONSENT_REQUIRED=403`、`RATE_LIMITED=429`、`INVALID_ARGUMENT=400`、`UNAUTHORIZED=401`、`TIMEOUT=504`、`CANCELLED=409`、`DEPENDENCY_UNAVAILABLE=503`），未知码按 HTTP 状态兜底。

### 5.2 诚实性红线（均有离线单测守护）

- **无样例译文/空串成功**：`local_direct` 空 SSE/空 JSON 结果在 `hunyuan.rs` 内核即拒绝；`server_proxy` 200 但 `text` 为空返回 `TRANSLATION_BAD_RESPONSE`；TS/Compose 弹层对空结果再兜底拒绝。
- **无网不降级**：连接失败映射 `NO_NETWORK`，不回退本地词表/缓存/假译文。
- **consent 先于网络**：未授权时 `request_count()==0`（单测 `no_consent_blocks_before_network`）。
- **off 不发请求**：`off_mode_returns_disabled_without_any_request`。
- **server_proxy 未配置不静默回退**：`server_proxy_without_url_is_honest_config_error`。
- **取消**：发请求前取消返回 `CANCELLED` 且零请求；阻塞中的 HTTP 由 60s 超时兜底（协作式，不强行 abort 线程）。

### 5.3 token / 原文不落盘、不打日志（grep 证据）

- `crates/translation/src` 全目录**无任何 `println!/eprintln!/dbg!/tracing::/log::/info!/debug!` 日志宏**（仅 `error.rs` 的 `domain_error!` 宏调用，非日志）。
- 匿名 token 仅存于 `hunyuan.rs` 的 `AuthCache { token: String, .. }`（`hunyuan.rs:547`），请求时以 `x-token` 头发送（`hunyuan.rs:730`），并显式**不跟随重定向**以防凭据随 3xx 外泄（`hunyuan.rs:205` 注释）；错误信息只含分类与 HTTP 状态，不含 token/原文。
- 客户端新文件（FFI `translation.rs`、Tauri `translate_local.rs`、桌面两个 TSX、Android 两个 KT）中 `token` 字样**仅出现在注释**（声明「不接触 token」），无任何 token 读写代码；结果 DTO（`FfiTranslationResult`/`TranslateLocalResultDto`/`TranslationResult`）均无 token 字段。
- 真实 example 只打印 `mode/provider/source/target/confidence/elapsed_ms/译文`，不打印 token。
- 原文不写日志/磁盘；consent 布尔可由 UI 层持久化，token 不可。

---

## 6. 两端入口清单与「待挂载」精确 diff

### 6.1 已交付文件

| 层 | 文件 | 状态 |
|---|---|---|
| 核心 | `crates/translation/src/direct.rs`（三模式/consent/限流/错误/代理门面，21 个离线单测） | 新增 |
| 核心 | `crates/translation/src/lib.rs`（`pub mod direct` + re-export） | 最小追加 |
| 核心 | `crates/translation/src/hunyuan.rs`（同步内核重构，唯一实现） | 本轮修改 |
| 示例 | `crates/translation/examples/direct_translate.rs`（真实联网冒烟） | 新增 |
| FFI | `crates/ffi/src/client/translation.rs`（`FfiTranslationClient` + DTO + 专用错误） | 新增 |
| FFI | `crates/ffi/tests/translation.rs`（7 个离线集成测试） | 新增 |
| FFI | `crates/ffi/Cargo.toml`（加 `wxlike-translation` 依赖） | 最小追加 |
| FFI | `crates/ffi/src/client/mod.rs`（`pub(crate) mod translation;`） | 一行追加 |
| FFI | `crates/ffi/src/lib.rs`（re-export `FfiTranslation*`/`translation_default_mode`） | 最小追加 |
| Tauri | `ui/src-tauri/src/translate_local.rs`（7 个 command + State + 4 个单测） | 新增 |
| Tauri | `ui/src-tauri/src/lib.rs`（`pub mod`、`manage(TranslationState)`、`generate_handler!` 注册） | 最小追加 |
| Tauri | `ui/src-tauri/Cargo.toml`（加 `wxlike-translation` 依赖） | 一行追加 |
| 桌面 | `apps/desktop-web/src/win/pages/chat/translate-sheet.tsx`（loading/超时/取消/无网/429/503/consent/重试） | 新增 |
| 桌面 | `apps/desktop-web/src/win/pages/settings/translate-direct-settings.tsx`（模式 + consent） | 新增 |
| 桌面 | `apps/desktop-web/src/win/pages/settings/settings-real.tsx`（import + `<TranslateDirectSettings/>`） | 两处最小追加 |
| Android | `apps/mobile-android/app/src/main/java/com/wxlike/mobile/data/TranslationDirectClient.kt`（IO 薄封装 + 异常映射） | 新增 |
| Android | `apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/chat/TranslateSheet.kt`（Compose 底部弹层） | 新增 |

### 6.2 Android 待挂载 diff（`ui/chat/ChatScreen.kt` 被并行代理占用，本轮**未改**）

锚点 1：消息操作回调 `onAction`（`ChatScreen.kt:498-505`）新增一个分支：

```kotlin
onAction = { action, m ->
    when (action) {
        "reply" -> replyTo = m
        "forward" -> openForward(m)
        "recall" -> recallTarget = m
        "favorite" -> doFavorite(m)
        "translate" -> translateTarget = m   // 新增：进入翻译弹层
    }
},
```

锚点 2：在撤回对话框（`ChatScreen.kt:544-557` 一带）旁新增状态与弹层：

```kotlin
var translateTarget by remember { mutableStateOf<ChatMessage?>(null) }
val translateClient = rememberTranslationDirectClient("local_direct") // 建议上层 ViewModel/Repository 持有单例
// ...
translateTarget?.let { m ->
    TranslateSheet(
        visible = true,
        text = m.text,                 // 按 ChatMessage 实际正文字段名（text/content）落地
        source = null,
        client = translateClient,
        onClose = { translateTarget = null },
    )
}
```

锚点 3：`MessageBubble` 长按菜单（`ChatScreen.kt:620` `combinedClickable(onLongClick = { menuOpen = true })` 对应的菜单）新增「翻译」项，点击调用 `onAction("translate", msg)`。

> 说明：`TranslationDirectClient` 已在 `data/` 层就绪，`TranslateSheet` 为自包含 Compose 组件；bindgen 重生成 `uniffi.wxlike_ffi.FfiTranslation*` 后即可编译。建议由父代理协调占用 `ChatScreen.kt`/`CoreRepository.kt` 的代理落地上述三处。

### 6.3 桌面待挂载 diff（`chat/composer.tsx`、`win/service/app-service.ts` 被并行代理占用，本轮**未改**）

在聊天消息操作菜单组件（`win/pages/chat/messages.tsx` 或渲染 composer 的消息菜单处）接入自包含弹层：

```tsx
import { TranslateSheet } from "./translate-sheet";
// 组件内：
const [translateTarget, setTranslateTarget] = useState<{ text: string; source?: string | null } | null>(null);
// 消息操作菜单“翻译” -> setTranslateTarget({ text: msg.text, source: msg.sourceLanguage ?? null })
<TranslateSheet
  open={!!translateTarget}
  text={translateTarget?.text ?? ""}
  source={translateTarget?.source}
  onClose={() => setTranslateTarget(null)}
/>
```

设置页开关已由 `settings-real.tsx` 挂载完成（`TranslateDirectSettings`），无需再改设置页。

---

## 7. 测试与真实联网回显

### 7.1 离线门禁（隔离 target：`$WS/target`，`CARGO_TARGET_DIR/TMPDIR/OPENSSL_NO_VENDOR=1`）

`cargo test -p wxlike-translation`（最终复跑，`TEST_EXIT=0`）：

```
running 44 tests (lib: direct + hunyuan)
test result: ok. 44 passed; 0 failed; 0 ignored
running tests/hunyuan.rs
test real_hunyuan_smoke_hello_world ... ignored, 真实腾讯混元外网调用，仅手动验证；离线门禁不得依赖
test public_language_normalization_matches_script_table ... ok
test provider_constructs_without_network ... ok
test result: ok. 2 passed; 0 failed; 1 ignored
running tests/translation.rs
test result: ok. 9 passed; 0 failed; 0 ignored
```

合计 **55 passed / 1 ignored / 0 failed**（44 lib + 2 集成 + 9 service）。

`cargo test -p wxlike-ffi --test translation`（`FFI_EXIT=0`）：

```
running 7 tests
test default_mode_is_local_direct ... ok
test off_mode_returns_disabled_without_network ... ok
test server_proxy_without_url_is_honest_config_error ... ok
test empty_text_rejected_before_network ... ok
test consent_gate_and_status ... ok
test set_server_url_accepts_https ... ok
test unknown_mode_rejected_on_set ... ok
test result: ok. 7 passed; 0 failed
```

静态门禁：

- `cargo fmt -p wxlike-translation` → `FMT_EXIT=0`。
- `cargo clippy -p wxlike-translation --all-targets -- -D warnings` → `CLIPPY_EXIT=0`（仅余工作区既有的 `unused workspace dependency x25519-dalek` cargo 警告，非 clippy lint，与本轮无关）。

### 7.2 真实联网 example（`#[ignore]` 冒烟的可执行版本，一次成功）

命令：

```sh
cargo run -p wxlike-translation --example direct_translate -- \
  "Hello, world! This is a direct Hunyuan translation smoke test." zh-CN
```

真实回显（`EXAMPLE_EXIT=0`，耗时 1422 ms）：

```
mode=local_direct provider=hunyuan source=en target=zh-CN confidence=1.00 elapsed_ms=1422
translation: 你好，世界！这是一次直接的混元翻译冒烟测试。
```

该 example 启动时显式授予 1 小时本地 consent（CLI 手动冒烟场景）；真实 App 由 UI 弹窗取得同意后调用。输出不含 token。

### 7.3 服务端 `ai_mount` 集成测试（第一轮遗留，本轮复跑受阻，如实记录）

- `server/src/ai_mount.rs`（20095 B）与 `server/tests/ai_mount.rs`（13791 B）**均保留未删**；`ai_mount.rs:171` 默认 `Some(DynTranslationProvider::new(HunyuanProvider::new()))`，`WXLIKE_TRANSLATION_PROVIDER=off` 仍可显式关闭。
- 本轮复跑 `cargo test -p wxlike-server --test ai_mount` 时，`wxlike-server` lib 编译被**无关并行 WIP** 阻塞：

```
error[E0308]: mismatched types
  --> server/src/history/conv_search.rs:135:33
   |
135 | sent_at_ms: row.envelope.sent_at_ms,
    |                                 ^^^^^^^^^^^^^^^^^^^^^^^ expected `i64`, found `u64`
error: could not compile `wxlike-server` (lib) due to 1 previous error
SERVER_EXIT=101
```

该文件非本任务产物，未越界修改；待并行代理修复 `conv_search.rs` 后可复跑 `cargo test -p wxlike-server --test ai_mount`。

---

## 8. 共享文件最小追加与并行代理对账

本轮对被并行代理共享的文件只做**最小追加**，编辑前均重读磁盘最新内容：

- `crates/ffi/src/client/mod.rs`：仅加 `pub(crate) mod translation;`（其余 `commerce/internal/mappers/pump` 未动）。
- `crates/ffi/src/lib.rs`：仅在 `pub use client::{direct_conv_id, WxlikeClient};` 后追加一行 `pub use client::translation::{...}`。
- `crates/ffi/Cargo.toml`：仅加 `wxlike-translation = { path = "../translation" }`。
- `ui/src-tauri/src/lib.rs`：加 `pub mod translate_local;`、`register_managed_states` 内一行 `app.manage(translate_local::TranslationState::new());`、`generate_handler!` 内 7 个命令。
- `ui/src-tauri/Cargo.toml`：仅加 `wxlike-translation` 依赖。
- `apps/desktop-web/.../settings/settings-real.tsx`：加 1 行 import + 1 行 `<TranslateDirectSettings />`（位于自动翻译 SettingRow 之后、「功能」SectionTitle 之前）。

> 上述共享文件与并行代理（`crates/ffi/src/client/{internal,mappers}.rs`、`error.rs`、`types.rs`、`cache.rs`、Android `ChatScreen.kt`/`CoreRepository.kt`/`WxlikeCore.kt`、桌面 `composer.tsx`/`app-service.ts`、`server/src/discovery_mount.rs` 等）的改动需由父代理在提交时统一对账；本轮**未做任何 git 写操作**，根 `Cargo.lock` 因新增依赖被 cargo 更新，提交由上层统一处理。

---

## 9. BLOCKED / 需父代理或 CI 负责

1. **bindgen 重生成（Android）**：`uniffi.wxlike_ffi.FfiTranslationClient/FfiTranslationResult/FfiConsentStatus/FfiTranslationError/translation_default_mode` 需父代理统一跑 uniffi bindgen 后，`TranslationDirectClient.kt` 与 `TranslateSheet.kt` 才能编译；本轮按要求不跑 bindgen。
2. **安装包重出与真机/桌面点击**：Android APK（真机/模拟器验证 consent、无网、429/503、取消）、Windows `.msi`/macOS 安装包（Tauri command 端到端、设置开关、弹层）由父代理/CI 触发；本轮不重出安装包。
3. **Tauri crate 本机编译**：当前无头 Linux VM 缺 `gdk-3.0.pc`（`libgtk-3-dev`），`cargo test --manifest-path ui/src-tauri/Cargo.toml --lib translate_local` 在 `gdk-sys` build script 失败（`Package gdk-3.0 was not found`）。`translate_local.rs` 的 7 个 command 与 4 个单测已按 Tauri 2.13 API 写好，待 Windows/CI（具备 GTK/WebView2 工具链）编译验证。注意 `wxlike-ui` 包不在根 workspace 成员内，需 `--manifest-path ui/src-tauri/Cargo.toml`。
4. **`server ai_mount` 集成测试回显**：被 `server/src/history/conv_search.rs:135` 并行 WIP 编译错误阻塞（见 §7.3），非本任务引入。
5. **UI 挂载落地**：Android `ChatScreen.kt` 三处、桌面消息操作菜单一处的「待加 diff」（§6）需协调对应占用代理落地；本轮按红线未改。
6. **提交对账**：共享文件追加与 `Cargo.lock` 更新由上层统一 commit；本子代理未执行 git 写操作。

---

## 10. 完成矩阵（对照第二轮任务书）

| 任务书条目 | 状态 | 证据 |
|---|---|---|
| 复用 `HunyuanProvider` 作为唯一翻译实现，不另起第二套 | ✅ | `hunyuan.rs` 同步内核；`direct.rs` 仅路由/映射 |
| 三模式 `local_direct`(默认)/`server_proxy`/`off` | ✅ | `TranslationMode` + 五层入口 |
| 本地 consent + 简单限流 + 可区分错误态 | ✅ | `LocalConsent`/`LocalRateLimiter`/`DirectErrorCode`（21 个 direct 单测） |
| Android 进程内 FFI，Kotlin 不碰 token | ✅ 代码完成（bindgen 待重生成） | `crates/ffi/src/client/translation.rs`、`TranslationDirectClient.kt` |
| Windows Tauri Rust command，JS 不碰 token | ✅ 代码完成（本机缺 GTK 待 CI） | `ui/src-tauri/src/translate_local.rs` |
| 全离线测试 | ✅ | translation 55 passed/1 ignored；FFI 7 passed |
| 真实联网 example 一次成功 | ✅ | §7.2 真实译文 + 1422ms |
| 报告 `artifacts/agent-reports/translate-direct-report.md` | ✅ | 本文件 |
| 不跑 bindgen、不做 git 写操作 | ✅ | 全程未执行 |
| 不删 `server/src/ai_mount.rs`，默认链路 local_direct | ✅ | 文件保留、默认注入未改；客户端默认直连 |
| 无网诚实报错、无样例译文/空串假成功、无离线兜底 | ✅ | 单测 + TS/Compose 双重空结果拒绝 |
| UI/FFI 绑定生成与安装包重出 | ⛔ 父代理/CI | §9 |

---

## 11. 复现命令（隔离环境）

```sh
cd /home/user/Doubao/chats/38455306599034882/wt/prefill
export PATH="$HOME/.cargo/bin:$PATH"
export CARGO_TARGET_DIR=/home/user/.doubao/agent_mode/workspace/.sessions/38455306599034882/agents/s_000BV5yhk9g/target
export TMPDIR=/home/user/.doubao/agent_mode/workspace/.sessions/38455306599034882/agents/s_000BV5yhk9g/tmp
export OPENSSL_NO_VENDOR=1

cargo test -p wxlike-translation                 # 55 passed / 1 ignored
cargo test -p wxlike-ffi --test translation      # 7 passed
cargo fmt -p wxlike-translation
cargo clippy -p wxlike-translation --all-targets -- -D warnings
cargo run -p wxlike-translation --example direct_translate -- "Hello, world" zh-CN   # 需外网
# Tauri（需 Windows/GTK 工具链）：
cargo test --manifest-path ui/src-tauri/Cargo.toml --lib translate_local
```

> 本轮上传的多张微信风格截图（聊天分享卡片/输入栏、通讯录、我、服务/钱包/账单、以及后续 10+ 张参考图）仅用于确认入口在聊天消息操作区与设置页的视觉口径，**没有**精确的翻译 Sheet 设计稿；截图内容未写入代码或本报告正文。
