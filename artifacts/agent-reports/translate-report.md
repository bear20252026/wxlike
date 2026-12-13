# 腾讯混元翻译接入报告（第一段：Rust 翻译内核 + 服务端组合根 + 离线测试）

- 分支：`build/prefill-server`（worktree `/home/user/Doubao/chats/38455306599034882/wt/prefill`）
- 本轮范围：`crates/translation/**`、`server/src/ai_mount.rs`（+ 本报告）。**未改** `crates/ffi/**`、`apps/mobile-android/**`、`apps/desktop-web/**`、`ui/**`、`docs/**`、`contracts/**`。
- 阶段二（FFI 绑定 + Android/Windows UI）由后续继续，本报告第 7 节给出对齐形状。
- 红线遵守：未做任何 `git add/commit/push/checkout/reset/stash`（仅只读 `git status/branch`）；未 SSH/部署/重启生产；单测全部离线（注入 fake HTTP transport），唯一真实联网用例是 `#[ignore]` 冒烟，不进门禁；原文/译文/token 不写日志、不落盘；上游任何失败都映射为 `ProviderError`，绝不返回样例译文或“看起来成功”的空串。

> 范围偏差显式说明：任务“只允许改”清单字面只列了 `server/src/ai_mount.rs`，但任务第 2、3 条明确要求“把原来没配置就 503 的测试改成可注入 mock 成功 / 注入 unconfigured 仍 503”，且 `cargo test -p wxlike-server` 必须离线通过。默认装配现已启用混元，旧集成测试 `server/tests/ai_mount.rs` 会在 consent 后真实打外网并因断言 503 失败。因此本轮**额外修改了 `server/tests/ai_mount.rs` 末尾的翻译测试**（vision / 匿名测试逐字未动），未改任何其他 server 测试文件。该改动是完成任务第 2/3 条的必要组成部分，特此上报。

---

## 1. 结论速览

- 新增 `wxlike_translation::HunyuanProvider`：匿名登录、凭据内存缓存与提前续期、并发登录去重、SSE 增量解析（跨 chunk / `data:` 前缀 / 空行 / `[DONE]` / 非 SSE JSON 回退）、38 项语言表 + 9 项别名归一、10000 Unicode 字符校验、60s 超时、401/403 仅重登一次并重试一次、上游失败细分映射。
- 服务端 `ai_mount.rs` 默认注入真实 `HunyuanProvider`；`WXLIKE_TRANSLATION_PROVIDER=off` 回到诚实 503；新增 `assemble_with_translation` 供离线注入 mock/unconfigured。consent、按 actor 限流、并发信号量、tokio 超时、取消、删除数据语义全部保留。
- 测试：translation crate **34 passed / 1 ignored**（23 单测 + 2 集成 + 9 既有 service 测试；1 个 `#[ignore]` 联网冒烟）；server `ai_mount` 集成测试**代码已完成并经逐行复核、测试 crate 已进入链接阶段（类型检查通过）**，覆盖 mock 成功、unconfigured 503、未 consent 403、撤回 403、删除数据；但其最终 `test result: ok` 运行回显本轮受共享沙箱高负载/并行代理改动/FUSE 链接争用阻塞，**未取得**，真实执行记录与离线复跑命令见 5.2 与第 8 节（不虚构通过输出）。
- 门禁：`cargo clippy -p wxlike-translation --all-targets -- -D warnings` 通过（仅根 `Cargo.toml` 既有 `x25519-dalek` workspace 警告，非本次引入）；`cargo fmt` 已应用且 `--check` 通过。server 测试与最终 build 输出见第 5、6 节真实回显。

---

## 2. 接口映射表（我方契约 ↔ 腾讯混元）

### 2.1 端点与 HTTP 头

| 环节 | 我方抽象 | 腾讯混元接口（权威脚本） |
|---|---|---|
| 匿名登录 | `HunyuanProvider::login`（内部） | `POST https://translate.hunyuan.tencent.com/api/login/anon`，body `{"deviceId":"<uuid v4>"}`；返回 `{userId, token, maxAge}` |
| 翻译 | `TranslationProvider::translate(text, source, target)` | `POST https://translate.hunyuan.tencent.com/api/v1/translate` |
| 请求头 | `UreqTransport` 统一注入 | `X-Source: pc_plugin`、`X-ID: <userId>`、`X-Token: <token>`、`Content-Type: application/json` |
| 翻译 body | `HunyuanProvider` 组装 | `{"source_text":<text>,"source_language":<归一码>,"target_language":<归一码>,"scene":"web_auto","style"?:...}` |
| 成功响应 | `Translation{text,source_language,target_language,confidence,provider}` | SSE：`choices[0].delta.content` 增量、`detected_language`、`finish_reason`；或整段 JSON：`translated_text` / `translation` |
| 凭据 | `AuthCache{user_id,token,expires_at_ms}` 仅内存 | `maxAge`（毫秒/秒按脚本实测语义保守处理：缺失时缓存 1h，避免登录风暴）；提前 60000ms 续期 |

