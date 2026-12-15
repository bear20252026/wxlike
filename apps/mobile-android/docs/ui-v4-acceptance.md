# WxLike 0.2.2-ui 最终验收文档（v4 轮）

- 版本：`versionCode=4` / `versionName="0.2.2-ui"`
- 验收日期：2026-12-08
- 验收范围：v3 11 页 + v4 17 页 = **28 页**全量离屏截图与并排对照、按钮/图标差异汇总、APK 构建与静态可启动性验证、交付目录归档。
- 上一版基线：0.2.1-ui（35,367,327 B，sha256 `421293d49ea878dd2067ea9117bc10026328a448667733d838da122a2051706e`）。

---

## §1 交付物与静态验证口径

### 1.1 APK

| 项 | 值 |
|---|---|
| 交付路径 | `/home/user/Doubao/chats/38455306599034882/wxlike-0.2.2-ui-debug.apk` |
| 构建产物源路径 | `wxlike-audit/apps/mobile-android/app/build/outputs/apk/debug/app-debug.apk` |
| 字节数 | **35,674,664 B**（约 34.02 MiB；较 0.2.1 的 35,367,327 B 增加 307,337 B） |
| sha256 | `aa305389fc08c77fe7d80ef080db558da6bacb03eefcb3e2aa42d649b7e478f3` |
| 包名 | `com.wxlike.mobile` |
| versionCode / versionName | `4` / `0.2.2-ui` |
| minSdk / targetSdk / compileSdk | `26` / `35` / `35` |
| launchable-activity | `com.wxlike.mobile.MainActivity`（aapt2 badging 解析成功，label 为空、icon 为空，沿用 manifest 主题） |
| 签名 | AGP debug 签名（minSdk26 走 APK Signature Scheme v2/v3，META-INF 无 v1 `.RSA/.SF/.MF` 属正常） |

### 1.2 静态可启动性验证（本机无 emulator / system-image，无法真机启动）

本版启动验证采用「**静态可启动性 + 28 页离屏渲染等价证据**」口径：

1. `aapt2 dump badging`：包名、versionCode/Name、minSdk/targetSdk、`launchable-activity=com.wxlike.mobile.MainActivity` 均正确解析。
2. `unzip -t`：`No errors detected in compressed data`；`AndroidManifest.xml`、`resources.arsc`、13 个 `classes*.dex` 均在包内。
3. dex 符号抽查（`unzip -p … classes6.dex | strings`）：
   - `Lcom/wxlike/mobile/MainActivity;`（启动 Activity）存在；
   - `Lcom/wxlike/mobile/ui/v2/pages/PaymentChatPageKt;`、`…/GroupInfoPageKt;`、`…/StoragePageKt;` 三个 v4 新页面类均在 `classes6.dex`。
4. 原生库：`lib/arm64-v8a`、`lib/armeabi-v7a`、`lib/x86_64` 三个 ABI，各含 `libandroidx.graphics.path.so`、`libjnidispatch.so`、`libwxlike_ffi.so`。
5. 28 页离屏渲染等价证据：v3 11 页（360×800dp）与 v4 17 页（400×890dp）均由 Paparazzi 离屏渲染出图，`_status.tsv` 全部 OK、FAILED=0，且每页对照图左右两栏非空（见 §6）。

> 真机启动命令（交付后在已连接设备上执行）：
> `adb install -r /home/user/Doubao/chats/38455306599034882/wxlike-0.2.2-ui-debug.apk`
> 安装后在启动器点击「WxLike 原生壳」（`com.wxlike.mobile.MainActivity`）进入；16 条新路由的真机手点走查见 §5。

### 1.3 其他交付物

- 对照图：`audit-final/compare-v3/`（11 张 `NN-*-compare.png` + `diff-report.md` + `_index.png`）、`audit-final/compare-v4/`（17 张 + `diff-report-v4.md` + `_index.png`）。
- 实现截图：`audit-final/shots-v3/`（32 张，含 11 目标页）、`audit-final/shots-v4/`（17 张目标页）；归档精选 28 张入 `deliverable-0.2.2/shots/`。
- 汇总报告：`audit-final/差异清单.md`（28 页 MAE 总表 + 按钮/图标专节）。
- 归档目录：`deliverable-0.2.2/`（见 §7）。

---

