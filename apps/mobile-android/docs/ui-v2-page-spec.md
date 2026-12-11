# UI v2 页面实现规范（冻结版 v1）

> 本文件是 27 个手机端页面的**唯一写法基准**。所有页面子代理必须严格遵守，
> 不要自创组件、不要改公共层、不要用网络图片、不要伪造后端成功。
>
> 基线代码（先读，再动手）：
> - `ui/v2/WxTheme.kt`：颜色 / 字号 / 尺寸 / 品牌文案 / `WxPage` 枚举
> - `ui/v2/components/WxComponents.kt`：组件库
> - `ui/v2/data/WxMock.kt`：演示数据
> - `ui/v2/WxNav.kt`：导航栈 + `LocalWxRepository` + `LocalWxToast`
> - `ui/v2/pages/ChatsPage.kt`：**列表页种子**（照着写）
> - `ui/v2/pages/MePage.kt`：**Tab 页种子**（照着写）
> - 设计基线：`design/ui-v2/prototype/src/components/phone/{PhoneWeChat,PhoneScreensA,PhoneScreensB,PhoneScreensC}.tsx`
> - 契约矩阵：`apps/mobile-android/docs/ui-v2-contract-matrix.md`

## 1. 视觉口径（必须一致）

| 项 | 值 |
| --- | --- |
| 页面底色 | `WxColor.page` #EDEDED；分组间隙 8~10dp |
| 卡片/列表 | `WxColor.card` 纯白，无圆角（列表）/ 8dp（卡片块） |
| 品牌绿 | `WxColor.green` #07C160（主按钮、Tab 选中、开关） |
| 分割线 | `WxColor.hair`，0.5dp，左缩进 16dp（带图标行 72dp） |
| 主文字 | `WxColor.ink` 15sp；次文字 11~12sp `ink3` |
| 顶栏 | 44dp 高（`WxTopBar`），一级页 46dp（`WxHomeTopBar`） |
| 底部 Tab | `WxTabBar`，56dp + 系统导航栏内边距 |
| 圆角 | 6 / 8 / 12 / 20dp |
| 头像 | `WxAvatar`，离线渐变+首字，尺寸 32/42/46/62 |
| 图片 | `WxPhoto(seed)` 渐变占位，**禁止任何 http 图片** |

## 2. 组件 API 速查（只用这些，别自己造）

```kotlin
WxScreen(bg = WxColor.page) { }                  // 页面壳：自动 statusBarsPadding
WxDarkScreen { }                                 // 深色全屏页（扫一扫/通话/短视频）
WxTopBar(title, subtitle, onBack, transparent, dark, actions)   // 二级页顶栏
WxHomeTopBar(title, actions)                     // 一级 Tab 页顶栏
WxIconBtn(icon, contentDescription, onClick, tint)              // 36dp 圆形点击区
WxCell(label, sublabel, badge, icon, trailing, showChevron, border, inset, onClick)
WxDivider(insetStart, color)
WxSectionLabel(text, trailing)
WxCardGroup { }                                  // 白色分组容器
WxSearchBar(hint, onClick) / WxSearchInput(value, onValueChange, hint)
WxTextField(value, onValueChange, placeholder, keyboardType)     // BasicTextField 包装
WxAvatar(name, size, radius, online, badge)
WxBadge(count) / WxBadge(text, small)
WxDot(color, size)
WxTile(icon, color, size, iconSize, radius)       // 彩色方块图标
WxPhoto(seed, modifier, corner, label)            // 离线渐变图片占位
WxSwitch(checked, onCheckedChange)
WxPrimaryButton(text, onClick, enabled)
WxOutlineButton(text, onClick, color)
WxStateBanner(text, tone = Info|Warn|Muted, action, onAction)    // 数据状态提示条
WxEmpty(title, desc, icon)
WxTabBar(active, onSelect, chatBadge, discoverDot)
WxToastHost(message)                              // 由 WxApp 统一渲染，页面只用 toast()
WxSheet(visible, onDismiss) { }                   // 底部面板
WxScrim(onDismiss) { }                            // 居中弹窗遮罩
```

页面内拿导航与提示：