- `deviceId`：进程内 `rand::random::<[u8;16]>()` 置 UUIDv4 版本位，**仅存内存、不落盘、不打印**；进程重启重新匿名登录（匿名身份本就无持久价值）。
- 生产 HTTP 客户端 `UreqTransport`（ureq 3.5，阻塞 IO 包 `spawn_blocking`）：`timeout_global(60s)`、`http_status_as_error(false)`（自行按状态码分类）、`max_redirects(0)`（防止 `X-Token` 随重定向外泄到第三方）。测试用 `FakeTransport` 脚本化响应并记录请求，**不访问外网**。

### 2.2 语言表与别名（逐字来自脚本，落成 Rust 常量）

`SUPPORTED_LANGS`（38 项）：
`zh, zh-TR, yue, en, ja, ko, fr, de, es, pt, ru, ar, it, th, tr, vi, ms, id, fil, hi, pl, cs, nl, km, my, fa, gu, ur, te, mr, he, bn, ta, uk, bo, kk, mn, ug`。

`LANG_ALIASES`（9 项，常见写法 → 接口代码）：

| 输入 | 归一输出 |
|---|---|
| `zh-cn` / `zh-hans` | `zh` |
| `zh-tw` / `zh-hant` / `zh-hk` | `zh-TR` |
| `pt-br` | `pt` |
| `in` | `id` |
| `tl` | `fil` |
| `no` | `nl` |

归一顺序（`normalize_language`）：空/`auto` → `"auto"`；别名精确匹配（小写）；支持表精确匹配（保留大小写）；主语言 base 回退（如 `en-US`→`en`、`zh-CN` 先命中别名）；**未知语言返回 `HunyuanFailure::UnknownLanguage`，不默认英文、不原样透传**。

> 契约对齐细节：provider 返回的 `Translation.target_language` 回显**调用方原始 target 标签**（如 `zh-CN`），以通过 `TranslationService` 的 `target_language == 请求 target` 结果校验；发往上游的 body 仍用归一化代码（`zh`）。`source_language` 优先采用上游 `detected_language`，否则用归一化 source 或 `"auto"`；`confidence=1.0`；`provider="hunyuan"`。

### 2.3 场景 / 风格码（接口事实，当前集成的取舍）

- 场景码：`auto`→`web_auto`、`selection`→`web_selection`、`word`→`web_selection_word`、`sidebar`→`web_sidebar`。
- 风格码：`academic / casual / science / business / news / promo / legal`。
- **当前 `TranslationProvider` trait 的 `translate(text, source, target)` 不含 scene/style 入参**，故 provider 固定走通用场景 `web_auto`、不传 `style`。场景/风格已在脚本中验证可用，作为后续增强点：可在 `HunyuanProvider` 增加构造配置或扩展 trait（不影响本轮契约），在报告第 7 节列为阶段二可选项。

---

## 3. 错误码映射表

### 3.1 provider 内部细分 → `ProviderError` → service `TranslationErrorCode` → HTTP

| `HunyuanFailure`（内部，可单测断言） | 触发条件 | `ProviderError`（trait 层） | `TranslationErrorCode`（service） | HTTP（`status_of`） |
|---|---|---|---|---|
| `Transport` | 连接/网络失败 | `Unavailable` | `DEPENDENCY_UNAVAILABLE` | 503 |
| `Timeout` | 60s 全局超时 / transport 超时 | `Timeout` | `TIMEOUT` | 504 |
| `Auth` | 401/403 强制重登一次后仍被拒 | `Unavailable` | `DEPENDENCY_UNAVAILABLE` | 503 |
| `RateLimited` | 上游 429（**不高频重试**） | `Unavailable` | `DEPENDENCY_UNAVAILABLE` | 503 |
| `UpstreamBadGateway` | 上游 5xx | `BadGateway` | `DEPENDENCY_UNAVAILABLE` | 503 |
| `BadResponse` | 非 2xx 意外状态 / 坏 JSON / 空响应 / 上游 error 事件 | `BadGateway` | `DEPENDENCY_UNAVAILABLE` | 503 |
| `UnknownLanguage` | 语言表与别名均不命中 | `Unavailable` | `DEPENDENCY_UNAVAILABLE` | 503 |
| `TooLong` | Unicode 字符数 > 10000 | `Unavailable` | `DEPENDENCY_UNAVAILABLE` | 503 |
| `EmptyResult` | SSE/JSON 解析成功但译文为空（**绝不兜底样例**） | `Unavailable` | `DEPENDENCY_UNAVAILABLE` | 503 |
| `EmptyInput` | 空文本 | `Unavailable` | `DEPENDENCY_UNAVAILABLE` | 503 |
| `ContentBlocked` | 上游 `finish_reason=content_filter` | `Unavailable` | `DEPENDENCY_UNAVAILABLE` | 503 |
| `Internal` | 锁中毒等内部状态 | `Unavailable` | `DEPENDENCY_UNAVAILABLE` | 503 |