## §2 28 路由与页面清单（v3 30 路由 + v4 新增 16 枚举）

`WxPage` 枚举共 **46** 项 = v3 **30** + v4 **16**；`WxNav.kt` 的 `when` 分发 46/46 全覆盖。28 页交付 = v3 设计稿 11 页 + v4 设计稿 17 页。

### 2.1 v3 30 路由（回归基线，其中 11 页为本轮 v3 验收目标）

| 类别 | 路由（WxPage） |
|---|---|
| 主导航/列表 | CHATS（01 聊天列表✅）、CONTACTS（02 通讯录✅）、DISCOVER（03 发现✅）、ME（04 我✅） |
| 聊天/会话 | CHAT、PROFILE、NEWFRIENDS、OFFICIAL |
| 发现子页 | MOMENTS、CHANNELS、MINI、SEARCH、SCAN、READING、LOCATION |
| 我/钱包 | STATUS、MYCODE、FAVORITES（06 收藏✅）、CARDS、STICKERS（09 精选表情✅）、SETTINGS（11 设置✅）、LOGIN、WALLET（05 服务✅）、PAY、TRANSFER、REDPACKET、CALL |
| 朋友圈/卡包/表情 | MOMENTS_HOME（07 朋友圈主页✅）、SHOP_CARDS（08 小店与卡包✅）、STICKER_WORK（10 贴图作品✅） |

> 注：v3 截图台按 8 个源文件组（ChatsPage/MePage/ChatPageScreen–F）渲染全部 30 路由（本轮实出 32 张，含 ChatPageAttach/ChatPageGroup 两个 v4 聊天变体在 v3 视口的额外渲染）；归档只取 11 张 v3 目标页。

### 2.2 v4 新增 16 枚举（14 个新页面路由 + 2 个复用 CHAT 的组件态）

| # | 枚举 | 类型 | 对应 v4 稿面 | 实现 |
|---:|---|---|---|---|
| 1 | GROUP_INFO | 新增页面 | 03 群聊信息 | `GroupInfoPage.kt` |
| 2 | SETTINGS_OTHER | 新增页面 | 05 其他功能 | `SettingsOtherPage.kt` |
| 3 | CHAT_HISTORY | 新增页面 | 06 聊天记录管理 | `ChatHistoryPage.kt` |
| 4 | AV_CALL_SETTINGS | 新增页面 | 07 音视频通话 | `AvCallSettingsPage.kt` |
| 5 | CHAT_SETTINGS | 新增页面 | 08 聊天设置 | `ChatSettingsPage.kt` |
| 6 | MORE_SETTINGS | 新增页面 | 09 更多 | `MoreSettingsPage.kt` |
| 7 | STORAGE | 新增页面 | 10 存储空间 | `StoragePage.kt` |
| 8 | FRIEND_PERMISSIONS | 新增页面 | 11 朋友权限 | `FriendPermissionsPage.kt` |
| 9 | DISPLAY_SETTINGS | 新增页面 | 12 界面与显示 | `DisplaySettingsPage.kt` |
| 10 | NOTIFICATION_SETTINGS | 新增页面 | 13 通知 | `NotificationSettingsPage.kt` |
| 11 | PRIVACY_PERMISSIONS | 新增页面 | 14 个人信息与权限 | `PrivacyPermissionsPage.kt` |
| 12 | ACCOUNT_SECURITY | 新增页面 | 15 账号安全 | `AccountSecurityPage.kt` |
| 13 | PROFILE_EDIT | 新增页面 | 16 个人资料 | `ProfileEditPage.kt` |
| 14 | PAY_CHAT | 新增页面 | 17 支付会话 | `PaymentChatPage.kt` |
| 15 | CHAT_EMPTY_STATE | 组件态（复用 CHAT） | 01 聊天详情-空态 | `ChatPage(chatId=null)` → `ChatEmptyNavBar` + 空正文 |
| 16 | CHAT_ATTACHMENT_SHEET | 组件态（复用 CHAT） | 02 聊天附件面板 | `ChatPage` 内 `showAttach` → `ChatAttachPanelV4` |

### 2.3 v4 17 稿面与路由映射（3 页复用 CHAT，14 页新增）

