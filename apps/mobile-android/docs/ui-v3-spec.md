# WxLike 手机端 UI v3 视觉基线（冻结版）

> 唯一视觉基线：`/home/user/Doubao/chats/38455306599034882/ui-design-reference-v3/` 下 11 张 PNG。
> 本文件由 Organizer 逐图像素测量后冻结。**页面实现只允许引用 `WxColor/WxType/WxDimen` 令牌和基础层组件，禁止裸色值、禁止自造间距。**
> 与设计稿冲突时以设计稿 PNG 为准；本文件没写到的细节，实现方须用 PIL 对所属 PNG 实测后落地，并在交付说明里给出实测数值。

## 0. 画布与坐标系

- 参考图 600×1336 px，对应 **360×800 dp**，比例 1.6667 px/dp。**dp = px × 0.6**，**px = dp × 1.6667**。
- 参考图是"灰块占位稿"：头像是纯灰块、图片/商品图是纯灰块、被替换的品牌词是白色空块。这就是目标视觉，不是缺失素材。
- 页面纵向骨架（从上到下）：
  1. 状态栏：系统 `statusBarsPadding()`，背景色与顶栏一致（01/02/03 为 `#EEEEEE`，与 `#EDEDED` 同族，统一用 `WxColor.page`）。
  2. 顶栏：44dp（含标题），底部 1px 分割线 `#F0F0F0`；01 的实测顶栏区（含状态栏）= 85dp，02/03 = 85~88dp，11 = 92dp（含搜索框上方留白）。
  3. 内容区。
  4. 底部：Tab 页用 TabBar（内容 45dp + `navigationBarsPadding()`，背景 `#FBFBFB`/`#F8F8F8` + 顶部 1px 线）；二级页用 `navigationBarsPadding()` 收尾。

## 1. 颜色令牌（全部实测）

| 令牌 | 值 | 用途 |
| --- | --- | --- |
| `WxColor.page` | `#EDEDED` | 页面底、Tab 栏、分组间隙、顶栏（01/02/03/05/06/09/11） |
| `WxColor.card` | `#FFFFFF` | 列表卡、搜索框、07/10 整页底 |
| `WxColor.cardAlt` | `#FCFCFC` | 设置页分组卡（11） |
| `WxColor.hair` | `#F0F0F0` | 行分割线（1px，可带 inset） |
| `WxColor.gap` | `#ECECEC` | 分组之间的视觉缝隙（实际用 2dp 的 page 色亦可） |
| `WxColor.placeholder` | `#CED4DA` | **一切灰块占位**：头像、图片、商品图、封面缩略图 |
| `WxColor.ink` | `#191919` | 主文字、图标线 |
| `WxColor.ink2` | `#7D7D7D` | 次级文字（消息预览） |
| `WxColor.ink3` | `#B2B2B2` | 时间、说明文字、chevron 之外的弱提示 |
| `WxColor.ink4` | `#C9C9C9` | chevron、禁用 |
| `WxColor.section` | `#4F4F4F` | 分组标题（页面级 band 与卡内标题） |
| `WxColor.green` | `#5BBE6C` | 主按钮、Tab 选中、开关、添加按钮 |
| `WxColor.greenCard` | `#56AC6F` | 05 服务页顶部绿卡（与主绿区分，勿混用） |
| `WxColor.blue` | `#3C76E6` | 订阅号/服务通知图标底 |
| `WxColor.orange` | `#EDA14D` | 新的朋友等图标底 |
| `WxColor.red` | `#FA5151` | 未读角标、红点 |
| `WxColor.warmBg` | `#FCF1ED` | 08 平台提示条底 |
| `WxColor.warmFg` | `#E8542F` | 08 平台提示条文字/图标 |

> 旧 v2 的渐变（`avatarGradients`/`photoGradients`）**在 v3 全部停用**：头像是灰块，图片是灰块。

## 2. 字号阶梯（实测换算）