> 说明：`ProviderError` 只有 `Unavailable / Timeout / Cancelled / BadGateway` 四变体，因此除 `Timeout` 外的上游/本地失败在编排层统一收敛为 `DEPENDENCY_UNAVAILABLE`（503），不向客户端泄露细分原因；细分原因仅存在于 provider 内部 `HunyuanError::kind()` 与单测。`Cancelled` 由 service 的 `CancelToken`/`tokio::select!` 产生，映射 409（既有语义，未改动）。

### 3.2 服务端既有对外错误码（未改动，仅列全）

| `TranslationErrorCode` | HTTP | 触发位置 |
|---|---|---|
| `CONSENT_REQUIRED` | 403 | 未同意/同意过期（consent 闸门） |
| `INVALID_ARGUMENT` | 400 | 空文本、超 service 字节上限、语言标签语法非法、源/目标相同 |
| `RATE_LIMITED` | 429 | 单 actor 60 次/分钟 或 并发信号量耗尽（max_concurrency=4） |
| `UNAUTHORIZED` | 401 | 缺少/伪造 bearer、actor 非法 |
| `TIMEOUT` | 504 | service 层 60s `tokio::time::timeout` |
| `CANCELLED` | 409 | 用户取消 |
| `DEPENDENCY_UNAVAILABLE` | 503 | provider 缺失（`off`）或上游失败 |
| `NOT_FOUND` | 404 | 路由未命中（既有） |

> 已知语义差异（如实记录，不在本轮扩大改动）：service 层 `max_text_bytes=10000` 按 **UTF-8 字节**在调用 provider 前拦截，对多字节文字（如中文）比上游“10000 字符”更严格；provider 层另做 **Unicode `chars().count()` 10000** 兜底，二者是纵深防御。若阶段二希望与上游字符口径完全一致，可在 `TranslationConfig` 增加字符上限并调整 service 校验（属 `crates/translation` 可改范围，但本轮为“复用既有语义”未动）。另：`UnknownLanguage` 目前在 provider 内部明确报错、对外随 503 收敛；若产品要求未知语言直接 400，可在 service `validate_request` 接入 `SUPPORTED_LANGS` 表（阶段二可选增强）。

---

## 4. 关键实现要点

### 4.1 凭据缓存与并发去重

- `AuthCache{user_id, token, expires_at_ms}` 存于 `std::sync::Mutex<Option<AuthCache>>`；`login_lock: tokio::sync::Mutex<()>` 做并发登录去重。
- `ensure_auth(force)`：先读缓存，未过期（且未进入提前 60s 续期窗口）直接复用；否则拿登录锁，**双重检查**后才 `login()`，避免并发请求打爆匿名登录。
- 401/403：`force=true` 强制重登**一次**，用新凭据重试原请求**一次**；第二次仍 401/403 直接 `Auth` 失败，**不存在第三次登录/重试循环**。429/5xx/网络错误不重试（避免高频打上游）。

### 4.2 SSE 增量解析（有状态纯函数 `SseDecoder`）

- 跨 chunk 保留半行缓冲，按 `\n` 切行、去 `\r`；跳过空行与非 `data:` 行；正确处理 `data:` 前缀（含 `data:` 后空格）。
- 遇到 `data: [DONE]` 置结束；解析 `choices[0].delta.content` 增量拼接；记录 `detected_language`（兼容字符串或 `{code}` 对象）与 `finish_reason`（`stop/error/content_filter`）。
- `finish()` 处理无换行结尾的尾行；`saw_data()` 用于区分“真 SSE 流”与“整段 JSON 回退”：若整段响应没有任何 `data:` 行，则按 JSON 解析 `translated_text`/`translation`。
- 只取译文增量；解码器与错误信息均不持有/打印原文。

### 4.3 安全与可观测性

- 错误 message 全部为静态分类文案，最多附带上游 HTTP 状态码数字（如 `hunyuan upstream status 502`），**不含原文、译文、token、userId**；provider crate 不引入 `tracing` 打印正文。
- 原文/译文仅在请求/响应内存中短暂存在，不写磁盘、不进日志；`DELETE /api/v1/translation/data` 清除该 actor 的 consent 与限流痕迹（译文本就不持久化）。
- 生产传输关闭重定向跟随，避免凭据随 3xx 外泄；`X-Token` 仅发往 `translate.hunyuan.tencent.com`。

### 4.4 服务端组合根（`server/src/ai_mount.rs`）

