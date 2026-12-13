# 单聊通话页 + 媒体浮层 Phase 1 实现报告

- 工作树：`/home/user/Doubao/chats/38455306599034882/wt/prefill`
- Android 模块：`apps/mobile-android`，源码根 `app/src/main/java/com/wxlike/mobile/`
- 范围：**Phase 1 独立文件**（通话 / 发送收藏 / 媒体选择 / 拍摄 / 位置 sheet / 转账红包视觉对齐）。
- **本轮未编辑 `ui/v2/pages/PagesA.kt`**（`git status` 中该文件的 `M` 来自并行语音代理，本代理对其 0 次写调用）；附件面板与消息流改造留 Phase 2。
- 结论：`ui/v2/feature/` 自有包 **gradle 编译 0 error**；4 个纯逻辑测试类 **`OK (17 tests)`**；无设备运行时项如实 BLOCKED。

---

## 1. 交付文件清单（D7：一页一文件 + 一 VM + 一 UiState，单页 ≤600 行）

### 1.1 通话 `ui/v2/feature/call/`（6 个源文件，最大 CallScreen 339 行）
| 文件 | 职责 | 行数 |
|---|---|---|
| `CallModels.kt` | `CallKind`、`CallPeer`、`CallSessionDto`、`CallIceInfo`、`CallSignalingGateway` 接口、`MediaChannelStatus`（纯模型，无 android 依赖） | 110 |
| `CallStateMachine.kt` | `CallUiState` sealed（Ringing/Active/ActiveLocked/Ended/Unavailable）、`CallPhaseMachine` 合法转移、`formatCallDuration`、`CallVideoLayout`（大小框互换/翻转/areaMode） | 161 |
| `CallViewModel.kt` | 通话 VM：start/accept/decline/hangup/lock/unlock/麦克风/扬声器/摄像头/swap/flip；accepted 后本地计时；ICE 拉取 | 224 |
| `AndroidHttpCallSignalingGateway.kt` | 真实信令 HTTP（`POST /api/call/invite`、`accept/decline/hangup`、`GET /api/call/ice`），`java.net.HttpURLConnection` + `org.json`，**不 import FFI** | 110 |
| `CallControlBar.kt` | 振铃控制栏 / 通话中控制栏 / 锁定+加人顶栏 | 206 |
| `CallScreen.kt` | 页面 + Ringing/Active/Locked/Ended/Unavailable 五套布局 + 视频大小框/头像/媒体占位小件 | 339 |

### 1.2 发送收藏 `ui/v2/feature/favorites/`（5 个源文件）
| 文件 | 职责 | 行数 |
|---|---|---|
| `FavoritesModels.kt` | `FavoriteTab`、`FavoriteItem`、`FavoritesGateway`、`FavoritesSendSender`、`FavoritesUiState`（Loading/Ready/Failed） | 74 |
| `FavoritesLogic.kt` | tab 过滤 / 关键字 / 单选 / 日期格式化（纯 Kotlin） | 78 |
| `AndroidHttpFavoritesGateway.kt` | `favorite.list` / `favorite.search` HTTP 实现 | 80 |
| `FavoritesSendViewModel.kt` | 加载/切 tab/搜索/选择/发送（sender 为 null 时明确阻塞，不伪造） | 140 |
| `FavoritesSendScreen.kt` | 顶栏+搜索+tab 下拉+白卡列表+发送栏+四态 | 284 |

### 1.3 媒体 / 拍摄 / 位置 `ui/v2/feature/media/`（7 个源文件）
| 文件 | 职责 | 行数 |
|---|---|---|
| `MediaSelection.kt` | `MediaPickItem`/`MediaPickerConfig`(上限 9)/`MediaSelectionState`/`MediaSelectionLogic`/`MediaSendPayload`（纯逻辑） | 90 |
| `MediaPickerViewModel.kt` | 多选网格 VM（Loading/Ready/Empty/Failed、原图、发送载荷） | 122 |
| `MediaPickerScreen.kt` | 全屏网格多选 + 顶栏 + 底部预览/原图/发送 + 预览浮层 | 279 |
| `CameraCaptureScreen.kt` | 全屏拍摄页，**复用** `discover/platform` Camera2 预览/手电/翻转；快门诚实 BLOCKED | 154 |
| `LocationBlocker.kt` | 发送位置/共享实时位置/权限缺失的明确阻塞文案（纯 Kotlin） | 28 |
| `LocationPickerSheet.kt` | 位置选择 sheet（发送位置/共享实时位置/取消 + 遮罩），复用 platform.location | 160 |