| 令牌 | 值 | 用到哪 |
| --- | --- | --- |
| `WxType.bigTitle` | 22sp / SemiBold / ink | 「用户昵称」「今天」「2024年」「拍照发贴图，记录此刻」 |
| `WxType.navTitle` | 17sp / SemiBold / ink | 顶栏标题（通讯录/发现/服务/收藏/设置/小店与卡包/精选表情） |
| `WxType.chatName` | 17sp / SemiBold / ink | 01 会话名、02 星标联系人 |
| `WxType.rowTitle` | 17sp / Normal / ink | 03/04/11 的列表项、02 功能项 |
| `WxType.rowSub` | 14sp / Normal / ink2 | 01 消息预览、10 副标题 |
| `WxType.caption` | 12sp / ink3 | 01 时间、06 日期、说明文字 |
| `WxType.section` | 13sp / Normal / section | 分组标题（不再大写、不加字距） |
| `WxType.tab` | 10sp | 底部 Tab 文案（选中绿、未选中 ink） |
| `WxType.button` | 16sp / Medium / white | 绿色主按钮 |
| `WxType.smallButton` | 13sp / ink | 09「添加」胶囊按钮 |
| `WxType.idText` | 14sp / ink3 | 04「ID：wxid_00000000」 |

## 3. 尺寸令牌

| 令牌 | 值 | 说明 |
| --- | --- | --- |
| `WxDimen.navHeight` | 44dp | 顶栏内容高（不含状态栏） |
| `WxDimen.cellHeight` | 49dp | 标准列表行（02/03/04/11 实测 49~50dp） |
| `WxDimen.chatCellHeight` | 65dp | 01 会话行（实测 65dp，divider 在 65dp 处） |
| `WxDimen.sectionBand` | 31dp | 页面级分组标题带（02「我的企业…」、11「账号/通用/功能」） |
| `WxDimen.tabBarHeight` | 45dp | Tab 内容高 + 系统手势区 |
| `WxDimen.pagePad` | 16dp | 左右安全边距 |
| `WxDimen.cardPad` | 8dp | 白卡左右外边距（05/06 实测 6~8dp，取 8dp） |
| `WxDimen.cardRadius` | 8dp | 白卡圆角（05/06/11/08 一致） |
| `WxDimen.radiusSm` | 6dp | 灰块头像/缩略图圆角 |
| `WxDimen.avatar` | 40dp | 01/02/03 列表头像（实测 39~40dp） |
| `WxDimen.avatarLg` | **57dp** | 04 个人页头像（实测 57dp，勿用 68dp） |
| `WxDimen.icon` | **18dp** | 03 发现页彩色线性图标（实测 18dp） |
| `WxDimen.iconSquare` | **33dp** / 8dp 圆角 | 02 功能图标方块（橙/绿/蓝底 + 白色字形，实测 33dp） |
| `WxDimen.chevron` | 16dp / ink4 | 右侧箭头 |
| `WxDimen.hairline` | 1px (`Dp.Hairline`) | 分割线；01 的 inset = 63dp（头像右缘），其余 = 16dp 或 0 |

## 4. 基础组件契约（v3 唯一实现，页面不得自定义同类）

1. `WxTopBar(title, onBack, actions, bg = WxColor.page, dark = false, transparent = false, subtitle = null)`
   - 44dp；标题居中 17sp SemiBold；返回为 24dp 左箭头，距左 8dp；右侧动作区最宽 96dp；底部 1px `#F0F0F0`。