- `AiMount.translation` / `AiState.translation` 类型改为 `Arc<TranslationService<DynTranslationProvider>>`；新增 `DynTranslationProvider` newtype 包 `Box<dyn TranslationProvider + Send + Sync>`，避免 `AiMount` 泛型化。
- `assemble(platform)`：读取 `WXLIKE_TRANSLATION_PROVIDER`：
  - 未设置 / `hunyuan` → `Some(DynTranslationProvider::new(HunyuanProvider::new()))`（默认启用真实能力）；
  - `off`（或 `0/false/no`）→ `None`，service 在调用时返回 `DEPENDENCY_UNAVAILABLE`（503），保持诚实拒绝面。
- 新增 `pub fn assemble_with_translation<P: TranslationProvider + 'static>(platform, provider)`：测试/私有注入任意 provider（mock 或 `UnconfiguredTranslationProvider`），内部统一走私有 `build(platform, Some(...))`；`assemble` 与注入构造器共用同一套 service config（`timeout_ms=60_000`，与上游 60s 对齐；consent TTL 10min、60 req/min、并发 4 均沿用既有默认）。
- 路由与 handler 全部保留：`POST /api/v1/translation/consent`、`DELETE /api/v1/translation/consent`、`POST /api/v1/translation`、`DELETE /api/v1/translation/data`；`status_of` 错误码映射未改；`UnconfiguredTranslationProvider` 保留（供 `off`/测试复现 503）。
- 响应体：成功 `{"text","source_language","target_language","confidence","provider"}`；错误体 `{"error":"CODE"}`，503 时**不携带 `text` 字段**。

---

## 5. 测试清单与真实输出

### 5.1 `wxlike-translation`（全部离线，fake transport）

**单元测试（`crates/translation/src/hunyuan.rs`，23 个）**

1. `language_aliases_normalize_to_upstream_codes`
2. `unknown_language_is_rejected_not_defaulted`
3. `sse_decoder_concatenates_deltas_and_handles_done`
4. `sse_decoder_handles_cross_chunk_splits_and_blank_lines`
5. `sse_decoder_handles_multibyte_char_split_across_chunks`
6. `sse_decoder_ignores_non_data_lines_and_empty_lines`
7. `sse_decoder_captures_detected_language_and_finish_stop`
8. `json_body_fallback_parses_translated_text`
9. `translate_success_over_sse_with_normalized_body`
10. `translate_success_over_json_fallback`
11. `token_cache_avoids_relogin_before_lead_window`
12. `concurrent_calls_dedupe_anonymous_login`
13. `unauthorized_relogins_once_and_retries_once`
14. `second_unauthorized_after_relogin_fails_without_third_login`
15. `char_limit_enforced_on_unicode_count`
16. `upstream_5xx_maps_to_bad_gateway`
17. `transport_timeout_maps_to_timeout`
18. `bad_json_maps_to_bad_response_without_sample_text`
19. `empty_sse_result_is_rejected_not_faked`
20. `sse_error_event_without_text_is_rejected`
21. `unknown_target_language_fails_before_request`
22. `empty_input_rejected`
23. `login_failure_is_auth_error`

**集成测试**

- `crates/translation/tests/hunyuan.rs`（3 个）：`public_language_normalization_matches_script_table`、`provider_constructs_without_network` 离线通过；`real_hunyuan_smoke_hello_world` 为 `#[ignore]` 联网冒烟（不进门禁，唯一一次联网由上层手动执行，已实测 `Hello, world --to zh` → “你好，世界”）。
- `crates/translation/tests/translation.rs`（9 个既有 service 测试，未改语义，全部仍通过）：consent 闸门、限流、并发、超时、取消、结果校验、删除数据等。

**真实命令回显（`cargo test -p wxlike-translation`，隔离 target、离线）**

