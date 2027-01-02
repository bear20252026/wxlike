# Kotlin 逻辑层 burn-down 台账（2026-12-19，第二波 android 线）

- 基线：`origin/main` = `b811bad`（2026-12-19 实测；worktree `wt/up-android-boundary`，分支 `up-android-boundary`）。
- 范围：`apps/mobile-android/app/src/main/**/*.kt`（生产）与 `app/src/test/**/*.kt`（测试单列）。
- 目的：把任务书所称"196 KB Kotlin 逻辑层"与仓内实测对账，并对**存量** Kotlin 逻辑逐文件分级（迁 / 留 / 待定），作为后续 android/core 线按域串行下沉 Rust 的台账。**本文件只做台账与分级，不重写、不迁移任何 Kotlin 代码。**
- 关联：`docs/architecture/17-native-shell-boundary.md`（原生壳边界与守卫）、`scripts/check-native-shell.py`（新增越界前向硬闸）、PR #596 `apps/mobile-android/UPGRADE-LEDGER.md`（第一波升级台账，截至本 PR 尚未合入 `b811bad`，仅作参考）、`docs/architecture/12-code-map-and-boundaries.md`（D5/D6/R1/R2）。
- 时点注记（2026-12-30 B3 收口）：本台账为 2026-12-19 存量分级快照；其中 `EncryptedSessionStore.kt` 等旧壳侧凭据路径已在 B3 删除，当前移动端只保留 Rust `Secrets` seam 一条路径，文件内分级结论不代表现状。

---

## 1. 结论先行："196 KB" 未复现，按可复现口径重算

- 任务书旧前提"全仓仅 2 个 `.kt`、无 Compose、7 个 Kotlin 逻辑文件不存在"在第一波（PR #596）已被实测推翻：活跃工程是原生 Kotlin + Compose 的 `apps/mobile-android/`。
- 第一波点名的 **7 个会话/数据文件在 `b811bad` 精确复现合计 67,347 字节 / 1,461 行**（与 PR #596 记录一致；注意 `CoreRepository.kt` 位于 `data/` 而非 `core/data/`）：

| 文件（相对 `apps/mobile-android/app/src/main/java/com/wxlike/mobile/`） | 字节 | 行 |
|---|---:|---:|
| `data/CoreRepository.kt` | 20,658 | 487 |
| `core/session/SessionRefreshCoordinator.kt` | 13,937 | 271 |
| `core/session/SessionRestoreCoordinator.kt` | 8,616 | 154 |
| `core/session/SessionCredentialCodec.kt` | 7,014 | 165 |
| `core/session/AndroidKeyStoreSessionCrypto.kt` | 6,220 | 138 |
| `core/session/HttpSessionRefreshGateway.kt` | 5,899 | 130 |
| `core/session/EncryptedSessionStore.kt` | 5,003 | 116 |
| **合计** | **67,347** | **1,461** |

- `apps/mobile-android` 全部受跟踪 `.kt`：**260 个 = main 218 + test 42，合计 1,641,813 字节 / 38,571 行**（main 1,404,474 B / 32,771 L；test 237,339 B / 5,800 L）。
- **"196 KB" 口径核对**：196 KiB = 200,704 B，196 KB（十进制）= 196,000 B。下列可复现口径**没有一个精确等于 196 KB**：

| 口径 | 文件数 | 字节 | KiB | 行 |
|---|---:|---:|---:|---:|
| L1 非 UI 壳逻辑 = `core/`（含 `core/session/`）+ `data/` + `di/` | 40 | 207,350 | 202.5 | 4,620 |
| L1 去掉 `di/`（core+session+data） | 39 | 189,724 | 185.3 | 4,269 |
| L2 = L1 + `ui/v2/domain/`（UI 内领域逻辑） | 55 | 249,515 | 243.7 | 5,596 |
| L2 + `ui/v2/data/`（UI 仓储适配器） | 61 | 263,381 | 257.2 | 5,917 |
| 全部 main 源码 | 218 | 1,404,474 | 1,371.6 | 32,771 |
| main + test | 260 | 1,641,813 | 1,603.4 | 38,571 |