### 1.4 共享接线 / 图标 / 样式（增量修改，均为允许范围）
- `ui/v2/navigation/WxDestination.kt`：新增 `Call`（强类型多字段）、`MediaPicker`、`FavoritesSend` 目的地 + `toPageAndArg()` 映射（L70、L80、L83、L113–115）。
- `ui/v2/WxNav.kt`：`WxDest` 增加 `destination: WxDestination?`（L105）；`push(WxDestination)` 保留强类型对象（L121）；`WxApp` when 渲染三新页（L236–258）。
- `ui/v2/WxTheme.kt`：`WxPage` 新增 `CALL_V2 / MEDIA_PICKER / FAVORITES_SEND`（L338–340）。
- `ui/v2/components/WxIcons.kt`：末尾追加 `object Call`（L1336）与 `object Media`（L1432）两组矢量图标，沿用现有 `wxVector/vStroke/vFill` DSL，未建第四套图标体系。
- `ui/v2/pages/money/TransferFlowPage.kt`：**仅展示层**新增 `maskPayeeName`（L267）并应用到 ENTRY 标题（L423）；未改 prepare/create/后端调用。
- `ui/v2/pages/money/RedPacketFlowPage.kt`：**仅视觉**把金额/祝福语/封面分组改为圆角白卡（L205–209）；未改 redpacket create/claim/get。

### 1.5 测试（标准 `app/src/test` 源集，4 个类 17 用例）
- `src/test/java/com/wxlike/mobile/ui/v2/feature/call/CallLogicTest.kt`（5）
- `.../media/MediaSelectionLogicTest.kt`（5）
- `.../favorites/FavoritesLogicTest.kt`（5）
- `.../media/LocationBlockerTest.kt`（2）

---

## 2. 逐图「原图元素 → 实现位置（文件:行）」

> 说明：本 subagent 未收到截图二进制，以下“原图元素”来自任务文字描述；所有联系人/微信号/收藏内容/金额/照片均为版式示例，**代码中无任何硬编码真实数据**（联系人来自路由参数/网关，收藏来自服务端，金额来自输入/prepare）。

### 2.1 通话页 · 等待接听 `Ringing`（深色沉浸 + 模糊背景）
| 原图元素 | 实现位置 |
|---|---|
| 顶部“等待对方接受邀请”（主叫）/“邀请你进行语音/视频通话”（被叫） | 文案由 `CallViewModel.kt:42`（被叫）、`CallViewModel.kt:65`（主叫 invite 后）写入 `CallUiState.Ringing.statusText`；渲染 `CallScreen.kt:119` |
| 顶部“展开”箭头 | `CallScreen.kt:121-124`（`WxIcons.Nav.ChevronDown`，点击展开对方账号 `CallScreen.kt:126-131`） |
| 中间头像 / 昵称 | `CallScreen.kt:140`（`CallAvatar`）、`CallScreen.kt:142`（昵称） |
| “看他的近况” | `CallScreen.kt:144-148`；点击**不伪造动态**，toast 明确“朋友圈/近况通道 Phase 2” |
| 底部“麦克风已开” | `CallControlBar.kt:60`（`micOn` 时“麦克风已开”，否则“麦克风已关”） |
| 红色取消（主叫）/ 拒绝（被叫） | 主叫红色取消 `CallControlBar.kt:64-70`（`bg=CallRed`、label“取消”）；被叫红色拒绝 `:80-86`；`CallScreen.kt:151-160` 接 `vm.hangup()/decline()` |
| “扬声器已关/已开” | `CallControlBar.kt:73` |
| 模糊深色沉浸背景 | `CallScreen.kt` RingingLayout 根 `Column(Modifier.fillMaxSize())` + 深色 `CallWhite` 系配色（`CallScreen.kt:112` 起）；背景模糊依赖媒体/渲染通道，Phase 2 接真实模糊，当前为深色底（不造假模糊） |