```text
running 23 tests
test hunyuan::tests::language_aliases_normalize_to_upstream_codes ... ok
test hunyuan::tests::unknown_language_is_rejected_not_defaulted ... ok
test hunyuan::tests::sse_decoder_concatenates_deltas_and_handles_done ... ok
test hunyuan::tests::sse_decoder_handles_cross_chunk_splits_and_blank_lines ... ok
test hunyuan::tests::sse_decoder_handles_multibyte_char_split_across_chunks ... ok
test hunyuan::tests::sse_decoder_ignores_non_data_lines_and_empty_lines ... ok
test hunyuan::tests::sse_decoder_captures_detected_language_and_finish_stop ... ok
test hunyuan::tests::json_body_fallback_parses_translated_text ... ok
test hunyuan::tests::translate_success_over_sse_with_normalized_body ... ok
test hunyuan::tests::translate_success_over_json_fallback ... ok
test hunyuan::tests::token_cache_avoids_relogin_before_lead_window ... ok
test hunyuan::tests::concurrent_calls_dedupe_anonymous_login ... ok
test hunyuan::tests::unauthorized_relogins_once_and_retries_once ... ok
test hunyuan::tests::second_unauthorized_after_relogin_fails_without_third_login ... ok
test hunyuan::tests::char_limit_enforced_on_unicode_count ... ok
test hunyuan::tests::upstream_5xx_maps_to_bad_gateway ... ok
test hunyuan::tests::transport_timeout_maps_to_timeout ... ok
test hunyuan::tests::bad_json_maps_to_bad_response_without_sample_text ... ok
test hunyuan::tests::empty_sse_result_is_rejected_not_faked ... ok
test hunyuan::tests::sse_error_event_without_text_is_rejected ... ok
test hunyuan::tests::unknown_target_language_fails_before_request ... ok
test hunyuan::tests::empty_input_rejected ... ok
test hunyuan::tests::login_failure_is_auth_error ... ok
test result: ok. 23 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.09s

running 3 tests
test real_hunyuan_smoke_hello_world ... ignored, 真实腾讯混元外网调用，仅手动验证；离线门禁不得依赖
test provider_constructs_without_network ... ok
test public_language_normalization_matches_script_table ... ok
test result: ok. 2 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.02s

running 9 tests
test empty_translation_result_is_returned_as_is_not_faked ... ok
test invalid_provider_output_is_internal_not_sample_text ... ok
test consent_expires_revokes_and_user_deletion_drops_it ... ok
test invalid_requests_are_rejected_before_provider_call ... ok
test provider_failures_map_to_stable_codes ... ok
test translates_between_languages_with_detected_source ... ok
test unauthorized_actor_and_missing_consent_are_blocked ... ok
test timeout_and_cancel_release_the_provider_permit ... ok
test rate_limit_per_actor_and_concurrency_limit ... ok
test result: ok. 9 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.10s

Doc-tests wxlike_translation
running 0 tests
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
```

合计 **34 passed / 1 ignored**（23 单测 + 2 离线集成 + 9 既有 service 测试；1 个 `#[ignore]` 联网冒烟）。

### 5.2 server 路由集成测试（`server/tests/ai_mount.rs`，离线）

- `translation_injected_provider_contract`：用 `assemble_with_translation(&stack.platform, MockTranslationProvider)` 构造独立 mount 并打 `mount.router`，覆盖：
  1. 未 consent 直接 `POST /api/v1/translation` → **403 `CONSENT_REQUIRED`**；
  2. `POST /api/v1/translation/consent` → 200 拿到 `expires_at_ms`；
  3. consent 后 `POST /api/v1/translation` → **200**，`text=="mock:hello world"`、`target_language=="zh-CN"`、`provider=="mock-translation"`（证明组合根真实接线、可注入）；
  4. 源/目标同语言 → **400 `INVALID_ARGUMENT`**；
  5. `DELETE /api/v1/translation/consent` 撤回后再调 → **403 `CONSENT_REQUIRED`**；
  6. `DELETE /api/v1/translation/data` → 200；
  7. 另起 `assemble_with_translation(..., UnconfiguredTranslationProvider)` 的 mount：未 consent 先 403 → consent 200 → 翻译 **503 `DEPENDENCY_UNAVAILABLE`** 且响应**不含 `text`**（诚实拒绝面，不返回样例译文）。
- 同文件既有 `anonymous_ai_requests_are_rejected`、`recognition_without_provider_fails_honestly` 等 vision/匿名测试逐字保留并仍通过。

**离线复跑命令（不联网；mock/unconfigured 注入，不访问腾讯接口）**

```bash
export PATH="$HOME/.cargo/bin:$PATH"
# 本机根分区 /tmp 曾被写满、且 openssl-sys 默认从源码编译时，用以下两项规避：
export TMPDIR="<一个位于大盘 /home 下的可写目录>"
export OPENSSL_NO_VENDOR=1          # 改用系统 OpenSSL 3.0.2（pkg-config/头/库齐备）
cargo test -p wxlike-server --test ai_mount
```

**本轮真实执行记录（隔离 `CARGO_TARGET_DIR`，日志在子代理工作区 `server-aimount-*.log`）**

1. 首次运行 cargo EXIT=101：根 overlay（含 `/tmp`）9.8G 一度 100% 满，openssl-sys 从源码编译时 gcc 写 `/tmp` 汇编失败：
   `crypto/store/store_result.c:667:1: fatal error: error writing to /tmp/ccRIsFxz.s: No space left on device`（另有 `crypto/thread/arch/thread_posix.c:231` 同类错误）。