- **复用 CHAT（3 页）**：01 空态（`chatId=null` + CHAT_EMPTY_STATE）、02 附件面板（`showAttach` + CHAT_ATTACHMENT_SHEET）、04 群聊详情（`isGroup/chatId` 群聊分支，`ChatGroupNavBar`）。
- **新增路由（14 页）**：03 GROUP_INFO、05 SETTINGS_OTHER、06 CHAT_HISTORY、07 AV_CALL_SETTINGS、08 CHAT_SETTINGS、09 MORE_SETTINGS、10 STORAGE、11 FRIEND_PERMISSIONS、12 DISPLAY_SETTINGS、13 NOTIFICATION_SETTINGS、14 PRIVACY_PERMISSIONS、15 ACCOUNT_SECURITY、16 PROFILE_EDIT、17 PAY_CHAT。

> 路由枚举未新增/删除/改名（仍为 46 项）；16 条新枚举均在 `WxNav.kt` 有分发分支，14 个新页面函数均存在（`audit-v3.sh` 的函数名启发式对 `PAY_CHAT`（枚举缩写 PAY vs 函数 PaymentChat）与 2 个复用态报 3 条误报，nav 分支 46/46 PASS，属脚本命名启发式限制，非缺页）。

---

## §3 v4 17 页逐页「稿面实测 → 实现」摘要表（含 MAE 与保留差异）

> MAE 为归一到 600×1336 后的 RGB 平均绝对误差；详细分段见 `compare-v4/diff-report-v4.md`。

| # | 页面 | MAE | 稿面实测要点 | 实现要点 | 保留差异 / 原因 |
|---:|---|---:|---|---|---|
| 01 | ChatPage 空态 | 6.06 | 导航返回+「…」，正文 #EFEFEF 全空，底部输入栏 | `ChatEmptyNavBar` + `chatId==null` 空正文（无占位字）+ 输入栏 | 真机灵动岛/状态栏不渲染；输入栏图标抗锯齿 |
| 02 | ChatPageAttach 附件面板 | 8.73 | 输入栏 + 4+3 七宫格（相册/拍摄/位置/收藏/个人名片/文件/音乐） | `ChatAttachPanelV4` 白底 57dp 圆角 16dp 磁贴 + `Attach.*` 深色矢量 + 框内麦克风 | 图标线宽略细于稿面粗实心 glyph；顶部 chrome 缺失 |
| 03 | GroupInfoPage 群聊信息 | 22.42 | 「聊天信息(376)」+5 列成员+更多群成员+群资料组+查找聊天记录 | `WxMemberGrid` 5 列 + 虚线「+」格 + 灰色更多行 #858585 + 群资料/设置组 | 成员头像真实照片→灰块（中性化，MAE 主因）；稿面仅露免打扰行，下半部按 v3 语义补齐 |
| 04 | ChatPageGroup 群聊详情 | 6.48 | 群系统消息流、群名(376)、865 未读胶囊、输入栏 | `ChatGroupNavBar`（标题→GROUP_INFO、「…」→CHAT_SETTINGS）+ `GroupSystemStream` | 系统消息为演示 mock；头像/表情占位 |
| 05 | SettingsOtherPage 其他功能 | 2.92 | 两组通栏白卡、56dp 行、#E7E7E7 左缩进分割线 | 朋友圈/听一听、发现页管理/辅助功能两组；「朋友圈」→动态入口 | 品牌中性化（朋友圈→动态）；其余 toast |
| 06 | ChatHistoryPage 聊天记录管理 | 5.20 | 两张 12dp 圆角白卡 + 24dp 图标 + 底部清空 | 导出/时钟两枚 `Common.Export/HistoryClock` + 自绘二次确认卡 | 图标为矢量近似；清空仅 toast 不真删 |
| 07 | AvCallSettingsPage 音视频通话 | 2.98 | 单组白卡、51×31 开态绿开关、两行说明 | 开态 #07C160 开关 + 13sp #B2B2B2 说明 | 开关只读演示态 |
| 08 | ChatSettingsPage 聊天设置 | 11.73 | 三组白卡、多个开关与说明 | 聊天背景/听筒/独立发送/图片搜索/转文字/自动下载等开关组 | 导航标题「聊天设置」vs 稿面「聊天」（语义命名）；说明换行度量差；稿面无记录行故不接 CHAT_HISTORY |
| 09 | MoreSettingsPage 更多 | 7.97 | 四组白卡、双开开关 | 未成年人/关怀/声音增强/自动保存/系统权限/表情 | 稿面无存储行故不接 STORAGE；部分说明语义补全 |
| 10 | StoragePage 存储空间 | 14.83 | 分段进度条+图例+9.8GB+四张分类卡+底部裸行 | 绿/黄 #FFBB05/灰 #D5D5D5 进度条 + 四卡 + 三枚 52dp 清理钮 | 清理钮卡内右上顶对齐（稿面偏居中）；按钮圆角观感差；清理仅 toast |
| 11 | FriendPermissionsPage 朋友权限 | 9.36 | 验证开关、添加方式、分区、仅聊天/动态/视频号/运动、黑名单 | 同结构 + 中性化文案 | 朋友圈→动态、微信运动→WxLike 运动、视频号→短视频；开关只读 |
| 12 | DisplaySettingsPage 界面与显示 | 3.88 | 深色/横屏/字体/多语言/翻译两组 | 同结构，写操作 toast | 演示态 |
| 13 | NotificationSettingsPage 通知 | 9.09 | 消息/音视频通知、声音震动、提示音铃声分区 | 同结构 + 来电铃声行 | 「前往系统设置」为 toast；开关只读 |
| 14 | PrivacyPermissionsPage 个人信息与权限 | 3.97 | 三枚 chevron 行 + 底部两枚蓝色协议链接 | 授权/广告/导出 + 《隐私保护指引摘要》《隐私保护指引》 | 点击仅 toast |
| 15 | AccountSecurityPage 账号安全 | 9.52 | 密码/声音锁/应急联系人/登录设备/更多安全 + 安全中心 | 同结构 + WxLike 安全中心 | 微信安全中心→WxLike 安全中心；稿面无红字注销行故未补 |
| 16 | ProfileEditPage 个人资料 | 11.55 | 首组 9 行、头像尾槽、右侧值、chevron | 头像/名字/性别/地区/手机/WxLike 号/二维码/拍一拍/签名 + 铃声/地址/发票 | 末行裁切仅露「豆」→补「更多资料」；头像/名字 toast；WxLike 号 wxlike_ 前缀 |
| 17 | PaymentChatPage 支付会话 | 15.61 | 收款到账卡 ¥20.00 + 账单卡 ¥3.88 + 底部四格操作栏 | 两张白卡 + 固定操作栏（键盘/账单/支付服务/优惠） | 第二张卡补「支付账单」标题（稿面 logo 残缺）；导航图标组受 WxNavBar 槽位约束；微信支付→WxLike 支付 |