### 2.2 通话页 · 通话中 `Active`（远端全屏 + 右上本地小窗）
| 原图元素 | 实现位置 |
|---|---|
| 远端全屏（视频） | `CallScreen.kt:171-178` `VideoBigBox`（`Modifier.fillMaxSize()`，点击 `vm.swapVideo()`） |
| 右上本地小窗 | `CallScreen.kt:179-187` `VideoSmallBox`，`align(TopEnd)`、96×132dp，点击同样 `swapVideo()` |
| 顶部通话时长 | `CallScreen.kt:207` `formatCallDuration(state.elapsedMs)`；**仅 accepted 后累计**（见 §3.4） |
| 顶部媒体通道状态（无 SFU 时“等待媒体通道”） | `CallScreen.kt:209` `MediaWaitingPill`（定义 `CallScreen.kt:293`），数据来自 `MediaChannelStatus.WAITING_CHANNEL` |
| 底部麦克风 | `CallControlBar.kt` 通话中控件（`CallActiveControls`，`CallScreen.kt:218-220` 接 `toggleMic`） |
| 底部扬声器 | `CallScreen.kt:221` 接 `toggleSpeaker` |
| 底部“切语音” | `CallControlBar.kt:129`；`CallScreen.kt:222` 点击明确阻塞（真实 kind 由信令决定，不做假切换） |
| 底部“模糊” | `CallControlBar.kt:135`；`CallScreen.kt:223` 明确阻塞（依赖视频媒体通道） |
| 底部红色挂断 | `CallScreen.kt:224` 接 `vm.hangup()` |
| 底部“翻转”（仅视频） | `CallControlBar.kt:142`；`CallScreen.kt:225` 接 `vm.flipCamera()`，**独立于大小框互换**（见 §3.2） |
| 左上锁定入口 | `CallScreen.kt:211-214`（点击 `vm.lock()` 进入 ActiveLocked） |

### 2.3 通话页 · 锁定 + 加人 `ActiveLocked`
| 原图元素 | 实现位置 |
|---|---|
| 顶部“锁定”状态 | `CallControlBar.kt:170-172`（锁图标 + “已锁定”） |
| 顶部“加人” | `CallControlBar.kt:180-182`；`CallScreen.kt:238` 点击明确阻塞（1v1 加人/多人房间依赖媒体与房间通道，Phase 2，不伪造加人） |
| 解锁 | `CallScreen.kt:236-237` 接 `vm.unlock()` 回到 Active |
| 锁定态头像/昵称/时长/媒体占位 | `CallScreen.kt:240-247` |
| 锁定态底部红色挂断 | `CallScreen.kt:249-254` |
| 三态共用一套路由/一个状态模型 | 同一 `CallScreen(...)`（`CallScreen.kt:61`）按 `CallUiState` 分发：`CallScreen.kt:93-97`（Ringing/Active/ActiveLocked/Ended/Unavailable）；`CallUiState` 为同一 sealed interface（`CallStateMachine.kt`），非法转移由 `CallPhaseMachine` 拒绝（见 §3.1） |

### 2.4 发送收藏页 `FavoritesSendScreen`
| 原图元素 | 实现位置 |
|---|---|
| 返回 + 标题“发送收藏” | `FavoritesSendScreen.kt:85` `WxTopBar(title="发送收藏", onBack=nav.pop)` |
| 搜索框 | `FavoritesSendScreen.kt:128`（“搜索收藏” placeholder，`onQueryChange/submitSearch` 走 VM） |
| tab：最近使用 / 文件 / 链接 / 语音 / 小程序 + 下拉 | 行容器 `FavoritesSendScreen.kt:91-95`；`TabDropdownRow` 定义 `:143`；遍历 `FavoriteTab.entries` `:155`；tab 图标 `:166-171`；下拉选择后 `vm.switchTab` |
| 白卡列表（标题 / 来源·发送者 / 日期 / 右侧缩略图） | 列表项 `FavoritesSendScreen.kt:182`；`FavoriteCard` `:192`；标题/来源发送者/日期；右侧缩略图占位 `:208`（无网络图片通道，用类型图标占位，不伪造缩略图） |
| 底部“发送”栏 | `FavoritesSendScreen.kt:245`（选中后可点，`vm.sendSelected`；Phase 1 sender=null 时明确阻塞，不伪造已发送） |
| 四态 | 加载 `:98`/`LoadingState :250`；失败 `:99`/`FailedState :257`（“重试” `:266`）；成功列表 `:100`；空/无数据 `:101-103`/`EmptyState :271`（分类无结果 `:274`、全部为空 `:275`） |
| 真实数据 | `AndroidHttpFavoritesGateway.kt`（`POST /api/v1/favorites/actions/favorite.list`、`favorite.search`）；纯过滤 `FavoritesLogic.kt` |