```kotlin
val nav = ...            // 参数传入：fun XxxPage(nav: WxNav)
nav.push(WxPage.CHAT, "anna")   // 二级页
nav.pop()                       // 返回
nav.switchTab(WxPage.CHATS)     // 底部 Tab 切换（清栈）
nav.reset(WxPage.LOGIN)         // 登录/退出登录

val toast = LocalWxToast.current
toast("已复制")
val repo = LocalWxRepository.current   // CoreRepository?，null = 核心未就绪
```

## 3. 页面结构模板

**A. 底部 Tab 页**（CHATS/CONTACTS/DISCOVER/ME）

```
WxScreen {
    WxHomeTopBar(title = ..., actions = { ... })
    [可选 WxSearchBar]
    [WxStateBanner 数据状态]
    LazyColumn(Modifier.weight(1f)) { ... }
    WxTabBar(active = <本页>, onSelect = { nav.switchTab(it) })
}
```

**B. 二级页**

```
WxScreen {
    WxTopBar(title = "...", onBack = { nav.pop() }, actions = { ... })
    [WxStateBanner]
    LazyColumn(Modifier.weight(1f)) { ... }   // 或 Column + verticalScroll
}
```

**C. 全屏/沉浸页**（SCAN/CHANNELS/CALL/MOMENTS 顶部封面）

```
WxDarkScreen { Box(Modifier.weight(1f)) { 内容 } ; 底部操作条 }
```

## 4. 数据接入规范（最重要）

每个页面都要在代码顶部用一个 `val source` 注释 + 界面提示条说明数据来源，三种状态：

| 状态 | 触发条件 | UI 表达（必须） |
| --- | --- | --- |
| `已接入` | `repo != null` 且契约矩阵标 REAL/PARTIAL 且调用成功 | 正常渲染真实数据；`WxStateBanner` 用 Info 说明接的是哪个 action |
| `部分接入` | 真实契约缺字段（如 conv.list 无 last_text） | 真实字段照常渲染，缺失字段用中性占位（`—`/`群聊 · N 人`），banner 写明缺什么；**禁止编造** |
| `演示数据` | `repo == null` 或该页契约 MISSING | 用 `wxMock` 数据，banner 写 `演示数据 · 未连接本地核心`；**所有写操作（发送/支付/转账/领取）必须禁用或点击后只 toast `演示模式，未接入后端`，不能出现"发送成功"** |

硬性禁令：
- 不得出现"发送成功/支付成功/已领取"等成功文案，除非真实 action 返回成功。
- 不得把 `upload_id` 当 `media_id`、不得用本地随机数冒充服务端 id（对齐 `CoreRepository` 注释）。
- 真实调用失败必须显示 `message`，并提供"重试"。

## 5. 品牌替换表（不许出现第三方商标）

| 原型里的词 | 本项目用 |
| --- | --- |
| 微信 / WeChat / 微信logo | `WxLike` / `WxBrand.appName` |
| 微信号 | `WxLike 号`（`WxBrand.accountLabel`） |
| 微信红包 | 红包 |
| 微信支付 | `WxBrand.payName` |
| 朋友圈 | 动态 |
| 视频号 | 短视频 |
| 公众号 | 订阅号 |
| 搜一搜 | 搜索 |
| 12 亿用户 | `WxBrand.slogan`（连接每一次对话） |

原型里的微信双气泡 logo 一律不用；品牌标识用 `WxTile`/文字标记，不画任何第三方商标。

## 6. 每页必备要素（验收逐条对照）