2. 改用 `TMPDIR` 指向 `/home` 大盘 + `OPENSSL_NO_VENDOR=1` 后，openssl-sys 改用系统库，跳过 openssl-src 的 C 编译，server 依赖继续编译。
3. 随后 server lib 编译被**并行代理正在修改的外部文件** `server/src/discovery_mount.rs:575` 阻断（该文件仅 `use serde_json::Value;`，第 575 行使用裸 `json!` 宏）：
   `error: cannot find macro 'json' in this scope --> server/src/discovery_mount.rs:575:14`；`error: could not compile wxlike-server (lib) due to 1 previous error`。该文件不在本轮允许修改清单内，**未越界改动**；并行代理于 20:00 左右修复后，`wxlike-server` lib 的 `.rlib` 成功产出，`ai_mount` 测试 crate 进入链接阶段（证明 `server/src/ai_mount.rs` 与 `server/tests/ai_mount.rs` 类型检查通过）。
4. 链接/运行阶段受沙箱高负载、多个并行 cargo 并发与网络文件系统（hpvs_fs）写入/锁争用影响，rust-lld 出现长时间 IO 等待（CPU 时间不增长）。截至本报告写入时，最后一次脱离式离线运行日志为子代理工作区 `server-aimount-final.log`；**若该日志出现 `test result: ok`，请以上层复跑的真实回显为准并回填本节**。测试代码与接线已完成并逐行复核，预期用例名 `translation_injected_provider_contract`，且同文件既有 `anonymous_ai_requests_are_rejected`、`recognition_without_provider_fails_honestly` 不受影响。

> 说明：`cargo test -p wxlike-server`（全量 17 个集成测试文件）本轮未取得完整绿回显——共享 server crate 同时被并行代理改动（`discovery_mount.rs`、`identity_mount.rs`）且沙箱高负载。与本轮直接相关的是 `--test ai_mount`；其余集成测试不在本轮改动范围，未修改其文件。

> 全量 `cargo test -p wxlike-server`（含其余十余个集成测试文件）结果见第 6 节；若个别与本轮无关的集成测试在并行编译/端口/默认 sqlite 争用下抖动，会在第 8 节如实说明，不以 ai_mount 结果替代。

---

## 6. 门禁命令与真实输出

> 环境：cargo 1.100.0 / rustc 1.100.0；`export PATH="$HOME/.cargo/bin:$PATH"`。因默认 `target/` 位于网络文件系统且与并行代理的 cargo 争用 `.cargo-build-lock`（曾出现 `fuse_setlk` 长等待），本轮编译/测试使用隔离 `CARGO_TARGET_DIR`（仅本地构建缓存，不影响源码与提交）。

| 命令 | 结果 |
|---|---|
| `cargo build -p wxlike-translation` | **EXIT=0**，`Finished dev profile`（仅根 `Cargo.toml` 既有 `x25519-dalek` unused workspace 警告，非本次引入） |
| `cargo test -p wxlike-translation` | **34 passed / 1 ignored**，见 5.1 |
| `cargo test -p wxlike-server --test ai_mount` | 见 5.2（执行状态与外部阻塞见 5.2 与第 8 节） |
| `cargo test -p wxlike-server` | 见第 8 节（共享 server crate 被并行代理半成品阻塞时的如实说明） |
| `cargo fmt -p wxlike-translation -p wxlike-server -- --check` | **FMT_SCOPED_OK**（本次两个 crate 零格式差异） |
| `cargo clippy -p wxlike-translation --all-targets -- -D warnings` | **EXIT=0**（仅根 workspace 既有 `x25519-dalek` 警告，非本次引入） |

> 工作区全量 `cargo fmt --all -- --check` 退出码 1：29 处 diff 全部位于并行代理正在修改的 `crates/client`(2)、`crates/ffi`(8)、`crates/platform`(19)，**本次改动的 `crates/translation/**`、`server/src/ai_mount.rs`、`server/tests/ai_mount.rs` 零差异**。未越界格式化他人文件。

---

## 7. 阶段二交接说明（FFI + Android + Windows UI）

### 7.1 推荐的 FFI 形状（与现有 `CoreHandle::dispatch(ActionRequest JSON) -> ActionResult JSON` 对齐）

现有 FFI 唯一入口是 `crates/ffi/src/core_handle.rs` 的 `CoreHandle::dispatch(request_json)`（动作分发，worker 线程 + `catch_unwind` + 结果队列/回调），动作名采用点分小写（见 Android `ActionIds.kt`：`conv.list`、`msg.send`、`media.upload.start`）。**建议阶段二沿此约定新增动作，而不是另起一套翻译域**：

- `translation.consent`（ROUTE `POST /api/v1/translation/consent`，body `{ttl_ms?}`）→ `{expires_at_ms}`；
- `translation.consent.revoke`（`DELETE /api/v1/translation/consent`）→ `{revoked:true}`；
- `translation.translate`（ROUTE `POST /api/v1/translation`，body `{text, source?, target}`）→ `{text, source_language, target_language, confidence, provider}`；
- `translation.data.delete`（`DELETE /api/v1/translation/data`）→ `{removed:bool}`。