> v3 11 页逐页 MAE 与保留差异见 `audit-final/差异清单.md` 第二节；本轮 v3 MAE：StickersPage 31.45、ShopCardsPage 30.25、ChatsPage 20.36、MomentsHomePage 20.31、ContactsPage 18.24、WalletPage 14.20、FavoritesPage 12.31、SettingsPage 10.47、StickerWorkPage 9.78、DiscoverPage 9.53、MePage 6.33。高 MAE 主要由第三方素材灰块化与状态栏/字体度量系统性贡献，结构与行组均对齐。

---

## §4 按钮 / 图标 1:1 结论

### 4.1 已修项（本轮核验在码）

**v3 三份审计（`icon-button-audit/`）经 0.2.1 精修轮次 + 第六轮页面层修复后：**

- 图标库/组件层：01 顶左两点 `Nav.MoreTwo`（WxIcons.kt:124，ChatsPage.kt:97）；03 短视频 `ShortVideo`（:276）、推荐星花 `Recommend`（:309）；04 状态圆钮 C 弧 `StatusArc`（MePage.kt:143）；05 钱包 5 枚轮廓重画；07 实心相机/锁/气泡（WxIcons.kt:902/921/938）；08 卡包双色/双爱心/秒杀描边/满减日历 + 角标 `small`（WxBrandIcons.kt:135-150）。
- 页面/参数层（第六轮）：06/09/11 搜索框居中只读（原D合集.kt:1056/1313/1444）；09 下划线 78dp（原D合集.kt:1296）；10 主按钮 168×42dp（PagesF.kt:575-580）；11 Cell 底色维持 #FFFFFF。

**本轮 v4 控件级修整（v4 定稿轮落地，逐项核验）：**