| # | 页面 | 顶栏 | 必备模块 | 必须可跳转/可交互 |
| --- | --- | --- | --- | --- |
| 1 | CHATS | Home | 搜索条、置顶分组、未读徽标、折叠群聊、会话行 | → CHAT/SEARCH；「+」面板 |
| 2 | CHAT | Top | 消息气泡（文本/图片/语音/系统/转账/红包/文件/链接）、输入栏（语音/表情/加号/发送）、工具面板 | 返回、发送（真实/禁用）、`+` 面板 |
| 3 | CONTACTS | Home | 搜索、新的朋友/群聊/标签/订阅号 入口、字母分组、右侧索引条 | → PROFILE/NEWFRIENDS/OFFICIAL |
| 4 | PROFILE | Top | 头像/昵称/区域/备注、朋友圈缩略、更多信息分组 | → CHAT、返回 |
| 5 | NEWFRIENDS | Top | 申请列表 + 接受按钮（演示态禁用或标注）、添加朋友入口 | 返回 |
| 6 | OFFICIAL | Top | 订阅号列表（头像+名称+最近一条）、未读 | → READING |
| 7 | DISCOVER | Home | 动态/短视频/扫一扫/搜索/小程序/订阅号 入口 + 未读点 | 全部可跳转 |
| 8 | MOMENTS | Top | 封面图、头像、动态流（文字/九宫格图/点赞/评论）、发布入口 | 点赞/评论本地交互 |
| 9 | CHANNELS | Dark | 全屏视频占位、右侧点赞/评论/分享、底部作者与文案、进度条 | 点击暂停/播放状态 |
| 10 | MINI | Top | 搜索、最近使用网格、分类推荐 | 点击 toast |
| 11 | SEARCH | Top(输入) | 搜索历史、热搜、结果分类（聊天记录/联系人/文章） | → CHAT/READING |
| 12 | SCAN | Dark | 取景框四角、提示文案、相册/闪光灯/手动输入 | 返回、闪光灯切换 |
| 13 | READING | Top | 标题、作者/时间、正文段落、插图、底部互动栏（点赞/在看/分享/留言） | 返回、点赞本地状态 |
| 14 | LOCATION | Top | 地图占位（网格+标记）、共享成员列表、结束共享 | 返回 |
| 15 | ME | Home | 头像/昵称/WxLike 号/状态、服务、收藏/动态/卡包/表情、设置 | 全部可跳转 |
| 16 | STATUS | Top | 状态选择网格、可见范围、朋友状态列表 | 选择后本地生效 |
| 17 | MYCODE | Top | 二维码卡片（本地绘制）、换样式、保存提示 | 切换样式 |
| 18 | FAVORITES | Top | 分类 Tab（全部/图片/链接/文件/语音）、条目列表、搜索 | 分类切换 |
| 19 | CARDS | Top | 会员卡/券/票 卡片列表、卡包分类 | 点击 toast |
| 20 | STICKERS | Top | 表情网格、已添加/更多、添加表情入口 | 点击 toast/选中态 |
| 21 | SETTINGS | Top | 分组设置项、开关（通知/隐私）、关于版本、退出登录 | 开关生效；退出 → LOGIN |
| 22 | LOGIN | 无 | 品牌区、手机号+验证码主路径、Tab：验证码/扫码/账号密码、协议勾选、演示入口 | 真实调用失败要显示错误；演示入口 → CHATS |
| 23 | WALLET | Top | 余额卡、服务九宫格、交易记录 | → PAY/TRANSFER/REDPACKET |
| 24 | PAY | Top | 收/付款切换、二维码占位、付款方式、说明 | Tab 切换 |
| 25 | TRANSFER | Top | 收款人、金额输入（自定义数字键盘）、备注、转账按钮 | 未接入时按钮禁用+提示 |
| 26 | REDPACKET | Top | 红包封面、金额/留言、开红包本地动画、领取记录 | 打开动画（本地） |
| 27 | CALL | Dark | 全屏视频占位、计时、静音/挂断/翻转控制、对方昵称 | 挂断 → 返回 |

## 7. 代码要求

- 每个页面一个 `@Composable fun XxxPage(nav: WxNav, arg: String? = null)`，**签名不许改**（`WxNav.kt` 已按此接线）。
- 只允许改自己负责的文件；公共层（Theme/Components/MockData/WxNav）有问题就在回报里说明，不要私自改。
- 页面文件内私有 Composable 前缀 `private`，避免污染同名。
- 不用 `WxStubPage`、不写 `TODO()`、不留空白页；每个页面至少有一个可见的标题 + 内容区。
- 长列表用 `LazyColumn`；固定内容用 `Column + verticalScroll`。
- 不新增第三方依赖、不新增图片资源、不引入 `androidx.navigation`。
- 自检命令：`bash scripts/ui/compile-check.sh`（并发时会排队，不要 kill 掉别人的构建）。

## 8. 回报格式（子代理交付）

1. 一句话结论（本组页面是否全部实现、编译是否通过）。
2. 页面清单表：`页面 | 文件 | 数据状态(已接入/部分接入/演示) | 关键交互 | 契约依据`。
3. 编译结果：命令 + 退出码 + 最后 5 行输出。
4. 遗留问题：需要公共层或其他组配合的点。