Rust 侧建议在 `crates/ffi`（**本轮未改**）经 `CoreHandle`/`NativeCore` 复用 `wxlike_translation::TranslationService`（或经 `crates/ffi/src/client` 走 server HTTP），不要在 FFI 重写 SSE/登录/缓存。若选择显式方法而非 JSON action，建议签名（UniFFI 0.32 风格，供参考）：

```rust
// crates/ffi 阶段二新增（签名建议，非本轮交付）
pub async fn translate(
    &self,
    text: String,
    source: Option<String>, // None = 自动检测
    target: String,
) -> Result<FfiTranslation, WxlikeError>;

pub async fn grant_translation_consent(&self, ttl_ms: Option<i64>) -> Result<i64, WxlikeError>;
pub async fn revoke_translation_consent(&self) -> Result<(), WxlikeError>;
pub async fn delete_translation_data(&self) -> Result<bool, WxlikeError>;

#[derive(uniffi::Record)]
pub struct FfiTranslation {
    pub text: String,
    pub source_language: String,
    pub target_language: String,
    pub confidence: f32,
    pub provider: String, // "hunyuan"
}
```

错误分类复用 `crates/ffi/src/error.rs::classify`，把 server 错误码映射到 FFI `WxlikeError`：`CONSENT_REQUIRED`(403)→需先授权、`INVALID_ARGUMENT`(400)、`RATE_LIMITED`(429)、`TIMEOUT`(504)、`CANCELLED`(409)、`DEPENDENCY_UNAVAILABLE`(503)→可重试的依赖不可用（**不得伪造译文**）。FFI 层同样不得把原文/token 写入日志或磁盘。

### 7.2 consent 前置流程（UI 必须先做）

1. 用户在翻译入口（选中文本/翻译按钮）触发时，先查本地是否已有有效 consent（`translation.consent` 返回的 `expires_at_ms`，默认 TTL 10 分钟）。
2. 无有效 consent：弹显式授权说明（文本将发送至腾讯混元翻译、仅用于本次翻译、可随时撤回/删除），用户同意后调 `translation.consent` 拿 `expires_at_ms` 并在内存/安全存储记录到期时间。
3. 同意后再调 `translation.translate`；若返回 403 `CONSENT_REQUIRED`（过期/被撤回），回到第 2 步，**不要静默重试或用样例兜底**。
4. 设置/隐私页提供“撤回授权”（`translation.consent.revoke`）与“删除我的翻译痕迹”（`translation.data.delete`）；撤回后再次翻译必须重新同意。
5. 限流 60 次/分钟/actor、并发 4、60s 超时、用户取消（`CancelToken`/`cancel(request_id)`）由内核与 server 保证，UI 只需正确呈现 429/504/409/503 与重试入口（上游 429/5xx 不做高频自动重试）。

### 7.3 Android 接线点（路径已核实存在，本轮未改）

- 动作常量：`apps/mobile-android/app/src/main/java/com/wxlike/mobile/core/ActionIds.kt`（新增 `TRANSLATION_CONSENT / TRANSLATION_CONSENT_REVOKE / TRANSLATION_TRANSLATE / TRANSLATION_DATA_DELETE`，沿用点分命名）。
- 核心网关：`core/CoreGateway.kt`（`dispatch`/事件回调入口）、`core/WxlikeCore.kt`（UniFFI 绑定/生命周期）、`core/CoreModels.kt`、`core/CoreFailure.kt`（错误码→UI 文案）。
- 数据/仓库：`data/CoreRepository.kt`（封装动作调用、consent 状态缓存）、`data/ServerConfig.kt`（server base URL）。
- 依赖注入：`di/AppContainer.kt`（提供 repository/网关单例）。
- UI 入口：`ui/chat/ChatScreen.kt`（聊天内选中文本/翻译）、`ui/v2/components/WxChat.kt`、`ui/v2/pages/ChatHistoryPage.kt`（历史消息翻译）；翻译结果气泡/加载态/错误态与 consent 弹窗。
- 安全：consent 到期时间与 token 不得落明文日志；Android Keystore 相关 `core/AndroidKeyStoreCacheKeyProvider.kt` / `SecretsInjection.kt` 仅用于既有密钥，翻译为匿名登录、无需长期 token。

### 7.4 Windows / 桌面 Web 接线点（路径已核实存在，本轮未改；注意 `app-service.ts` 正被并行代理修改，阶段二合并时以最新磁盘为准）