### 2.5 媒体选择页 `MediaPickerScreen`（全屏网格多选）
| 原图元素 | 实现位置 |
|---|---|
| 顶部左侧关闭 | `MediaPickerScreen.kt:159`（`WxIcons.Nav.Close`，`nav.pop()`） |
| “图片和视频”下拉 | 顶栏 `MediaTopBar` `:145`；下拉项文案 `:224`（`MediaFilter` 切换由 VM 裁决） |
| 全屏 3 列网格 | `MediaGrid` `:179`，`GridCells.Fixed(3)` `:181`，格子 `:189`（`aspectRatio(1f)`） |
| 选中圆圈 | `MediaPickerScreen.kt:207`（选中显示 `WxIcons.Media.CheckCircle`） |
| 底部“预览” | `MediaPickerScreen.kt:242`（未选置灰；点击打开 `PreviewOverlay` `:135`/`:261`） |
| 底部“原图”开关 | `MediaPickerScreen.kt:248` `WxSwitch`，受 `MediaPickerConfig.allowOriginal` 真实约束（`MediaSelectionLogic.setOriginal`） |
| 底部“发送(N)” | `MediaPickerScreen.kt:256`；`vm.send()` 产出 `MediaSendPayload`，`onSend` 由调用方注入；为 null 时 toast 明确 Phase 2 接入（`:121-127`），**本页不直接发送** |
| 数量上限真实行为 | `MediaSelectionLogic.toggle`（`MediaSelection.kt:49-68`）：满 9 拒绝并返回 reason，不溢出/不替换；单测覆盖 |
| 四态 | Loading `:96-98`、Failed `:99-101`、Empty `:102-105`、Ready 网格 `:106-110`（VM `MediaPickerUiState`） |

### 2.6 拍摄页 `CameraCaptureScreen`
| 原图元素 | 实现位置 |
|---|---|
| 全屏相机预览 | `CameraCaptureScreen.kt:62-63` 复用 `DiscoverCameraPreview(platform, Modifier.fillMaxSize())`（**未新建第二套 platform**） |
| 左上关闭 | `CameraCaptureScreen.kt:71` |
| 底部闪光 | `CameraCaptureScreen.kt:104`（`platform.camera.torchOn`，复用手电 `toggleTorch`） |
| 底部快门 | `CameraCaptureScreen.kt:110-111`：platform 未暴露 still capture，**诚实 toast 阻塞、不回传假文件**；`onCaptured` 回调已预留（Phase 2 接 `takePicture` 后回传文件给调用方，不直接发送） |
| 底部翻转 | `CameraCaptureScreen.kt:120`（复用 `platform.camera.flipCamera()`） |
| 权限/不可用退化 | `CameraCaptureScreen.kt:75` `CameraBlockedPanel`（`DiscoverCameraStatus.PERMISSION_DENIED` 等） |

### 2.7 位置选择 sheet `LocationPickerSheet`
| 原图元素 | 实现位置 |
|---|---|
| 遮罩 + 底部圆角 sheet | `LocationPickerSheet.kt:75` `WxSheet(visible, onDismiss)`（`WxSheet` 自带遮罩） |
| “发送位置” | `LocationPickerSheet.kt:86`；权限就绪后仍弹阻塞说明 `:62`/`:91`（`LocationBlocker.sendLocationBlockReason()`） |
| “共享实时位置” | `LocationPickerSheet.kt:105`；`:107` 弹 `realtimeLocationBlockReason()` |
| “取消” | `LocationPickerSheet.kt:115`（关闭 sheet） |
| 真实定位权限 | 复用 `rememberDiscoverPlatform().location`（`LocationPickerSheet.kt:56`），授权结果 `LaunchedEffect` `:59-72`；拒绝/禁用展示 `permissionDeniedReason()`，不使用假坐标 |
| 阻塞文案写清补齐项 | `LocationBlocker.kt:14-22`：`msg.send` 新增 location kind + 落库/多端同步 + 气泡渲染；**绝不伪造已发送** |

### 2.8 转账页 / 红包页视觉对齐（仅样式与文案，不动业务）
**转账 `TransferFlowPage.kt`（真实 prepare/create 逻辑保留）**
| 原图元素 | 实现位置 |
|---|---|
| 收款人脱敏 + 头像 + wxid | 脱敏 helper `TransferFlowPage.kt:267-276`（1 字原样/2 字“张*”/≥3“张*丰”）；应用于 ENTRY 标题 `:423`；wxid 副标题 `:424`；头像走既有 `TransferHeader`/`MoneyAvatar` |
| 金额卡 ¥ + 绿色光标 | 金额白卡 `:429` 起；`¥` `:443`；绿色光标 `:454` |
| “添加转账说明” | `TransferFlowPage.kt:472`（空说明占位文案） |
| 数字键盘 + 绿色“转账”键 | `MoneyKeypad` `TransferFlowPage.kt:506-508`（`actionLabel="转账"`，共享件 `MoneyUi.kt`） |
| 真实业务 | prepare/create/确认/结果流程未改（`TransferFlowPage.kt:581` 确认页、`:634` 结果页） |