2. `WxHomeTopBar(title, leading = null, actions)`：用于 Tab 页（01 左「••」、02/03 空、04 无顶栏）。
3. `WxCell(label, icon, sublabel, trailing, showChevron, height = 49dp, inset)`：16dp 左右内边距，图标 24dp（或 40dp 方块）+ 12dp 间隔，chevron 16dp。
4. `WxSectionBand(text)`：满宽 31dp，底色 `page`，13sp `section`，左 16dp，垂直居中。
5. `WxSectionLabel(text)`：**卡内**标题（05），左 16dp、上 14dp、下 6dp，13sp `section`。
6. `WxCard(radius = 8dp, modifier)`：白卡容器，横向外距 8dp，卡间距 10dp。
7. `WxPlaceholder(modifier, radius = 6dp)`：`#CED4DA` 灰块。**所有头像/图片/封面缩略图/商品图都用它**。
8. `WxAvatar(size = 40dp, radius = 6dp, badge = null)`：灰块；不再渲染首字母、不再渲染渐变。
9. `WxIconSquare(icon, bg, size = 40dp)`：实心圆角方块 + 白色字形（02）。
10. `WxLineIcon(icon, tint = WxColor.ink, size = 24dp)`：彩色线性图标（03/04/05/08）。
11. `WxSearchField(hint = "搜索", height = 34dp, trailing = null)`：白色圆角 8dp，居中「🔍 搜索」，09/06/11 用 32~38dp。
12. `WxPrimaryButton(text, onClick, height = 44dp, radius = 8dp)`：`green` 底、16sp Medium 白字。
13. `WxTabBar(active, onSelect, chatBadge, discoverDot)`：背景 `#FBFBFB`，顶部 1px `#ECECEC`，图标 24dp，标签 10sp；**未选中为 ink 黑色描边图标 + 黑色文字，选中为 `green` 实心 + 绿字**。第一个 Tab 图标是品牌双气泡（绿气泡 + 红气泡带三点），需用 Canvas 画，不使用 Material 图标。
14. `WxBadge(count)` 红底白字，`WxRedDot()`，`WxSwitch`，`WxSheet`，`WxToastHost`：沿用，样式按 v3 颜色。
15. **`WxStateBanner` 删除**（见第 7 节）。

## 5. 11 页 1:1 蓝图（逐页，含实测数值）

### 01 聊天列表 → `WxPage.CHATS`
- 顶栏：`#EDEDED`，左「••」（24dp，x=16dp），**居中标题 `WxLike(865)`**（17sp SemiBold，未读总数放括号内），右「搜索」+「＋」两个 24dp 图标，间距 20dp，右边距 12dp。
- 列表白底，行高 65dp：头像 40dp 灰块（radius 6，左边距 15dp）→ 8dp → 文字列 → 右侧时间 12sp `ink3`；会话名 17sp SemiBold 与预览 14sp `ink2` 行距约 4dp；预览单行省略号「…」。
- 分割线：1px `#F0F0F0`，起点 = 头像右缘（63dp），到右边缘。
- 特殊行：订阅号/服务通知 = 40dp 蓝色 `#3C76E6` 圆角方块 + 白色单字「订」「服」+ 右上角红点；未读计数为红色圆形角标压在头像右上角（直径约 18dp，白字 11sp）。
- 底部 Tab：4 项，第 1 项品牌双气泡 + `WxLike`，其余「通讯录」「发现」「我」；仅「我」页选中态为绿色。

### 02 通讯录 → `WxPage.CONTACTS`
- 顶栏：居中「通讯录」，右侧「搜索」+「＋」，无返回。
- 功能块（白底，行高 49dp）：新的朋友（橙 `#EDA14D`）、仅聊天的朋友（橙）、群聊（绿 `#5BBE6C`）、标签（蓝）、订阅号（蓝）、服务通知（蓝）。图标为 **33dp** 圆角 8dp 实心方块 + 白色字形，左 16dp，字号 17sp。**PNG 实测：02 的所有行右侧都没有 chevron**（右侧只有字母索引条），所以 02 页不要加右箭头；这一点覆盖第 4 节对 WxCell 的通用描述。
- 分组带：「我的企业及企业联系人」31dp，卡内一行「企业联系人」；「星标朋友」31dp，一行「星标联系人」（17sp SemiBold）；随后字母分组带「A」27dp。
- 右侧字母索引：距右 6dp，宽 20dp，字母 10sp `ink3`，含「↑」「☆」。
- 行分割线：1px `#F0F0F0`，从 x=16dp 或图标右缘开始。