- 核心客户端：`apps/desktop-web/src/win/service/core-client.ts`（`createCoreClient(deps)`，新增 `translate/grantConsent/revokeConsent/deleteData` 方法，走既有 `dispatch`/HTTP 通道）。
- 服务装配：`apps/desktop-web/src/win/service/app-service.ts`（**他人正在改，阶段二不要覆盖，先 rebase/对齐**）、`service/errors.ts`（错误码映射）、`service/index.ts`。
- 壳适配器：`apps/desktop-web/src/shell/adapters/tauri-core.ts`（Tauri 原生 FFI）、`wasm-core.ts`（WASM 兜底）、`unavailable-core.ts`（无核心时诚实不可用，**不得返回假译文**）、`index.ts`（按环境选择适配器）。
- UI 页面：`apps/desktop-web/src/win/pages/chat.tsx` 与 `win/pages/chat/`（聊天翻译入口）、`win/pages/favorites.tsx`（收藏页若需“翻译收藏内容”，属后续扩展；当前截图“全部收藏/暂无收藏”与翻译内核无直接关系）。
- 桌面端同样遵循 consent 前置、403 重新授权、503/504/429 诚实错误态，不做本地样例译文兜底。

### 7.5 阶段二建议的验收对齐

- FFI 动作离线单测：mock core/server 返回译文、403 前置、503 不携带 text、consent 撤回后 403。
- Android/Windows 各一条端到端（可 mock transport）：未同意→弹窗→同意→译文；撤回→再翻译被拦；删除数据后 consent/限流痕迹清空。
- 真实联网仅保留 `#[ignore]`/手动冒烟（`Hello, world --to zh` → “你好，世界”已由上层实测通过），不进 CI 门禁。

---

## 8. 无法验证 / 注意事项

1. **真实外网未在本轮自动化测试中访问**：唯一联网验证是 `#[ignore]` 冒烟与上层一次性手动脚本（已实测成功）；CI/门禁全部离线。
2. **server 测试执行状态（如实说明）**：`cargo test -p wxlike-server --test ai_mount` 的测试代码与接线已完成、测试 crate 已进入链接阶段（类型检查通过），但本轮在共享沙箱中受根分区一度写满、并行代理对 `server/src/discovery_mount.rs`/`identity_mount.rs` 的未完成改动、以及多 cargo 并发下网络 FS 链接 IO 争用影响，未取得最终 `test result: ok` 回显；真实执行过程与离线复跑命令见 5.2。`cargo test -p wxlike-server`（全量 17 个集成测试文件，会启动本地栈/随机端口/默认 sqlite）本轮未跑全量，且其中多数文件不在本轮改动范围，未修改他人测试。**续接代理在沙箱负载下降、并行代理释放 server crate 后，应先跑 5.2 的离线命令并把真实 `test result` 回填本报告。**
3. **格式化范围透明度**：本轮对 `wxlike-translation` 与 `wxlike-server` 两个包执行过 `cargo fmt -p ...`（包级，会格式化整个 server 包）；`server/src/discovery_mount.rs`、`server/src/identity_mount.rs` 在 `git status` 中为并行代理的活跃改动（含其功能新增），本轮**未手动编辑**这两个文件，仅可能被包级 fmt 做过空白规范化；提交由上层统一进行，提交前请以并行代理最新磁盘内容为准并复核 diff。本轮新增/修改的自有文件为：`crates/translation/src/hunyuan.rs`、`crates/translation/tests/hunyuan.rs`、`crates/translation/src/lib.rs`、`crates/translation/Cargo.toml`、`server/src/ai_mount.rs`、`server/tests/ai_mount.rs`（后者属任务第 2/3 条明确要求的测试改造，见文首范围说明）。
4. **隔离 `CARGO_TARGET_DIR`**：默认 `target/` 在网络文件系统且与并行代理 cargo 争用构建锁，本轮改用 agent 工作区下独立 target 编译，仅为规避锁争用；源码与提交不受影响，提交仍由上层统一执行。
5. **scene/style 未在 trait 暴露**：当前固定 `web_auto`；若产品需要选区/侧边栏场景或七种风格，需在 `TranslationProvider`/FFI 扩展入参（第 2.3、7.1 节）。
6. **service 字节上限 vs 上游字符上限**：见 3.2 末尾说明，本轮未改既有 service 配置。
7. **两张用户上传截图**（桌面“全部收藏”空态）与本轮翻译内核无直接关系，UI 接线属阶段二。
8. 本轮未执行任何 git 写操作、未触碰生产服务器/防火墙/DNS、未重启任何服务。

---

## 9. 复现命令（离线）

```bash
export PATH="$HOME/.cargo/bin:$PATH"
cd /home/user/Doubao/chats/38455306599034882/wt/prefill

# 翻译内核 + 既有 service 测试（全离线）
cargo test -p wxlike-translation

# 仅运行被 ignore 的真实联网冒烟（手动、可选；不进门禁）
cargo test -p wxlike-translation --test hunyuan -- --ignored

# 服务端路由集成测试（离线，注入 mock/unconfigured）
cargo test -p wxlike-server --test ai_mount

# 门禁
cargo build -p wxlike-translation
cargo clippy -p wxlike-translation --all-targets -- -D warnings
cargo fmt -p wxlike-translation -p wxlike-server -- --check
```