**红包 `RedPacketFlowPage.kt`（真实 redpacket create/claim/get 保留）**
| 原图元素 | 实现位置 |
|---|---|
| 大金额 | 既有金额行（`RedPacketFlowPage.kt:211` 起，金额输入/展示） |
| 祝福语卡 | `RedPacketFlowPage.kt:231`（祝福语行） |
| 封面卡 | `RedPacketFlowPage.kt:252`、`红包封面` `:257` |
| 红色“塞钱进红包” | `RedPacketFlowPage.kt:278` 注释、按钮文案 `:290` |
| 底部 24 小时退款提示 | `RedPacketFlowPage.kt:294`“未领取的红包，将于24小时后发起退款” |
| 分组白卡圆角视觉 | 本轮仅把金额/祝福语/封面容器改为 `padding(start/end=12,top=8).clip(RoundedCornerShape(12)).background(white)`（`RedPacketFlowPage.kt:205-209`），未触碰任何 create/claim 调用 |

---

## 3. 通话交互硬要求实现证据（验收维度一）

### 3.1 三态共用一套路由/一个状态模型，非法状态不出现
- 一个 sealed 模型：`CallUiState`（`CallStateMachine.kt`：`Ringing`/`Active`/`ActiveLocked`/`Ended`/`Unavailable`）。
- 一个页面入口：`CallScreen(...)`（`CallScreen.kt:61`），按状态分发 `CallScreen.kt:93-97`；路由 `WxDestination.Call`（`WxDestination.kt:70`）→ `WxPage.CALL_V2`（`WxTheme.kt:338`）→ `WxNav.kt:236-252`。
- 纯状态机 `CallPhaseMachine`（`CallStateMachine.kt`）：合法转移 Ringing→Active（ACCEPT）、Active→ActiveLocked（LOCK）、ActiveLocked→Active（UNLOCK）、任意活跃态→Ended（HANGUP/DECLINE）；**振铃期 LOCK 被拒绝返回 null**（`CallStateMachine.kt:81` 注释 `else -> null`），终态不再转移。单测 `phase_machine_allows_legal_transitions_and_rejects_illegal` 覆盖。

### 3.2 语音通话只显示对方头像，无任何视频大小框
- 裁决函数 `CallVideoLayout.areaMode`（`CallStateMachine.kt:150-154`）：`kind == AUDIO` 恒返回 `VOICE_AVATAR_ONLY`。
- 渲染 `CallScreen.kt:188-203`：仅 `CallAvatar`（`:195`，语音时 110dp）+ 昵称；`VIDEO_SWAP` 分支（`:171`）在语音下不进入，**不存在任何视频框**。单测 `area_mode_voice_only_avatar_video_swap_and_degrade` 断言语音恒为 `VOICE_AVATAR_ONLY`。

### 3.3 视频默认小框=自己、大框=对方；点击画面在大小框间交换内容（不是翻转摄像头）
- 默认 `CallVideoLayout.defaultSmallIsSelf() = true`（`CallStateMachine.kt`），即小框=自己、大框=对方。
- 点击交换：`CallScreen.kt:177` 与 `:186` 均 `clickable { vm.swapVideo() }`；VM `swapVideo()`（`CallViewModel.kt:142`）只改 `smallIsSelf = CallVideoLayout.swapContent(...)`；渲染 `bigIsSelf = !state.smallIsSelf`（`CallScreen.kt:173`），大小框内容随点击互换。
- **翻转是独立按钮**：`vm.flipCamera()`（`CallViewModel.kt:145`）只改 `frontFacing = CallVideoLayout.flipCamera(...)`，与 `smallIsSelf` 互不影响；控制栏“翻转” `CallControlBar.kt:142`。单测 `video_swap_is_content_exchange_not_camera_flip` 先 swap 两次还原、再 flip 两次且断言 `smallIsSelf` 不变。

### 3.4 摄像头关闭/无权限 → 头像占位，不黑屏、不显示假视频
- `areaMode`（`CallStateMachine.kt:151-153`）：视频但 `!cameraOn || !cameraPermissionGranted` → `AVATAR_PLACEHOLDER`。
- 渲染 `CallScreen.kt:198-201`：头像 + “摄像头已关闭或无权限，已切换为头像占位”，无黑色视频面、无伪造画面。单测覆盖关闭与无权限两条路径。