### 03 发现 → `WxPage.DISCOVER`
- 顶栏：居中「发现」，右「搜索」+「＋」。
- 4 个白色分组，组间 8dp `page` 间隙；行高 49dp，左 **18dp** 彩色线性图标 + 14dp + 17sp 文案 + 右 chevron 16dp。
- 分组内容与顺序（1:1）：
  1. 动态（彩色圆环图标）、短视频（橙色双环 + 右侧两条灰块预览条）、直播（红色圆环）
  2. 扫一扫（蓝）、听一听（红音符）
  3. 看一看（黄）、搜一搜（红）
  4. 附近的人（蓝）、游戏（多彩）、小程序（紫）
- 「短视频」行右侧：两条 `#CED4DA` 圆角横条（**上条 120dp、下条 96dp**，高 7dp，上下间距 6dp；PNG 实测 201/161px，两段并不等长），右接 chevron。

### 04 我 → `WxPage.ME`
- **无顶栏**，白色头部 200dp 高：头像 **57dp** 灰块（radius 8，左 22dp）；右侧「用户昵称」22sp SemiBold；下一行「ID：wxid_00000000」14sp `ink3`；再下一行两个胶囊（高 **21dp**、圆角 11dp、1px `#DCDCDC` 描边、13sp）：「＋ 状态」（宽约 53dp）与「○」（约 22dp 圆形）；右上角二维码图标 **16dp**（右 16dp）。
- 头像块右侧 chevron 靠右居中。
- 分组（组间 10dp `page` 间隙）：①「服务」单行（绿色圆形图标 `#5BBE6C`）；②收藏（彩色立方）、动态（蓝框山）、作品（蓝叠层）、小店与卡包（红袋）、表情（黄色笑脸）；③设置（灰齿轮）。全部 49dp 行高、17sp、右 chevron。
- 底部 Tab：我 = 绿色。

### 05 服务 → `WxPage.WALLET`
- 顶栏：左返回、居中「服务」、右「•••」。
- 绿卡：`#56AC6F`，左右 8dp、圆角 8dp、高 ~125dp；两列：左「收付款」（扫码框线性图标 28dp）右「钱包」（钱包线性图标 28dp + 下方 `¥ ***` 12sp）；图标与文案均白色居中，文案 15sp。
- 白卡 1「金融理财」：卡内标题 + 3 列（信用卡还款/理财通/保险服务），图标 28dp 彩色线性，文案 13sp `ink`。
- 白卡 2「生活服务」：4 列 × 2 行（手机充值/生活缴费/积分充值/城市服务；公益/医疗健康），图标 28dp。
- 白卡 3「交通出行」：3 列（出行服务/火车票机票/酒店民宿）。
- 白卡 4「购物消费」：3 列（京东购物→「品质购物」/美团外卖→「本地生活」/猫眼电影→「电影演出」），可滚动。
- 卡间距 10dp，卡片下无 Tab 栏（二级页）。

### 06 收藏 → `WxPage.FAVORITES`
- 顶栏：左返回、居中「收藏」、右「＋」圆形。
- 搜索框：白底 38dp、圆角 8、左右 8dp、居中「🔍 搜索」。
- 筛选行：最近使用 / 文件 / 链接 / 语音 / 小程序 / ˅，15sp，首项选中加粗，行高 ~40dp，可横向滚动。
- 卡片列表（左右 8dp，卡间距 10dp，圆角 8dp，白底）：
  - 卡内：左侧 1~2 条 `#CED4DA` 圆角横条（标题占位，高 7dp，宽 60%~90%），右侧 66dp 灰块缩略图；底部一行「用户」13sp `ink2` + 右侧日期 12sp `ink3`。
  - 4 种变体按设计稿：两行标题+图、单行标题+图、一行标题+小图、纯文件（无图）。
- 卡片高度约 95~110dp，按内容自适应。