| 控件 | 位置 | 修整 |
|---|---|---|
| 输入栏麦克风 | `ui/v2/pages/chat/ChatPageScreen.kt:432` | 附件面板展开时 `trailingIcon` 切 `WxIconsV4.Chat.Mic` |
| 七宫格实心图标 | `ui/v2/pages/chat/ChatPageScreen.kt:664/702`、`components/WxIconsV4.kt:164-239` | `ChatAttachPanelV4` + `AttachTileV4`，白底 57dp 圆角磁贴 + `Attach.*` 七枚深色矢量 |
| 群成员更多行灰色 | `components/WxChat.kt:327/367` | `moreColor=#FF858585`（弃用旧蓝灰 #576B95） |
| 清理按钮 52dp | `pages/StoragePage.kt:134/148/162` | 三枚 `WxActionButton` 统一 `width=52.dp` |
| 聊天记录两枚图标 | `pages/ChatHistoryPage.kt:66/74`、`WxIconsV4.kt:96/106` | 补 `Common.Export` / `Common.HistoryClock` 24dp 线性矢量 |

### 4.2 未 1:1 的诚实清单（保留及原因）

1. 第三方真实素材（头像/商品/表情/封面/二维码/群成员照片）一律灰块或语义矢量占位——品牌中性化硬约束。
2. IC-05-18/19/20 购物消费三图标稿面无像素，保留语义矢量待补切图。
3. 08 双爱心白分隔线受单色矢量 tint 限制，保留近似。
4. 01 公众号/服务号蓝块内部用矢量「订/服」而非汉字，避免字形版权/渲染差异。
5. 02 功能方块 33dp vs 稿面约 37dp、05 网格标签 13sp vs 12sp、09 缩略图 56dp vs 约 49dp 等 1–4dp 口径差，以设计令牌为准。
6. 通话类 4 枚为语义补全（v3 11 页稿面不含通话页）。
7. 按压/禁用态静态截图不可验，源码层已实现按压 #E9E9E9 罩、禁用 40% 透明，留真机交互验证。
8. Paparazzi 无系统状态栏/字体度量，对照脚本补 46.7dp（v4）/73px（v3）色带，MAE 含此系统差。
9. v4 写操作均为 toast 演示态，不伪造成功/跳转；06 清空、10 清理不真删。
10. 03 群设置下半部、16 末行「更多资料」、17 账单卡标题为稿面残缺/不可见处的语义补齐，已在 KDoc 与差异清单声明。

---

## §5 16 条新路由入口走查表（起点 → 点击位置 → 目标页）

> 证据口径：本机无 emulator，无法真实手点；下表以 **代码 onClick/grep 双证据 + 该页离屏渲染图** 作为等价证据。真机执行 `adb install -r` 后按「点击位置」列在设备上复核即可（每条均给出源文件:行）。16 条新枚举全部覆盖；其中 15/16 为真实 `nav.push` 入口，第 15、16 条为复用 CHAT 的页内组件态（无独立 push，由 CHAT 页内状态承接）。