### 3.5 真实信令驱动；无媒体通道诚实占位；未接通不计时
- 信令网关 `AndroidHttpCallSignalingGateway.kt`：`invite/accept/decline/hangup/ice` 均为真实 HTTP（Bearer 鉴权头），契约对齐 `crates/platform/src/call_signaling.rs`。
- 无媒体通道：`GET /api/call/ice` 在后端未配置 TURN 时返回 `{enabled:false,reason:"turn_not_configured"}`；VM `refreshIce()`（`CallViewModel.kt:179`）把媒体状态置为 `WAITING_CHANNEL`，页面显示 `MediaWaitingPill`（`CallScreen.kt:209/293`），**不渲染假远端视频**。
- 时长只在真实 `accepted` 后累计：`enterActive()`（`CallViewModel.kt:147-159`）在收到 accepted 后才 `acceptedAtMs = now` 并 `startElapsedTicker()`（`:163-170`，500ms tick）；振铃 `Ringing` 不启动 ticker、`elapsedMs=0`，杜绝未接通假计时。`formatCallDuration` 单测覆盖 0/65s/3661s。
- 非法信令转移（后端 400 `ILLEGAL_CALL_TRANSITION`）由网关异常上抛，VM 进入 `Unavailable/Ended` 明确展示，不伪造接通。

### 3.6 语音/视频由真实 `kind` 决定，不能只改 UI 标签
- `CallKind` 来自信令 `CallSessionDto.kind`（`CallModels.kt`），`CallViewModel` 以 `kind` 构造 `Active`（`CallViewModel.kt:152`）；`areaMode` 与控制栏“翻转仅视频”均依据该真实字段；路由 `WxDestination.Call.kind`（`WxDestination.kt:76`）由调用方传入，默认 AUDIO 仅为兜底。

---

## 4. 四态清单（验收维度二/四）

| 页面 | 状态模型 | 加载 | 成功/列表 | 空/无数据 | 失败（可重试） |
|---|---|---|---|---|---|
| 发送收藏 | `FavoritesUiState`（Loading/Ready/Failed） | `FavoritesSendScreen.kt:98/250` | `:100` 列表 `:182` | `:101-103` + `EmptyState :271`（分类无结果/全部为空） | `:99` + `FailedState :257`（重试 `:266`） |
| 媒体选择 | `MediaPickerUiState`（Loading/Ready/Empty/Failed） | `MediaPickerScreen.kt:96-98` | `:106-110` 网格 | `:102-105` `EmptyGrid` | `:99-101` |
| 通话 | `CallUiState`（Ringing/Active/ActiveLocked/Ended/Unavailable） | 振铃即等待态（真实 invite/来电） | Active/ActiveLocked | 无媒体通道=占位 pill（非空列表语义） | Ended/Unavailable 展示原因 + 返回（`CallScreen.kt:261/276`） |
| 拍摄 | `DiscoverCameraStatus`（platform 复用） | OPENING/READY 预览 | READY 预览 | — | PERMISSION_DENIED/UNAVAILABLE 阻塞面板（`CameraCaptureScreen.kt:75`） |
| 位置 sheet | 权限状态 + 阻塞态 | REQUESTING | GRANTED 后仍展示服务端阻塞说明 | — | DENIED/DENIED_PERMANENTLY/LOCATION_DISABLED 权限说明 |

---

## 5. 约束合规（D1–D12 与禁改清单）

- **D7 一页一文件 + 一 VM + 一 UiState、≤600 行**：见 §1 行数表，最大 339 行；未新增 PagesX 合集。`CameraCaptureScreen`/`LocationPickerSheet` 为全屏页/浮层，复用 platform 与纯 `LocationBlocker`，无独立 VM（无状态业务，符合 D12 简单读取）。
- **D6 UI 禁 `import uniffi.wxlike_ffi.*`**：`ui/v2/feature/` 内无真实 FFI import（`grep "import uniffi"` 仅命中注释中的说明文字）；HTTP 网关用 JDK `HttpURLConnection` + `org.json`。
- **D8 强类型路由**：`WxDestination.Call(conversationId: ConversationId, peerId: String, peerName: String, peerWxid: String="", kind: CallKind, isCaller: Boolean)`、`MediaPicker`（object）、`FavoritesSend(conversationId: ConversationId?)`；`WxDest` 携带 `destination`（`WxNav.kt:105`），结构化参数不退化裸 `String?`（`peerWxid` 为非空展示字符串，非路由 id）。
- **D9 图标只走 `WxIcons`**：新增 `object Call`/`object Media` 到 `WxIcons.kt:1336/1432`，沿用现有 DSL；页面无第三方图标库。
- **D10 能力走 `platform.api`**：相机/定位/相册复用 `discover/platform` 的 `rememberDiscoverPlatform()`（`CameraCaptureScreen.kt:32-33`、`LocationPickerSheet.kt:34`、`MediaPickerScreen.kt`），页面无散落 `ActivityResult`/`checkSelfPermission`；通话信令走 feature 层 HTTP 网关（D10 通话走 platform/api 风格）。
- **D12 简单读取不加 UseCase**：收藏/通话 HTTP 网关直接置于 feature 层。
- **禁改清单**：未编辑 `PagesA.kt`、`PagesD.kt`、`ui/share/**`、`BuiltInEmoji*`、`ui/v2/pages/contacts/**`、`ui/v2/pages/discover/**`（仅**只读复用** `platform/` 三文件）、`crates/ffi/**`；`ui/v2/pages/money/**` 仅 2 处样式/展示（§1.4），未改业务逻辑与后端调用；无任何 git 写操作。