### 07 朋友圈主页 → `WxPage.MOMENTS_HOME`（新增）
- 全宽封面 **325dp**（PNG 实测 541px = 324.6dp；此前写的 250dp 有误，以 325dp 为准）：**不使用第三方插画**，用本地抽象占位（`#CED4DA` 渐变感灰底 + 一个居中 96dp 浅灰图形/文字「封面」12sp 白 40%），顶部叠加透明悬浮控件：左返回（白色 24dp）、右聊天气泡按钮（白色 24dp，距右 16dp）。
- 封面下白色区域：「今天」22sp SemiBold（左 16dp，上 **116dp** —— PNG 实测封面底边 541px=324.6dp 到「今天」字形顶 735px=441dp 之间是纯白留白；早期写的 28dp 有误）；下方两个 **79×56dp 横矩形**浅灰块（`#F7F7F7`，圆角 8；PNG 实测 132×94px，早期写的 88dp 方形有误）：「发表」相机图标 + 文案、「私密发表」锁图标 + 文案（12sp `ink2`，图标 24dp `ink2`）。
- 中部提示：「—— 仅对朋友展示最近半年的内容 ——」12sp `ink3` 居中，下行「前往设置」12sp `#576B95` 居中。
- 「2024年」22sp SemiBold；下方时间线条目：「19 12月」左侧（19 为 17sp、12月 12sp），右侧 66dp 灰块 + 三条灰条。

### 08 小店与卡包 → `WxPage.SHOP_CARDS`（新增）
- 顶栏：左返回、居中「小店与卡包」、右「🔔」+「•••」。
- 搜索框：白底 34dp，左侧放大镜，右侧相机图标。
- 图标行（横向可滚，5.5 项可见）：订单 / 购物车 2 / 卡包 / 限时秒杀（红色 + 「1元抢」小气泡）/ 满减专区 / 签到…；图标 24dp 彩色线性 + 12sp 文案。
- 频道行：推荐（选中，17sp SemiBold + 底部 3dp 黑色短下划线）/ 购物直播 / 礼物 / 官方补贴 / 主播好物 / …，可滚。
- 平台提示条：`warmBg` 底、12sp `warmFg`、左图标、右「✕」。
- 双列瀑布流商品卡：**商品图一律 `#CED4DA` 灰块**（比例 1:1，圆角 8dp），下方「小店好货」12sp `ink3` + 标题 15sp、价格 20sp `#E8542F` + 「补贴价」小标签、销量 12sp `ink3`、「平台保障·正品低价」12sp。
- 品牌词/商品名中性化：可乐→「气泡饮料 300ml」等（见第 6 节）。

### 09 精选表情 → `WxPage.STICKERS`
- 顶栏：左返回；**标题区是两个页签**「精选表情」（选中：17sp SemiBold + 底部 3dp 黑色下划线）「更多表情」（17sp `ink2`）；右「•••」。
- 搜索框：白底 32dp，居中。
- 横向轮播：卡宽 ~340dp、高 160dp、圆角 8dp，内容为**灰块 + 渐变感色块占位**（不复制第三方表情图），左下角 15sp 白字标签；第二张露出 40dp。
- 「精选」13sp `section`，左 16dp，上 14dp。
- 白色列表卡（左右 8dp）：行高 72dp，56dp 灰块（圆角 6）+ 16dp + 17sp 名称 + 右侧「添加」按钮（`#F2F2F2` 底、13sp、圆角 6、内边距 16×7dp）；分割线从 88dp 起。

### 10 贴图作品页 → `WxPage.STICKER_WORK`（新增）
- 顶栏：只有左返回（白色页面，无标题、无分隔线）。
- 内容垂直居中偏上：「拍照发贴图，记录此刻」22sp SemiBold；下方「你的贴图默认不推荐给朋友 什么是贴图？」14sp `ink3`（后半段蓝色可点）；绿色按钮「添加第1个作品」宽 **168dp / 高 42dp**（PNG 实测 281×78px，dp=px×0.6；此前写 280×44 是把 px 当 dp）/ 圆角 8 / 16sp 白字，距上文 32dp；再下「周边暂无贴图」14sp `ink3`，距 40dp。