**结论：未复现"196 KB Kotlin 逻辑层"这一精确数字。** 最接近的可复现口径是 `core+session+data` = 189,724 B（185.3 KiB）与 L1 = 207,350 B（202.5 KiB），均不等于 196,000/200,704 B；仓内 `docs/` 与项目根审计文档也检索不到"196 KB"出处。该数字可能来自更早快照（`b811bad` 之前 `#593`/`#595` 等已合入提交改变了体量）或未注明的子集口径。**本台账以 `b811bad` 实测字节/行为准**，并建议后续引用一律带口径（L1/L2/是否含 test）。

---

## 2. 分层口径与方法

- **层级定义**（按包前缀，相对 `app/src/main/java/com/wxlike/mobile/`）：
  - `core`：`core/*.kt`（FFI 客户端生命周期、错误分类）。
  - `session`：`core/session/**`（会话刷新/恢复/加密/传输）。
  - `data`：`data/**`（FFI 仓储、mapper、媒体、配置、UI 偏好适配）。
  - `di`：`di/**`（手工组合根 `AppContainer`，D2 不引入 Hilt）。
  - `ui-domain`：`ui/v2/domain/**`（UI 内领域模型/仓库接口/少量策略与状态机）。
  - `ui-adapter`：`ui/v2/data/**`（UI 层仓储适配器，委托 `data/`）。
  - `ui`：其余 `ui/**`（Compose 页面/组件/导航/主题/分享/语音）。
  - `app-root`：`MainActivity.kt`、`WxlikeApp.kt`。
- **下沉候选度**（建议，非已决定的迁移指令）：
  - **迁**：业务策略 / 权威校验 / 状态机 / 编排，按 17 号文档原则应归 Rust（`crates/ffi` + `crates/*`），Kotlin 仅留 FFI 驱动与投影。
  - **留**：OS 集成、FFI→UI 模型映射（mapper）、DI 组合根、呈现模型/接口、薄适配器。
  - **待定**：依赖 rust/core 线节奏或需先确认 Rust 侧是否已有等价能力（如编解码、哈希、上传编排、HTTP 端点策略）。
- **FFI 依赖**：统计该文件 `import uniffi.wxlike_ffi.*` 的类型数与代表类型；"无"表示纯 JVM/Android/OS 代码。
- 统计方法：`git ls-files apps/mobile-android | grep '\.kt$'` 取受跟踪文件，`os.path.getsize` 取字节、逐行计数；纯 Python 只读扫描，未执行 gradle/kotlinc/cargo。

### 2.1 main 源码分层汇总

| 层 | 文件数 | 字节 | 行 |
|---|---:|---:|---:|
| `app-root（MainActivity/WxlikeApp）` | 2 | 1,582 | 49 |
| `core（不含 session）` | 3 | 23,794 | 542 |
| `core/session` | 12 | 64,407 | 1,342 |
| `data` | 24 | 101,523 | 2,385 |
| `di` | 1 | 17,626 | 351 |
| `ui/v2/domain` | 15 | 42,165 | 976 |
| `ui/v2/data（适配器）` | 6 | 13,866 | 321 |
| `ui（其余 Compose/页面/组件/导航）` | 155 | 1,139,511 | 26,805 |
| **main 合计** | **218** | **1,404,474** | **32,771** |

### 2.2 测试源码（单列，不混入逻辑层）

测试共 **42 个 / 237,339 B / 5,800 行**。测试中的策略/状态机断言（如 `RedPacketPolicyTest`、`MoneyAmountsLogicTest`、`LoginPageLogicTest`）会随对应 Kotlin 逻辑下沉 Rust 而迁移为 Rust 侧测试；Kotlin 侧保留壳投影/适配器测试。