---

## 6. 验证：测试与编译真实输出

### 6.1 纯逻辑 JUnit4（kotlinc 真跑）
命令（JDK17 + kotlin-compiler-embeddable 2.0.21 + junit 4.13.2 + hamcrest 1.3）：
```
java -cp kotlin-compiler-embeddable-2.0.21.jar:<gradle-cache 全量 jar> \
  org.jetbrains.kotlin.cli.jvm.K2JVMCompiler -cp <junit:hamcrest:stdlib> -d /tmp/callmedia-test-classes -jvm-target 17 -no-stdlib \
  <6 个纯 main 文件> <4 个测试文件>
java -cp /tmp/callmedia-test-classes:<junit:hamcrest:stdlib> org.junit.runner.JUnitCore \
  CallLogicTest MediaSelectionLogicTest FavoritesLogicTest LocationBlockerTest
```
真实输出：
```
JUnit version 4.13.2
.................
Time: 0.313

OK (17 tests)
```
覆盖：通话状态机合法/非法转移、session→phase 映射、时长格式化（0→00:00、65000→01:05、3661000→1:01:01）、大小框 swap 与 flip 独立、areaMode 三态；媒体多选上限 9/取消后可补/原图开关受配置约束/空选择禁发/载荷顺序；收藏 tab 过滤/搜索/先 tab 后 query/单选/日期；位置阻塞文案必含 msg.send/落库/气泡/不伪造。

### 6.2 `./gradlew :app:compileDebugKotlin --offline`（只 grep 自有路径）
命令（在 `apps/mobile-android`）：
```
JAVA_HOME=/home/user/toolchains/jdk17 \
ANDROID_HOME=/home/user/toolchains/android-sdk ANDROID_SDK_ROOT=/home/user/toolchains/android-sdk \
/home/user/toolchains/gradle-8.11.1/bin/gradle :app:compileDebugKotlin --offline --console=plain
```
- 整包 `BUILD FAILED`（exit 1），最终一次日志 `e:` 共 **1769** 条——按任务约定主要来自 `crates/ffi/generated/kotlin/.../wxlike_ffi.kt` 截断/未闭合注释与并行中的 money/PagesA 等文件，**不在本轮修复范围，未替别人修**。
- 过滤本任务自有路径，结果：
```
grep -E "ui/v2/feature/"            → （空，0 条）
grep -E "navigation/WxDestination.kt|ui/v2/WxNav.kt|ui/v2/WxTheme.kt|components/WxIcons.kt" → （空，0 条）
```
- 编译过程中曾出现并已修复的自有错误（均已复编清零）：两个 HTTP 网关误写 `java.io.HttpURLConnection`（应为 `java.net`）；`CallViewModel.kt:158` suspend `refreshIce()` 未在协程调用（改为 `viewModelScope.launch`）；`CallScreen.kt:115` 与 `RedPacketFlowPage.kt:207` 的 `padding(horizontal=,top=)` 非法重载（改为 `start/end/top`）；`MediaPickerScreen.kt` 预览浮层作用域（外层 Box 重新取 `previewReady`）。
- **money 两文件说明**：`TransferFlowPage.kt`/`RedPacketFlowPage.kt` 仍有错误，全部是 FFI 生成物符号缺失的级联（`Unresolved reference 'FfiFriend'/'FfiTransfer'/'FfiRedPacket'/'FfiWalletBalance'...` 及其下游 `friendId/payeeId/amountCents` 类型推断失败），根因是破损的生成 FFI；本轮新增的 `maskPayeeName`（L267）、标题应用（L423）、红包圆角卡片（L205-209）均**无任何错误**（已按行号核对日志）。未改动其 import 与业务调用。

---