### 11 设置 → `WxPage.SETTINGS`
- 顶栏：左返回、居中「设置」。
- 搜索框：白底 32dp、左右 8dp。
- 分组带（31dp `#ECECEC`）+ 白卡（`#FCFCFC`）：
  - 账号：个人资料 / 账号安全 / 个人信息与权限
  - 通用：通知 / 界面与显示 / 朋友权限 / 存储空间 / 更多
  - 功能：聊天 / 音视频通话 / 聊天记录管理 / 插件功能（截断）
- 行高 49dp、17sp、右 chevron；分割线 1px 从 16dp 起。
- **新增一行**（放在最末分组）：「关于与演示数据」，点击打开调试 Sheet（见第 7 节）。

## 6. 品牌词与素材替换（强制）

| 设计稿 | 实现 |
| --- | --- |
| 微信 / WeChat | WxLike |
| 朋友圈 | 动态 |
| 视频号 | 短视频 |
| 公众号 / 订阅号 | 订阅号（保留「订阅号」为中性词） |
| 服务号 | 服务通知 |
| 搜一搜 | 搜索 |
| 看一看 | 推荐 |
| Q币 / Q点 | 积分 |
| 腾讯公益 | 公益 |
| 京东购物 / 美团外卖 / 猫眼电影 | 品质购物 / 本地生活 / 电影演出 |
| 可口可乐 / 番茄酱等第三方商品 | 中性商品名（气泡饮料 / 番茄调味酱），图片用灰块 |
| 07 封面插画（熊猫/荷花） | 本地抽象灰底占位，不复制 |
| 09 第三方表情图 | 灰块 + 纯色渐变占位 |
| 微信支付 / 微信红包 | WxLike 支付 / WxLike 红包 |

**禁止**：任何网络图片加载、任何第三方 logo/插画/商品图复制、任何商标词出现在可见文案与资源名里。

## 7. 能力状态提示（与 1:1 版式的冲突解法）

- 所有页面顶部 `WxStateBanner` **全部删除**，页面版式从状态栏直接进顶栏。
- 能力状态只保留两个出口：
  1. **设置 →「关于与演示数据」** 打开 `WxSheet`，列出 30 个路由的 REAL / PARTIAL / DEMO 状态（数据源沿用 `docs/ui-v2-contract-matrix.md` 的缺口编号 EE/SE/CE/DE）。
  2. 页面内如必须说明，只允许 **12sp `ink3` 单行脚注**，放在内容末尾，不得有底色、不得进入顶栏、不得改变行高。
- "演示态"表现为：真实页面结构 + 本地 mock 数据 + 点击给出 `LocalWxToast` 提示（如「演示数据」），不做空页、不做破版式。

## 8. 路由映射（30 个）

11 张设计稿 → 8 个现有路由 + 3 个新增路由：

| 设计稿 | 路由 | 状态 |
| --- | --- | --- |
| 01 聊天列表 | `CHATS` | 现有 |
| 02 通讯录 | `CONTACTS` | 现有 |
| 03 发现 | `DISCOVER` | 现有 |
| 04 我 | `ME` | 现有 |
| 05 服务 | `WALLET` | 现有 |
| 06 收藏 | `FAVORITES` | 现有 |
| 07 朋友圈主页 | `MOMENTS_HOME`（动态主页） | **新增** |
| 08 小店与卡包 | `SHOP_CARDS` | **新增** |
| 09 精选表情 | `STICKERS` | 现有 |
| 10 贴图作品页 | `STICKER_WORK` | **新增** |
| 11 设置 | `SETTINGS` | 现有 |

其余 19 个现有路由按同一套语言补齐：`CHAT`、`PROFILE`、`NEWFRIENDS`、`OFFICIAL`、`MOMENTS`、`CHANNELS`、`MINI`、`SEARCH`、`SCAN`、`READING`、`LOCATION`、`STATUS`、`MYCODE`、`CARDS`、`LOGIN`、`PAY`、`TRANSFER`、`REDPACKET`、`CALL`。
（用户口述"其余 16 页"是按 27−11 算的；因 07/08/10 是新增路由，实际要处理的是 19 个现有页 + 3 个新增页，总路由 30 个。）