| # | 新路由 | 起点 | 点击位置（代码证据） | 目标页 | 渲染证据 |
|---:|---|---|---|---|---|
| 1 | GROUP_INFO | 群聊会话页（04） | 聊天顶栏标题 `onTitle` → `nav.push(GROUP_INFO)`（`ui/v2/pages/chat/ChatPageScreen.kt:355`，`ChatGroupNavBar`） | 群聊信息 03 | `shots-v4/GroupInfoPage.png` |
| 2 | SETTINGS_OTHER | 我 → 设置 | 「通用」组 →「其他功能」行（`pages/原D合集.kt:1467`） | 其他功能 05 | `SettingsOtherPage.png` |
| 3 | CHAT_HISTORY | 我 → 设置 | 「功能」组 →「聊天记录管理」行（`pages/原D合集.kt:1475`） | 聊天记录管理 06 | `ChatHistoryPage.png` |
| 3b | CHAT_HISTORY（第二入口） | 群聊信息 03 | 「查找聊天记录」行（`pages/GroupInfoPage.kt:113`，`WxSettingsRow` onClick） | 聊天记录管理 06 | `ChatHistoryPage.png` |
| 4 | AV_CALL_SETTINGS | 我 → 设置 | 「功能」组 →「音视频通话」行（`pages/原D合集.kt:1474`） | 音视频通话 07 | `AvCallSettingsPage.png` |
| 5 | CHAT_SETTINGS | 我 → 设置 | 「功能」组 →「聊天」行（`pages/原D合集.kt:1473`） | 聊天设置 08 | `ChatSettingsPage.png` |
| 5b | CHAT_SETTINGS（第二入口） | 聊天页（01/04） | 顶栏右上「…」`onMore`（`ui/v2/pages/chat/ChatPageScreen.kt:356` 群聊、`:360` 空态） | 聊天设置 08 | `ChatSettingsPage.png` |
| 6 | MORE_SETTINGS | 我 → 设置 | 「通用」组 →「更多」行（`pages/原D合集.kt:1466`） | 更多 09 | `MoreSettingsPage.png` |
| 7 | STORAGE | 我 → 设置 | 「通用」组 →「存储空间」行（`pages/原D合集.kt:1465`） | 存储空间 10 | `StoragePage.png` |
| 8 | FRIEND_PERMISSIONS | 我 → 设置 | 「通用」组 →「朋友权限」行（`pages/原D合集.kt:1464`） | 朋友权限 11 | `FriendPermissionsPage.png` |
| 9 | DISPLAY_SETTINGS | 我 → 设置 | 「通用」组 →「界面与显示」行（`pages/原D合集.kt:1463`） | 界面与显示 12 | `DisplaySettingsPage.png` |
| 10 | NOTIFICATION_SETTINGS | 我 → 设置 | 「通用」组 →「通知」行（`pages/原D合集.kt:1462`） | 通知 13 | `NotificationSettingsPage.png` |
| 11 | PRIVACY_PERMISSIONS | 我 → 设置 | 「账号」组 →「个人信息与权限」行（`pages/原D合集.kt:1456`） | 个人信息与权限 14 | `PrivacyPermissionsPage.png` |
| 12 | ACCOUNT_SECURITY | 我 → 设置 | 「账号」组 →「账号安全」行（`pages/原D合集.kt:1455`） | 账号安全 15 | `AccountSecurityPage.png` |
| 13 | PROFILE_EDIT | 我 → 设置 | 「账号」组 →「个人资料」行（`pages/原D合集.kt:1454`） | 个人资料 16 | `ProfileEditPage.png` |
| 13b | PROFILE_EDIT（第二入口） | 我页（04） | 头像/昵称整行 `.clickable { nav.push(PROFILE_EDIT) }`（`pages/MePage.kt:111-113`） | 个人资料 16 | `ProfileEditPage.png` |
| 14 | PAY_CHAT | 我 → 设置 | 「功能」组 →「支付消息」行（`pages/原D合集.kt:1476`） | 支付会话 17 | `PaymentChatPage.png` |
| 14b | PAY_CHAT（第二入口） | 服务页（05 服务） | 「支付消息」cell `onClick`（`pages/PagesE.kt:100-111`） | 支付会话 17 | `PaymentChatPage.png` |
| 15 | CHAT_EMPTY_STATE（组件态） | 聊天列表 → 无消息新会话 | 进入 `CHAT` 且 `chatId==null`：`ChatEmptyNavBar`（`ui/v2/pages/chat/ChatPageScreen.kt:358-361`）+ 空正文分支（`:391`） | 01 聊天空态 | `ChatPage.png`（1200×2670） |
| 16 | CHAT_ATTACHMENT_SHEET（组件态） | 聊天页输入栏 | 输入栏「+」`onPlus`（`ui/v2/pages/chat/ChatPageScreen.kt:430`）置 `showAttach=true` → `ChatAttachPanelV4`（`:437`） | 02 附件面板 | `ChatPageAttach.png`（1200×2670） |

**走查覆盖说明**：14 个新页面路由均有 ≥1 条真实 `nav.push` 入口（其中 CHAT_HISTORY/CHAT_SETTINGS/PROFILE_EDIT/PAY_CHAT 各有 2 条入口）；第 15、16 条为复用 CHAT 的组件态，无独立 push，由聊天页内状态承接，已在 §2.3 注明。设置页 13 行 v4 入口（账号 3 + 通用 6 + 功能 4）与任务提示一致；「插件功能」「关于与演示数据」为 toast/对话框，非路由。

---

## §6 构建与截图验证记录

### 6.1 离屏截图（两次跑，目录每次启动被清空，已分别立即备份）