| 测试分组 | 文件数 | 字节 | 行 |
|---|---:|---:|---:|
| core/session 测试 | 9 | 92,609 | 2,128 |
| data 测试（含 data/session） | 4 | 22,088 | 541 |
| ui 测试（页面/组件/domain/feature） | 28 | 116,706 | 3,017 |
| 壳根测试 | 1 | 5,936 | 114 |
| **test 合计** | **42** | **237,339** | **5,800** |

---

## 3. 逻辑层逐文件台账（core / session / data / di / ui-domain / ui-adapter）

> 纯 Compose UI（`ui/` 其余 155 个文件、1,139,511 B / 26,805 行）按模块聚合见 §2.1，不逐文件列；其中少量位于 `ui/` 但承载策略/解析的文件在 §4 补充。

| 路径（相对 `…/com/wxlike/mobile/`） | 字节 | 行 | 层级 | 候选度 | FFI 依赖 | 备注 |
|---|---:|---:|---|---|---|---|
| `core/CoreFailure.kt` | 5,215 | 115 | core | **留** | 1 类型：WxlikeException | FFI 异常→壳错误分类，宿主平面 |
| `core/CoreModels.kt` | 416 | 10 | core | **留** | 无（纯 JVM/Android/OS） | 壳侧错误/模型 |
| `core/WxlikeCore.kt` | 18,163 | 417 | core | **待定** | 39 类型：ChatMessage, ConversationList, FavoriteMessageArgs, FfiFavoriteResult, FfiForwardResult, FfiFriend 等 | FFI 客户端生命周期宿主；按 12 号 D6 应瘦身为仅生命周期/错误，业务映射归 data |
| `core/session/AndroidKeyStoreSessionCrypto.kt` | 6,220 | 138 | session | **留** | 无（纯 JVM/Android/OS） | AndroidKeystore AES-GCM 硬件加密，OS 集成 |
| `core/session/ColdStartRetrySingleFlight.kt` | 2,943 | 63 | session | **迁** | 无（纯 JVM/Android/OS） | 冷启动重试去重/单飞策略 |
| `core/session/EncryptedSessionStore.kt` | 5,003 | 116 | session | **留** | 无（纯 JVM/Android/OS） | 会话密文 blob 的 SharedPreferences 存储端口实现（OS 存储适配，密文由 Keystore 加密）；会话权威在 Rust |
| `core/session/HttpSessionRefreshGateway.kt` | 5,899 | 130 | session | **待定** | 无（纯 JVM/Android/OS） | JDK 薄 HTTP 传输适配器（守卫白名单）；/api/auth/refresh 端点与重试策略归 Rust |
| `core/session/SessionCipher.kt` | 1,592 | 38 | session | **留** | 无（纯 JVM/Android/OS） | 加密端口接口 |
| `core/session/SessionCredential.kt` | 5,160 | 103 | session | **留** | 无（纯 JVM/Android/OS） | 凭证数据类/加密形态（权威在 Rust 会话层） |
| `core/session/SessionCredentialCodec.kt` | 7,014 | 165 | session | **待定** | 无（纯 JVM/Android/OS） | 凭证二进制编解码；若 Rust 提供编解码则迁，否则留壳加密载体 |
| `core/session/SessionRefreshCoordinator.kt` | 13,937 | 272 | session | **迁** | 无（纯 JVM/Android/OS） | 会话刷新轮换/并发编排策略，权威应在 Rust session core；Kotlin 仅留 FFI 驱动 |
| `core/session/SessionRefreshGateway.kt` | 2,159 | 43 | session | **留** | 无（纯 JVM/Android/OS） | 刷新网关接口 |
| `core/session/SessionRequestRetry.kt` | 4,085 | 71 | session | **迁** | 无（纯 JVM/Android/OS） | 请求重试/退避策略 |
| `core/session/SessionRestoreCoordinator.kt` | 8,616 | 154 | session | **迁** | 无（纯 JVM/Android/OS） | 冷启动恢复决策应下沉 Rust |
| `core/session/SessionTokenHolder.kt` | 1,779 | 49 | session | **待定** | 无（纯 JVM/Android/OS） | 壳内 token 内存缓存可留薄态；刷新权威与轮换归 Rust |
| `data/BuiltInEmoji.kt` | 5,619 | 122 | data | **留** | 无（纯 JVM/Android/OS） | Android 资源 id + SharedPreferences UI 偏好适配 |
| `data/CoreRepository.kt` | 20,658 | 487 | data | **待定** | 30 类型：ChatMessage, ConversationList, FfiFavoriteResult, FfiForwardResult, FfiFriend, FfiFriendRequest 等 | 上帝仓储+动作编排（487 行）；应拆为 data 薄 FFI 仓储 + Rust 编排，按 rust/core 线节奏 |
| `data/EmojiTokenLogic.kt` | 6,246 | 142 | data | **待定** | 无（纯 JVM/Android/OS） | 表情 token 编码/最近使用规则；偏 UI 本地偏好，若服务端有 emoji 策略则迁 |
| `data/ImageHasher.kt` | 5,008 | 125 | data | **待定** | 无（纯 JVM/Android/OS） | 图片哈希；若 Rust media 域已有等价实现则迁 |
| `data/ServerConfig.kt` | 2,629 | 63 | data | **留** | 无（纯 JVM/Android/OS） | base URL/device id 设备配置（OS 偏好） |
| `data/TranslationDirectClient.kt` | 4,806 | 116 | data | **留** | 4 类型：FfiConsentStatus, FfiTranslationClient, FfiTranslationException, FfiTranslationResult | data 层 FFI 翻译客户端适配（D6 允许 data import FFI） |
| `data/VoiceSendResult.kt` | 659 | 17 | data | **留** | 无（纯 JVM/Android/OS） | 结果模型 |
| `data/account/AccountRepository.kt` | 7,157 | 151 | data | **留** | 9 类型：FfiProfile, FfiQrExchangeResult, FfiQrPoll, FfiQrTicket, FfiSmsChallenge, FlushReport 等 | data 层 FFI 仓储适配；动作编排随 CoreRepository 收敛 |
| `data/auth/AuthMappers.kt` | 1,375 | 33 | data | **留** | 3 类型：FfiQrPoll, FfiQrTicket, FfiSmsChallenge | FFI→UI 模型映射投影（D5/D6） |
| `data/chat/ChatMappers.kt` | 2,862 | 80 | data | **留** | 6 类型：ChatMessage, ConversationRow, FfiMediaUploadSession, MessagePage, OutboxState, SendOutcome | FFI→UI 模型映射投影（D5/D6） |
| `data/chat/ChatRepository.kt` | 5,538 | 129 | data | **留** | 8 类型：ChatMessage, ConversationList, FfiFavoriteResult, FfiForwardResult, FfiRecallResult, MessagePage 等 | data 层 FFI 仓储适配；动作编排随 CoreRepository 收敛 |
| `data/contact/ContactsRepository.kt` | 5,404 | 115 | data | **留** | 3 类型：FfiFriend, FfiFriendRequest, FfiProfile | data 层 FFI 仓储适配；动作编排随 CoreRepository 收敛 |
| `data/mapper/ContactsMappers.kt` | 2,493 | 72 | data | **留** | 4 类型：ConversationRow, FfiFriend, FfiFriendRequest, FfiProfile | FFI→UI 模型映射投影（D5/D6） |
| `data/mapper/MeProfileMappers.kt` | 554 | 16 | data | **留** | 1 类型：FfiProfile | FFI→UI 模型映射投影（D5/D6） |
| `data/me/MeMappers.kt` | 883 | 21 | data | **留** | 1 类型：FfiProfile | FFI→UI 模型映射投影（D5/D6） |
| `data/media/MediaHash.kt` | 1,050 | 27 | data | **留** | 无（纯 JVM/Android/OS） | data 层适配/投影 |
| `data/media/MediaRepository.kt` | 8,657 | 182 | data | **待定** | 4 类型：FfiMediaBlob, FfiUploadProgress, OutboxState, SendOutcome | 分片上传编排；传输/幂等策略归 Rust，壳留薄适配 |
| `data/model/ContactsUiModels.kt` | 3,247 | 84 | data | **留** | 无（纯 JVM/Android/OS） | UI 模型 |
| `data/model/MeProfileUiModel.kt` | 1,136 | 22 | data | **留** | 无（纯 JVM/Android/OS） | UI 模型 |
| `data/money/MoneyMappers.kt` | 5,113 | 145 | data | **留** | 12 类型：FfiFriend, FfiProfile, FfiRedPacket, FfiRedPacketClaim, FfiRedPacketClaimView, FfiRedPacketDetail 等 | FFI→UI 模型映射投影（D5/D6） |
| `data/money/WalletRepository.kt` | 6,399 | 141 | data | **留** | 7 类型：FfiRedPacket, FfiRedPacketClaim, FfiRedPacketDetail, FfiStatementPage, FfiTransfer, FfiTransferDraft 等 | data 层 FFI 仓储适配；动作编排随 CoreRepository 收敛 |
| `data/outbox/OutboxMappers.kt` | 1,867 | 49 | data | **留** | 4 类型：FlushReport, OutboxEntry, OutboxState, OutboxSummary | FFI→UI 模型映射投影（D5/D6） |
| `data/session/SessionExecutor.kt` | 1,252 | 26 | data | **留** | 无（纯 JVM/Android/OS） | data 层适配/投影 |
| `data/session/SessionMappers.kt` | 911 | 20 | data | **留** | 1 类型：LiveState | FFI→UI 模型映射投影（D5/D6） |
| `di/AppContainer.kt` | 17,626 | 351 | di | **留** | 无（纯 JVM/Android/OS） | 手工组合根（D2 不引入 Hilt） |
| `ui/v2/domain/auth/AuthModels.kt` | 2,310 | 51 | ui-domain | **留** | 无（纯 JVM/Android/OS） | 呈现模型/仓库接口/UI 加载状态机 |
| `ui/v2/domain/auth/AuthRepository.kt` | 2,072 | 39 | ui-domain | **留** | 无（纯 JVM/Android/OS） | 呈现模型/仓库接口/UI 加载状态机 |
| `ui/v2/domain/chat/ChatModels.kt` | 4,279 | 115 | ui-domain | **留** | 无（纯 JVM/Android/OS） | 呈现模型/仓库接口/UI 加载状态机 |
| `ui/v2/domain/chat/ChatRepository.kt` | 3,727 | 77 | ui-domain | **留** | 无（纯 JVM/Android/OS） | 呈现模型/仓库接口/UI 加载状态机 |
| `ui/v2/domain/common/RepositoryLoadMachine.kt` | 2,827 | 68 | ui-domain | **留** | 无（纯 JVM/Android/OS） | 呈现模型/仓库接口/UI 加载状态机 |
| `ui/v2/domain/me/MeModels.kt` | 2,234 | 44 | ui-domain | **留** | 无（纯 JVM/Android/OS） | 呈现模型/仓库接口/UI 加载状态机 |
| `ui/v2/domain/me/MeRepository.kt` | 1,345 | 26 | ui-domain | **留** | 无（纯 JVM/Android/OS） | 呈现模型/仓库接口/UI 加载状态机 |
| `ui/v2/domain/money/MoneyAmounts.kt` | 2,858 | 57 | ui-domain | **迁** | 无（纯 JVM/Android/OS） | 金额校验/格式化规则，Rust money 域已有权威 |
| `ui/v2/domain/money/MoneyModels.kt` | 5,420 | 152 | ui-domain | **留** | 无（纯 JVM/Android/OS） | 呈现模型/仓库接口/UI 加载状态机 |
| `ui/v2/domain/money/MoneyRepository.kt` | 3,359 | 68 | ui-domain | **留** | 无（纯 JVM/Android/OS） | 呈现模型/仓库接口/UI 加载状态机 |
| `ui/v2/domain/money/RedPacketPolicy.kt` | 4,229 | 89 | ui-domain | **迁** | 无（纯 JVM/Android/OS） | 红包业务策略，权威应在 Rust money 域 |
| `ui/v2/domain/outbox/OutboxModels.kt` | 3,354 | 95 | ui-domain | **留** | 无（纯 JVM/Android/OS） | 呈现模型/仓库接口/UI 加载状态机 |
| `ui/v2/domain/outbox/OutboxRepository.kt` | 1,363 | 29 | ui-domain | **留** | 无（纯 JVM/Android/OS） | 呈现模型/仓库接口/UI 加载状态机 |
| `ui/v2/domain/session/SessionModels.kt` | 1,934 | 46 | ui-domain | **留** | 无（纯 JVM/Android/OS） | 呈现模型/仓库接口/UI 加载状态机 |
| `ui/v2/domain/session/SessionRepository.kt` | 854 | 20 | ui-domain | **留** | 无（纯 JVM/Android/OS） | 呈现模型/仓库接口/UI 加载状态机 |
| `ui/v2/data/auth/AuthRepositoryAdapter.kt` | 3,483 | 75 | ui-adapter | **留** | 无（纯 JVM/Android/OS） | UI 仓储适配器，委托 data 层 |
| `ui/v2/data/chat/ChatRepositoryAdapter.kt` | 3,334 | 83 | ui-adapter | **留** | 无（纯 JVM/Android/OS） | UI 仓储适配器，委托 data 层 |
| `ui/v2/data/me/MeRepositoryAdapter.kt` | 1,143 | 26 | ui-adapter | **留** | 无（纯 JVM/Android/OS） | UI 仓储适配器，委托 data 层 |
| `ui/v2/data/money/MoneyRepositoryAdapter.kt` | 3,328 | 76 | ui-adapter | **留** | 无（纯 JVM/Android/OS） | UI 仓储适配器，委托 data 层 |
| `ui/v2/data/outbox/OutboxRepositoryAdapter.kt` | 1,410 | 31 | ui-adapter | **留** | 无（纯 JVM/Android/OS） | UI 仓储适配器，委托 data 层 |
| `ui/v2/data/session/SessionRepositoryAdapter.kt` | 1,168 | 30 | ui-adapter | **留** | 无（纯 JVM/Android/OS） | UI 仓储适配器，委托 data 层 |