## 9. 交互与状态

- 点击态：`WxColor.pressed`（`#E9E9E9`）覆盖行背景，不用 ripple 光圈。
- 列表滚动：常规 `LazyColumn`；顶部栏不吸顶（除 01 保持固定顶栏）。
- 返回：系统返回与左上返回都走 `WxNav.pop()`；一级 Tab 页系统返回回 `CHATS`（`popToRoot`）。
- Toast：`LocalWxToast`，居中偏下、深色 8dp 圆角、13sp 白字。
- 开关/输入：真实可交互，状态仅本地内存（无后台）。
- 空态：居中 22sp 标题 + 14sp `ink3` 说明（见 10 页），不用 icon 大图。

## 10. 图标与功能按钮：1:1 硬标准（最高优先级）

> 用户明确升级：**图标样式与功能性按钮必须与设计稿完全一致，不允许用 Material 默认图标"近似"。**
> 这条覆盖第 4 节的"用 Material 线性图标近似"的说法；第 4 节中涉及图标外观的部分作废，只保留尺寸/位置契约。

1. **图标逐个复刻**：底部 Tab（渐变聊天气泡 + 红色角标）、通讯录彩色方形图标（新的朋友/仅聊天的朋友/群聊/标签/订阅号/服务通知/企业联系人）、发现页全部彩色线性图标、我/服务/收藏/设置各行图标、返回/搜索/加号/更多/铃铛/相机/二维码/眼睛/锁/相机发表、右箭头、未读角标、字母索引、勾选、加号圆钮等，**颜色、线宽、圆角、尺寸、留白、容器形状**全部对齐设计稿。
2. **落点**：统一放在 `components/WxIcons.kt`（纯 `ImageVector` 路径）与 `components/WxBrandIcons.kt`（需要渐变/多层/Canvas 的品牌图标与角标）。页面里只允许 `WxIcons.Xxx` 引用，禁止 `Icons.Outlined.*` 直接出现在 v3 页面。
3. **尺寸基准**：图标统一按 24dp 画布（`viewport 24×24`）绘制；设计稿实测尺寸换算 `dp = px × 0.6`；线宽按设计稿实测（线形图标多为 1.6~1.8dp）。
4. **功能按钮全部一致**：顶栏按钮（返回/搜索/加号/更多/铃铛）、底部 Tab、添加/开启/发表/私密发表/添加第 1 个作品、收付款与钱包卡、列表行点击区（含整行热区）、角标、字母索引条、状态胶囊、搜索框、分组标题，**位置、宽高、圆角、底色、描边、字重、字号、按压态、禁用态**逐项对齐。
5. **按压态/禁用态**：按压 `WxColor.pressed`（#E9E9E9）或图标 12% 黑罩；禁用 40% 透明度；不使用 ripple 光圈。
6. **唯一例外**：第三方商标文案与第三方图片素材。**图标与按钮的几何/视觉不受品牌替换影响**（例如双气泡必须画成双气泡，不能因为改名就换图形）。
7. **验收方式**：每个图标/按钮在清单文档里有唯一 ID（`IC-01-01` / `BT-01-01`），页面组按 ID 实现；最终 11 页截图逐页比对，并对图标区、按钮区单独做区域差异检查（见第 12 节）。

## 11. 验收标准（实现方自检）

1. `bash scripts/ui/compile-check.sh` 通过。
2. 所属页面无 `WxStateBanner` 调用、无 `http`/`https` 资源、无商标词（脚本 `scripts/ui/audit-pages-ui.sh` 的词表会查）。
3. 逐页对照：顶栏类型、分组数量与顺序、行高、字号、灰块位置与尺寸、chevron、Tab 选中态与参考图一致；在交付说明里给出「实测 vs 实现」两列数值表。
4. 页面只引用 `WxColor/WxType/WxDimen` 与基础层组件；新增组件必须回填到 `components/WxComponents.kt` 并在 `docs/ui-v3-components.md` 登记。