| 轮次 | 视口 | 命令要点 | 组/页 | 结果 |
|---|---|---|---|---|
| v3 首跑 | 600×1336 @267（360×800dp） | `ONLY_GROUPS="ChatsPage.kt,MePage.kt,ui/v2/pages/chat/ChatPageScreen.kt,PagesB.kt,PagesC.kt,原D合集.kt,PagesE.kt,PagesF.kt" bash shoot-all.sh` | 8 组 / 32 张 | **OK=32 FAILED=0**；11 目标页齐全且均 600×1336；已备份 `audit-final/shots-v3/`（32 PNG + `_status.tsv`） |
| v4 首跑 | 1200×2670 @480（400×890dp） | `SHOT_W=1200 SHOT_H=2670 SHOT_DPI=480 ONLY_GROUPS="ui/v2/pages/chat/ChatPageScreen.kt,GroupInfoPage.kt,SettingsOtherPage.kt,ChatHistoryPage.kt,AvCallSettingsPage.kt,ChatSettingsPage.kt,MoreSettingsPage.kt,StoragePage.kt,FriendPermissionsPage.kt,DisplaySettingsPage.kt,NotificationSettingsPage.kt,PrivacyPermissionsPage.kt,AccountSecurityPage.kt,ProfileEditPage.kt,PaymentChatPage.kt" bash shoot-all.sh` | 15 组 / 20 张 | **OK=20 FAILED=0**；17 目标页齐全且均 1200×2670（含 01/02 ChatPage/ChatPageAttach）；已备份 `audit-final/shots-v4/`（17 PNG + `_status.tsv`） |
| MePage 品牌修复重拍 | 600×1336 | `ONLY_GROUPS="MePage.kt" bash shoot-all.sh` | 1 组 / 1 张 | **OK=1 FAILED=0**；刷新 `shots-v3/MePage.png` |

- 对照生成：v3 `python3 v3-snapshot/make_compare.py` → `compare=30, metrics=11, failed=0`；v4 `python3 v4-audit/make_compare_v4.py` → **17/17**、无缺图。
- 28 张归档对照图均能打开，左右两栏标准差均 >0（非空）；v3 对照 1200×1473、v4 对照 1200×1400。
- 截图过程无 FAILED 页，未发生因缺页/错位而改页面或路由的情况；唯一代码改动为品牌词 `wxid_` 修复（见 §6.4）。

### 6.2 APK 构建

- 命令：`bash wxlike-audit/scripts/ui/build-apk.sh`（自带 flock，未与截图并发）。
- 结果：`BUILD SUCCESSFUL in 2m 1s`，38 actionable tasks（15 executed、23 up-to-date），`APK_BUILD_EXIT=0`。
- 版本改动：仅 `app/build.gradle.kts:27-28` 两行 `versionCode=4`、`versionName="0.2.2-ui"`（未改其他配置）。

### 6.3 静态验证

- `aapt2 dump badging`：package `com.wxlike.mobile`、versionCode 4、versionName 0.2.2-ui、minSdk 26、targetSdk 35、launchable `com.wxlike.mobile.MainActivity`。
- `unzip -t`：No errors detected；13 个 dex（classes.dex + classes2–13.dex）。
- `lib/`：arm64-v8a / armeabi-v7a / x86_64，各含 `libandroidx.graphics.path.so`、`libjnidispatch.so`、`libwxlike_ffi.so`。
- dex 符号：`MainActivity`、`PaymentChatPageKt`、`GroupInfoPageKt`、`StoragePageKt` 均在 `classes6.dex`。

### 6.4 品牌中性化复查

- `audit-v3.sh`：`WxPage` 枚举 46、`WxNav` 分支 46/46；品牌词（微信/朋友圈/公众号/服务号/视频号/Q币/腾讯等）在 `pages/`、`components/`、`WxTheme.kt` 零命中（注释行除外）。
- `wxid_` 残留：本轮发现并修复 `MePage.kt:121` 活字符串与 `WxTheme.kt:188` 注释，统一为 `wxlike_`；修复后重拍 MePage。
- `audit-v3.sh` 报 3 条硬失败均为脚本函数名启发式误报：`PAY_CHAT`（枚举缩写 PAY vs 函数 `PaymentChatPage`）、`CHAT_EMPTY_STATE`/`CHAT_ATTACHMENT_SHEET`（复用 ChatPage 的组件态，无独立函数）；nav 分发与页面函数实际齐全。