---

## 4. UI 层内的策略 / 解析文件（补充，不在 ui/v2/domain 包内）

| 路径 | 字节 | 行 | 层级 | 候选度 | FFI 依赖 | 备注 |
|---|---:|---:|---|---|---|---|
| `ui/v2/pages/contacts/GroupManagePolicy.kt` | 2,532 | 48 | ui | 迁 | 无 | 群管理策略 `object GroupManagePolicy`，权威应在 Rust relations/group 域 |
| `ui/v2/pages/auth/LoginPageLogic.kt` | 5,826 | 136 | ui | 迁 | 无 | 手机号/验证码/密码校验（`:45,:48,:51`）；UI 可留即时格式反馈，权威校验归 Rust |
| `ui/feature/voice/VoiceSendIntentParser.kt` | 2,734 | 73 | ui | 待定 | 无 | 语音发送意图解析；注释称与服务端 `history::validate_voice_send`/FFI `send_voice` 对齐，权威校验应在 Rust |
| `ui/share/ShareIntentParser.kt` | 6,860 | 158 | ui | 留 | 无 | 系统分享 Intent 解析，属 OS 集成（`ShareTargetActivity`） |
| `ui/v2/pages/search/RecentSearchStore.kt` | 1,168 | 35 | ui | 留 | 无 | 最近搜索词 SharedPreferences 适配，纯 UI 偏好 |