## 7. BLOCKED（无设备 / 无通道，如实记录）

1. **无模拟器/真机**：相机预览/手电/翻转、定位授权、Photo Picker 的运行时行为与截图验收无法在本环境执行；代码编译通过但**运行时 BLOCKED**。
2. **通话无媒体通道**：后端无 SFU/TURN/DTLS-SRTP（`GET /api/call/ice` 返回 `enabled:false, reason:"turn_not_configured"`）。当前远端画面为“等待媒体通道”占位，语音仅头像；真实视频远端渲染、本地摄像头预览、模糊/切语音/翻转的媒体层实现待 WebRTC/SFU（Phase 2）。
3. **通话/收藏 HTTP 运行时需有效凭证**：网关 `token` 当前暂传 null（feature 层不持有登录态），运行时若 401 会进入明确 Failed/Unavailable，**不伪造成功**；Phase 2 由 data 层注入 `Authorization: Bearer <token>` 与 `ServerConfig.baseUrl`。
4. **拍摄快门未接入**：`discover/platform` 的 `DiscoverCameraApi` 仅暴露预览/手电/翻转，未暴露 still capture（ImageReader + JPEG 落盘）；快门当前 toast 明确阻塞、不生成假文件，`onCaptured` 回传通道已预留。
5. **位置发送服务端无 location 消息类型**：即使定位授权成功，“发送位置”仍展示阻塞说明（需 `msg.send` location kind + 落库/同步 + 气泡渲染），**绝不伪造已发送**；“共享实时位置”无实时通道，同样阻塞。
6. **媒体多选系统选择器待 platform 扩展**：现有 `platform.album.pickImage` 为单选 ImageOnly；多选网格 UI、9 上限、原图开关与载荷逻辑已真实可用，但系统级多选 Photo Picker（`PickVisualMedia` multiple）与多选 URI 批量回填需在 `discover/platform` 扩展（本轮禁改 discover，故只读复用）。

---

## 8. Phase 2 待办（附件面板 + 消息流，本轮刻意不做）

1. **附件面板（改造 `PagesA.kt`，本轮禁碰）**：保留现有真实入口 **收藏 / 文件 / 音乐 / 名片 / 转账 / 红包**（不得因截图少 4 项而删除）；把本轮独立路由接入面板：
   - 收藏 → `WxDestination.FavoritesSend(conversationId)`，选中后经 `FavoritesSendSender`（真实 forward/`msg.send`）发送；
   - 相册/拍摄 → `MediaPickerScreen(onSend=...)` / `CameraCaptureScreen(onCaptured=...)`，接真实分片上传 + `sendImage`（参考 PagesA 既有链路，只读参考）；
   - 位置 → `LocationPickerSheet`（在 location kind 上线前保持阻塞）；
   - 转账/红包 → 既有 `TransferFlowPage`/`RedPacketFlowPage`（已对齐视觉）。
2. **消息流改造**：图片/收藏/位置卡片气泡渲染、通话消息入口与通话页跳转（含被叫 `initialCallId`）、视频通话大小框与真实媒体层联动。
3. **通话媒体通道**：WebRTC + SFU/TURN + DTLS-SRTP、ICE 真实协商、远端/本地视频渲染、摄像头开关与权限、模糊/切语音/翻转的真实实现（VM 状态与 swap/flip 裁决已就绪）。
4. **platform 能力扩展（在 `discover/platform` 同一套上追加，不建第二套）**：相册多选 Photo Picker、相机 `takePicture`（JPEG 落盘）、定位坐标回传与逆地理。
5. **location 消息类型**：`msg.send` 新增 location kind、落库与多端同步、气泡地图卡片/点击导航。
6. **收藏发送器注入**：`FavoritesSendSender` 由聊天 data 层实现（转发收藏消息），替换 Phase 1 的 null 阻塞。
7. **来电推送/被叫接听**：推送唤起 `WxDestination.Call(isCaller=false, initialCallId=...)`，补齐来电响铃与 accept 链路的端到端验证。

---

## 9. 未触碰确认

- `ui/v2/pages/PagesA.kt`：本轮 0 次编辑（其 `M` 状态为并行语音代理改动）。
- `ui/v2/pages/PagesD.kt`、`ui/share/**`、`BuiltInEmoji*`、`ui/v2/pages/contacts/**`、`ui/v2/pages/discover/**`（仅只读复用 `platform/`）、`crates/ffi/**`：均未修改。
- 无 git 写操作（未 add/commit/stash/reset）。
- 无硬编码联系人/微信号/收藏内容/金额/照片；无假接通、假计时、假发送成功。