---

## §7 文件索引

### 7.1 交付目录 `deliverable-0.2.2/`（主项目目录下）

```
deliverable-0.2.2/
├── compare-v3/                         # 11 张 NN-*-compare.png + diff-report.md + _index.png
├── compare-v4/                         # 17 张 NN-*-compare.png + diff-report-v4.md + _index.png
├── shots/                              # 28 张实现图（v3 11 张 600×1336 + v4 17 张 1200×2670）
└── docs/
    ├── ui-v4-acceptance.md             # 本验收文档
    ├── ui-v4-spec.md                   # v4 设计规范（用户提供）
    ├── ui-v3-spec.md                   # v3 设计规范
    ├── 差异清单.md                      # 28 页 MAE 总表 + 按钮/图标差异专节
    ├── pages-01-02-05.md               # icon-button-audit 三份
    ├── pages-03-04-07.md
    └── pages-06-08-09-10-11.md
```

### 7.2 工作目录 `audit-final/`

- `shots-v3/`（32 PNG + `_status.tsv`，v3 首跑全量备份）、`shots-v4/`（17 PNG + `_status.tsv`）。
- `compare-v3/`（脚本全量 30 张对照 + `diff-report.md` + `_index.png`）、`compare-v4/`（17 张 + `diff-report-v4.md` + `_index.png`）。
- `差异清单.md`。

### 7.3 源码与构建

- 版本：`wxlike-audit/apps/mobile-android/app/build.gradle.kts:27-28`（versionCode 4 / 0.2.2-ui）。
- 路由：`app/src/main/java/com/wxlike/mobile/ui/v2/WxTheme.kt`（WxPage 46 项）、`WxNav.kt`（46 分支）。
- v4 页面：`app/src/main/java/com/wxlike/mobile/ui/v2/pages/{GroupInfoPage,SettingsOtherPage,ChatHistoryPage,AvCallSettingsPage,ChatSettingsPage,MoreSettingsPage,StoragePage,FriendPermissionsPage,DisplaySettingsPage,NotificationSettingsPage,PrivacyPermissionsPage,AccountSecurityPage,ProfileEditPage,PaymentChatPage}.kt`。
- APK：`/home/user/Doubao/chats/38455306599034882/wxlike-0.2.2-ui-debug.apk`。

### 7.4 遗留问题（不阻塞交付）

1. 本机无 emulator/system-image，未做真机启动与点击；静态口径 + 28 页离屏渲染等价证据已在 §1.2 说明，真机按 §5 与 `adb install -r` 复核。
2. 第三方素材（头像/商品/表情/封面/二维码）按品牌中性化以灰块/矢量占位，MAE 偏高（Stickers/ShopCards/GroupInfo/PaymentChat/Storage）主要源于此，非布局错位。
3. IC-05-18/19/20 等少量图标稿面无像素，保留语义矢量待设计切图；v4 写操作均为 toast 演示态，无真实后端。
4. `audit-v3.sh` 函数名启发式对 PAY_CHAT 缩写与 2 个复用组件态报误报，nav 分支与页面函数实际齐全（§6.4）。

## 附录：收口补修（打包前最后一轮，已含在本 APK 内）

1. `PaymentChatPage.kt`：未读胶囊「865」按稿面移到**标题左侧**（`WxNavBar` 新增 `unreadOnLeft`），小喇叭移到**标题右侧**（新增 `titleTrailing`），右侧只留搜索+齿轮；胶囊底色按实测改 `WxColor.pillBg #D5D5D5`。
2. `StoragePage.kt`：品牌中性化补漏——「微信已用 / 微信已用空间 / 使用微信过程 / 微信部分功能 / 微信运行 / 图片前微信的使用状态」→ `WxLike` 口径。
3. `SettingsOtherPage.kt`：首行「朋友圈」→「动态」。
4. `WxTheme.kt`：新增令牌 `pillBg = #D5D5D5`（17/04 稿面未读胶囊实测值）。

补修后复验：`compile-check.sh` EXIT=0（74s）；重渲 3 页 `StoragePage / PaymentChatPage / SettingsOtherPage` OK=3 FAILED=0；v4 对照台 17/17 重出；APK 重新构建（BUILD SUCCESSFUL 1m30s）并重新校验 sha256/符号。