---

## 5. 分级汇总与推进建议（只台账，不重写）

1. **优先迁（业务规则在壳内、且 Rust 已有/应有对应域）**：`ui/v2/domain/money/RedPacketPolicy.kt`、`ui/v2/domain/money/MoneyAmounts.kt`（money 域）、`ui/v2/pages/contacts/GroupManagePolicy.kt`（relations/group 域）、`ui/v2/pages/auth/LoginPageLogic.kt`（identity 校验）、`core/session/SessionRefreshCoordinator.kt` 及 `SessionRestoreCoordinator.kt`/`SessionRequestRetry.kt`/`ColdStartRetrySingleFlight.kt`（会话刷新/恢复/重试策略）。迁移前需 rust/core 线确认 FFI 导出面（`scripts/check-ffi-surface.py` 契约）与错误形状，避免壳侧与 Rust 双份真值。
2. **留（壳的正当职责）**：`di/AppContainer.kt`（组合根）、`data/**/*Mappers.kt` 与 `data/**/*Repository.kt`（D5/D6 的 FFI→UI 投影）、`ui/v2/domain/**` 的 Models/Repository 接口与 `RepositoryLoadMachine`（呈现模型/UI 状态机）、`ui/v2/data/*Adapter.kt`（委托适配器）、`core/session/AndroidKeyStoreSessionCrypto.kt`/`SessionCipher.kt`/`EncryptedSessionStore.kt`（Keystore 加密与密文 blob 存储等 OS 集成）、`ui/share/**`（系统分享）、`data/BuiltInEmoji.kt`/`ServerConfig.kt`/`RecentSearchStore.kt`（UI/设备偏好）。
3. **待定（需跨线确认）**：`data/CoreRepository.kt`（487 行上帝仓储/编排，应拆薄）、`core/WxlikeCore.kt`（按 D6 瘦身为 FFI 生命周期宿主）、`core/session/HttpSessionRefreshGateway.kt`（JDK 薄传输可留，但 `/api/auth/refresh` 端点策略归 Rust；已在守卫白名单）、`core/session/SessionCredentialCodec.kt`/`SessionTokenHolder.kt`（凭证编解码/内存持有权威）、`data/ImageHasher.kt`/`data/media/MediaRepository.kt`（哈希与上传编排是否 Rust 已有）、`data/EmojiTokenLogic.kt`/`ui/feature/voice/VoiceSendIntentParser.kt`（本地偏好 vs 服务端策略）。
4. **守卫衔接**：新增的第二份存储/自带 HTTP 栈/明文密钥/校验框架会被 `scripts/check-native-shell.py` 直接判红（见 17 号文档 §3）；本台账的存量策略文件不被该守卫自动判红，按上表与 rust/core 线串行 burn-down，每步可编译、可回滚（对齐 12 号文档 D11「不做一次性大重写」）。
5. **测试随迁**：`core/session/*Test.kt`（9 个）与 `ui/v2/domain/**/*LogicTest.kt`、`ui/v2/pages/**/*LogicTest.kt` 等壳侧策略测试，在对应逻辑下沉时迁移为 Rust 侧测试；壳侧保留投影/适配器/OS 集成测试。

---

## 6. 数据来源与可复现命令

```bash
cd <worktree>/wt/up-android-boundary   # 基线 b811bad
git ls-files apps/mobile-android | grep '\.kt$' | wc -l          # 260
# 字节/行/分层/FFI import 由纯 Python 只读扫描生成（见本文件表格），未运行 gradle/kotlinc/cargo。
python3 scripts/check-native-shell.py                            # 守卫对 main 0 违例
python3 -m unittest scripts.tests.test_check_native_shell -v    # 14 用例通过
```

> 本台账为静态只读盘点，字节/行随提交变化；后续每完成一个模块的下沉，应更新本表的候选度与字节/行，并在对应 PR 中附 FFI 契约变更（`contracts/mobile/ffi-surface.json`）。
