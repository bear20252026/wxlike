# WxLike 手机端 UI v3 基础层组件手册（冻结）

> 适用范围：`apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/`
> 视觉基线：`apps/mobile-android/docs/ui-v3-spec.md`（冻结）+ `ui-design-reference-v3/01~11.png`。
> 本文件是后续 5 组页面并行实现的**唯一组件契约**。页面只允许引用 `WxColor / WxType / WxDimen / WxBrand / WxPage` 与本文件登记的基础层组件。
> 种子样板：`pages/ChatsPage.kt`（01 列表型）、`pages/MePage.kt`（04 Tab + 分组型）。新页面先对照这两个文件的写法。

---

## 0. 铁律（违反即返工）

1. **禁止在页面里自造同类组件**：顶栏、Tab 栏、列表行、头像/灰块、主按钮、搜索框、分组带/分组标题、白卡、图标方块、线性图标、分割线、Toast、底部 Sheet、空态，**必须**用本文件组件；页面里不得再写 `Box(...).background(...)` 拼一个顶栏/行/按钮/头像。
2. **禁止裸色值 / 裸字号 / 裸间距**：颜色走 `WxColor`，字号走 `WxType`，尺寸走 `WxDimen`。组件内部已封装的数值不要在页面重复写。
3. **禁止网络图片、第三方 logo/插画/表情**：头像、商品图、封面、缩略图一律 `WxAvatar` / `WxPhoto` / `WxPlaceholder` 纯灰块；图标走第 8 条图标体系，不得自行引入第三方图标资源。
4. **禁止旧商标词**（含注释、资源名）：`微信 / WeChat / wechat / 朋友圈 / 视频号 / 公众号 / 搜一搜`。替换口径见 `ui-v3-spec.md` 第 6 节（订阅号保留为中性词；服务号→服务通知；朋友圈→动态；视频号→短视频；搜一搜→搜索）。
5. **禁止调用 `WxStateBanner`**：它已是空实现 no-op（保留仅为旧页面编译）。能力状态出口只有「设置 → 关于与演示数据」Sheet 与页面末尾 12sp `ink3` 单行脚注。
6. **新增组件必须回填**到 `components/WxComponents.kt` 并在本文件登记签名、参数默认值与用途；不得在 `pages/*.kt` 内定义可复用基础组件（页面私有子 Composable 可以，但不得替代基础层）。
7. 改完必须跑 `bash scripts/ui/compile-check.sh`（flock 串行，**不要并发构建、不要 kill 排队中的构建**）。
8. **v3 页面禁止直接用 `Icons.Outlined.*` / `Icons.Filled.*` 画图标**：必须使用图标体系 `WxIcons.*`（通用线性图标）/ `WxBrandIcons.*`（品牌双气泡等品牌图形）/ `WxButtons.*`（按钮内图标）。基础层 `WxComponents.kt` 内现存的 Material 图标仅作为**未迁移旧 27 页**的兼容实现保留，新页面（含后续 5 组页面）一律不得在 `pages/*.kt` 直接写 `Icons.*`。
9. **图标尺寸一律取 PIL 实测值**（见 1.3 与第 4 节）：01 头像 40dp、02 功能方块 33dp、03 线性图标 18dp、04 头像 57dp / 状态胶囊 21dp / 二维码 16dp、chevron 16dp；顶栏返回键与底部 Tab 图标按规范固定 24dp（组件内部显式 `24.dp`，不随 `WxDimen.icon` 变化）。

---

## 1. 设计令牌

### 1.1 颜色 `WxColor`（v3，规范第 1 节）

| 令牌 | 值 | 用途 |
| --- | --- | --- |
| `page` | `#EDEDED` | 页面底、顶栏底、分组间隙、分组带底 |
| `card` | `#FFFFFF` | 列表卡、搜索框、整页白底、Tab 页头部 |
| `cardAlt` | `#FCFCFC` | 设置页分组卡（11） |
| `hair` | `#F0F0F0` | 行分割线（1px，可 inset） |
| `gap` | `#ECECEC` | 分组缝隙、Tab 顶线 |
| `placeholder` | `#CED4DA` | **一切灰块占位**：头像/图片/商品图/封面 |
| `ink` | `#191919` | 主文字、图标线、未选中 Tab |
| `ink2` | `#7D7D7D` | 次级文字（消息预览） |
| `ink3` | `#B2B2B2` | 时间、说明、弱提示 |
| `ink4` | `#C9C9C9` | chevron、禁用 |
| `section` | `#4F4F4F` | 分组标题（band 与卡内标题） |
| `green` | `#5BBE6C` | 主按钮、Tab 选中、开关、添加 |
| `greenCard` | `#56AC6F` | 05 服务页顶部绿卡（勿与主绿混用） |
| `blue` | `#3C76E6` | 订阅号/服务通知图标底 |
| `orange` | `#EDA14D` | 新的朋友等图标底 |
| `red` | `#FA5151` | 未读角标、红点、暖强调 |
| `warmBg` | `#FCF1ED` | 08 平台提示条底 |
| `warmFg` | `#E8542F` | 08 平台提示条文字/图标 |
| `tabBg` | `#FBFBFB` | Tab 栏背景 |
| `pressed` | `#E9E9E9` | 点击态覆盖色（规范第 9 节） |

> 兼容旧页面保留（未迁移的 27 页仍引用，**新页面不要用**）：`pageTint #F7F7F7`、`hairStrong #E2E2E2`、`greenDeep #06AD56`、`greenSoft #E8F8EE`、`bubble #95EC69`、`link #576B95`、`white`、`mask`、`tileGreen/Blue/Orange/Red/Purple/Teal/Gray`，以及 `@Deprecated avatarGradients / photoGradients`（v3 组件不再使用）。

### 1.2 字号 `WxType`（v3，规范第 2 节）

| 令牌 | 规格 | 用途 |
| --- | --- | --- |
| `bigTitle` | 22sp SemiBold ink | 用户昵称、今天、2024年、空态大标题 |
| `navTitle` | 17sp SemiBold ink | 顶栏标题 |
| `chatName` | 17sp SemiBold ink | 01 会话名、02 星标联系人 |
| `rowTitle` | 17sp Normal ink | 列表项标题（03/04/11） |
| `rowSub` | 14sp Normal ink2 | 消息预览、副标题 |
| `caption` | 12sp Normal ink3 | 时间、说明文字 |
| `section` | 13sp Normal section | 分组标题（**不**大写、**无**字距） |
| `tab` | 10sp Normal ink | 底部 Tab 文案（组件内按选中着色） |
| `button` | 16sp Medium white | 绿色主按钮 |
| `smallButton` | 13sp Normal ink | 「添加」胶囊按钮 |
| `idText` | 14sp Normal ink3 | 「ID：wxid_00000000」 |

> 兼容旧页面保留：`navTitleSmall / navSub / rowTitleSm / body / bodySm / bigNumber`。

### 1.3 尺寸 `WxDimen`（v3，规范第 3 节）

| 令牌 | 值 | 说明 |
| --- | --- | --- |
| `navHeight` | 44dp | 顶栏内容高（不含状态栏） |
| `cellHeight` | 49dp | 标准列表行 |
| `chatCellHeight` | 65dp | 01 会话行 |
| `sectionBand` | 31dp | 页面级分组标题带 |
| `tabBarHeight` | 45dp | Tab 内容高（+ 系统手势区由 `navigationBarsPadding` 处理） |
| `pagePad` | 16dp | 左右安全边距 |
| `cardPad` | 8dp | 白卡左右外边距 |
| `cardRadius` | 8dp | 白卡/方块圆角 |
| `radiusSm` | 6dp | 灰块头像/缩略图圆角 |
| `avatar` | 40dp | 01/02/03 列表头像（实测 39dp） |
| `avatarLg` | 57dp | 04 个人页头像（实测 57dp，左约 22dp；勿用 68dp） |
| `icon` | 18dp | 03 发现页彩色线性图标（实测 18dp；`WxLineIcon` 默认值） |
| `iconSquare` | 33dp | 02 通讯录功能图标方块（实测 33dp / 8dp 圆角） |
| `pill` | 21dp | 04 状态胶囊高度（实测 21dp，圆角 11dp） |
| `iconSm` | 16dp | 小图标：二维码/铃铛/相机等（实测 15~16dp） |
| `chevron` | 16dp | 右侧箭头（实测 16dp） |
| `hairline` | `Dp.Hairline` | 分割线厚度（1px） |

> 兼容旧页面保留：`pagePadding / cellMinHeight / cellHPad / avatarSm / avatarMd / radius / radiusLg / radiusSheet / topBarHeight(=44)`。
>
> **`WxDimen.icon = 18dp` 仅用于 03 线性图标与 `WxLineIcon` 默认尺寸**；顶栏返回键（`WxTopBar` 内 24dp）、底部 Tab 图标与品牌气泡（`WxTabBar` 内 24dp）是规范固定值，组件内部显式写 `24.dp`，**不要**改成引用 `WxDimen.icon`。01 会话行蓝方块为 40dp（页面内 `OfficialIcon`），与 02 的 `iconSquare = 33dp` 不是同一个令牌。

### 1.4 品牌与路由

- `WxBrand.appName = "WxLike"`、`version = "0.2.1-ui"`、`tabChat/tabContacts/tabDiscover/tabMe`。
- `WxPage` 共 **30** 个：原 27 个 + `MOMENTS_HOME("动态主页")`、`SHOP_CARDS("小店与卡包")`、`STICKER_WORK("贴图作品页")`。新增路由必须在 `WxNav.kt` 的 `when` 与 `pages/PagesF.kt`（或对应页面文件）落地。

---

## 2. 基础层组件签名（`components/WxComponents.kt`）

> 所有 Composable 均在 `com.wxlike.mobile.ui.v2.components` 包。参数顺序以本节为准；带默认值的参数可省略。

### 2.1 骨架

```kotlin
@Composable
fun WxScreen(
    bg: Color = WxColor.page,
    modifier: Modifier = Modifier,
    content: @Composable ColumnScope.() -> Unit,
)
```
页面根容器：`fillMaxSize` + 背景 + `statusBarsPadding()`。Tab 页/二级页都用它；04 这种白色头部页可传 `bg = WxColor.card`。

```kotlin
@Composable
fun WxDarkScreen(modifier: Modifier = Modifier, content: @Composable ColumnScope.() -> Unit)
```
深色全屏页（扫一扫/短视频/通话），背景 `#111111`。

### 2.2 顶部栏

```kotlin
@Composable
fun WxTopBar(
    title: String,
    subtitle: String? = null,
    onBack: (() -> Unit)? = null,
    transparent: Boolean = false,
    dark: Boolean = false,
    bg: Color = WxColor.page,
    actions: @Composable RowScope.() -> Unit = {},
)
```
二级页顶栏：44dp、标题 17sp SemiBold 居中、24dp 返回（距左 8dp）、右侧动作区最宽 96dp、底部 1px `#F0F0F0`。`dark=true` 白字深底；`transparent=true` 透明且不画底分割线（悬浮封面页用）。返回统一传 `onBack = { nav.pop() }`。

```kotlin
@Composable
fun WxHomeTopBar(
    title: String,
    leading: @Composable (() -> Unit)? = null,
    actions: @Composable RowScope.() -> Unit = {},
)
```
一级 Tab 页顶栏：44dp、标题居中、无返回。`leading` 为标题左侧槽位（01 传「••」），`actions` 放右侧图标。

```kotlin
@Composable
fun WxIconBtn(
    icon: ImageVector,
    contentDescription: String?,
    tint: Color = WxColor.ink,
    size: Dp = 22.dp,
    onClick: () -> Unit,   // 必须放最后一位（尾 lambda 与 size 冲突坑）
)
```
36dp 圆形点击热区 + 居中图标。**`onClick` 永远放最后一个参数**。

### 2.3 列表与分组

```kotlin
@Composable
fun WxCell(
    label: String,
    sublabel: String? = null,
    badge: String? = null,
    icon: (@Composable () -> Unit)? = null,
    trailing: (@Composable RowScope.() -> Unit)? = null,  // 可空 lambda，不能直接传 Row(content=...)
    showChevron: Boolean = true,
    border: Boolean = true,
    inset: Boolean = true,
    onClick: (() -> Unit)? = null,
    titleStyle: TextStyle = WxType.rowTitle,
    height: Dp = WxDimen.cellHeight,
)
```
标准列表行：默认 49dp 最小高、16dp 左右内边距、图标 +12dp 间隔、chevron 16dp `ink4`、底部分割线（`inset=true` 时从 16dp 起）。
- `icon`：传 `WxLineIcon` / `WxIconSquare` / 自定义 18~40dp 图标（尺寸按实测，见 1.3）。
- `trailing`：右侧自定义内容（如开关、文字、红点），**用 `trailing = { ... }`**。
- `border=false`：关闭自带分割线，需要自定义 inset（如对齐图标右缘 53dp）时在 `WxCell` 后手动放 `WxDivider`。
- `inset=false`：整行贴边（分割线也贴边）。

```kotlin
@Composable
fun WxDivider(insetStart: Dp = 0.dp, color: Color = WxColor.hair)
```
1px 分割线，`insetStart` 控制左缩进（01 会话行用 63dp）。

```kotlin
@Composable
fun WxSectionBand(text: String, modifier: Modifier = Modifier)
```
页面级分组标题带：满宽 31dp、`page` 底、13sp `section`、左 16dp、垂直居中（02/11 的分组带）。

```kotlin
@Composable
fun WxSectionLabel(text: String, trailing: String? = null)
```
**卡内**分组标题：左 16dp、上 14dp、下 6dp、13sp `section`（05 白卡内标题）。

```kotlin
@Composable
fun WxCard(
    modifier: Modifier = Modifier,
    radius: Dp = WxDimen.cardRadius,
    content: @Composable ColumnScope.() -> Unit,
)
```
白卡容器：横向外距 8dp、圆角 8dp、白底。**卡间距 10dp 由调用方在卡间放 `Spacer(Modifier.height(10.dp))`**。

```kotlin
@Composable
fun WxCardGroup(content: @Composable ColumnScope.() -> Unit)
```
旧页面用的满宽白卡组（等价无圆角白卡），新页面优先用 `WxCard`。

### 2.4 搜索与输入

```kotlin
@Composable
fun WxSearchField(
    hint: String = "搜索",
    height: Dp = 34.dp,
    trailing: @Composable (() -> Unit)? = null,
    onClick: (() -> Unit)? = null,
    modifier: Modifier = Modifier,
)
```
v3 搜索框：白底、8dp 圆角、居中放大镜 + 提示；`trailing` 可放相机图标（08）。

```kotlin
@Composable
fun WxSearchBar(hint: String = "搜索", onClick: (() -> Unit)? = null, modifier: Modifier = Modifier)
```
只读搜索入口（旧页面兼容，34dp 白底圆角）。

```kotlin
@Composable
fun WxSearchInput(value: String, onValueChange: (String) -> Unit, hint: String = "搜索", modifier: Modifier = Modifier)
```
可输入搜索框（搜索页）。

```kotlin
@Composable
fun WxTextField(
    value: String,
    onValueChange: (String) -> Unit,
    placeholder: String = "",
    modifier: Modifier = Modifier,
    textStyle: TextStyle = WxType.body,
    singleLine: Boolean = true,
    keyboardType: KeyboardType = KeyboardType.Text,
)
```
基础输入框（光标用 `green`）。

### 2.5 头像 / 灰块 / 图标

```kotlin
@Composable
fun WxAvatar(
    name: String = "",          // 仅为兼容旧调用保留，v3 不渲染首字母
    size: Dp = WxDimen.avatar,  // 默认 40dp；04 传 avatarLg = 57dp
    radius: Dp = WxDimen.radiusSm,
    online: Boolean = false,
    badge: Int? = null,
    modifier: Modifier = Modifier,
)
```
**纯 `#CED4DA` 灰块**，无渐变、无首字母；`badge` 为右上角红色未读角标（>99 显示 99+），`online` 保留绿点。

```kotlin
@Composable
fun WxPlaceholder(modifier: Modifier = Modifier, radius: Dp = WxDimen.radiusSm)
```
通用灰块（商品图/封面/缩略图）。调用方通过 `modifier = Modifier.size(...)` 给尺寸。

```kotlin
@Composable
fun WxIconSquare(icon: ImageVector, bg: Color, size: Dp = WxDimen.iconSquare, modifier: Modifier = Modifier)
```
实心圆角方块（默认 `iconSquare = 33dp`、8dp 圆角）+ 白色线性字形（02 功能入口；01 订阅号/服务通知蓝方块为 40dp，在页面内用 40dp 方块，勿混用本默认值）。

```kotlin
@Composable
fun WxLineIcon(icon: ImageVector, tint: Color = WxColor.ink, size: Dp = WxDimen.icon, modifier: Modifier = Modifier)
```
彩色线性图标（03/04/05/08），默认 `WxDimen.icon = 18dp`（03 实测）；需要更大尺寸时显式传 `size`。

```kotlin
@Composable
fun WxPhoto(seed: Int, modifier: Modifier = Modifier, corner: Dp = 4.dp, label: String? = null)
```
图片占位：v3 统一纯灰块，**忽略 `seed`**；`label` 可选居中文字。

```kotlin
@Composable
fun WxBadge(count: Int, modifier: Modifier = Modifier)
@Composable
fun WxBadge(text: String, small: Boolean = false, modifier: Modifier = Modifier)
```
红底白字角标；`small=true` 为浅红底红字（行内徽标）。

```kotlin
@Composable
fun WxDot(color: Color = WxColor.red, size: Dp = 8.dp)
```
纯色圆点（红点）。

```kotlin
@Composable
fun WxTile(icon: ImageVector, color: Color, size: Dp = 30.dp, iconSize: Dp = 17.dp, radius: Dp = 8.dp)
```
旧页面功能图标块（纯色底 + 白字形）；新页面优先 `WxIconSquare` / `WxLineIcon`。

### 2.6 按钮 / 控件

```kotlin
@Composable
fun WxPrimaryButton(
    text: String,
    onClick: () -> Unit,
    enabled: Boolean = true,
    modifier: Modifier = Modifier,
    height: Dp = 44.dp,
    radius: Dp = 8.dp,
)
```
绿色主按钮：44dp、8dp 圆角、16sp Medium 白字；`enabled=false` 半透明。

```kotlin
@Composable
fun WxOutlineButton(text: String, onClick: () -> Unit, modifier: Modifier = Modifier, color: Color = WxColor.ink)
```
描边次按钮（44dp、8dp 圆角）。

```kotlin
@Composable
fun WxSwitch(checked: Boolean, onCheckedChange: (Boolean) -> Unit)
```
开关（选中 `green`）。

```kotlin
@Deprecated("v3 已停用，空实现；新页面禁止调用")
@Composable
fun WxStateBanner(text: String, tone: WxBannerTone = WxBannerTone.Info, action: String? = null, onAction: (() -> Unit)? = null)
enum class WxBannerTone { Info, Warn, Muted }
```
**no-op**，仅为旧 27 页编译保留。新页面不要调用。

```kotlin
@Composable
fun WxEmpty(title: String, desc: String? = null, icon: ImageVector = Icons.Outlined.SentimentDissatisfied)
```
空态：图标 + 标题 + 说明（规范第 9 节：居中 22sp 标题 + 14sp ink3 说明；新页面也可直接用 `WxType.bigTitle` + `WxType.idText` 自排，但不得用大图）。

### 2.7 底部 Tab 与浮层

```kotlin
@Composable
fun WxTabBar(
    active: WxPage,
    onSelect: (WxPage) -> Unit,
    chatBadge: Int = 0,
    discoverDot: Boolean = true,
)
```
Tab 栏：背景 `#FBFBFB`、顶线 1px `#ECECEC`、图标 24dp、标签 10sp；未选中黑色描边 + 黑字，选中 `green` 实心 + 绿字。第一个 Tab 为 Canvas 品牌双气泡（绿气泡 + 红气泡带三白点），**不用 Material 图标**。`chatBadge` 为聊天 Tab 角标，`discoverDot` 为发现红点。Tab 页根布局末尾放它（`WxScreen { ...内容...; WxTabBar(...) }`）。

```kotlin
@Composable
fun WxToastHost(message: String?)
```
由 `WxApp` 最外层注入，页面不要直接调用；页面内用 `LocalWxToast.current("文案")`。

```kotlin
@Composable
fun WxSheet(visible: Boolean, onDismiss: () -> Unit, content: @Composable ColumnScope.() -> Unit)
```
底部弹出面板（圆角顶部、遮罩、`navigationBarsPadding`）。

```kotlin
@Composable
fun WxScrim(onDismiss: () -> Unit, content: @Composable BoxScope.() -> Unit)
```
半透明遮罩 + 居中内容（自定义弹窗）。

```kotlin
@Composable
fun WxStubPage(title: String)
```
占位页（仅调试，最终包不得残留）。

### 2.8 导航

```kotlin
val nav = remember { WxNav(WxPage.LOGIN) }   // 或由 WxApp 注入
nav.push(WxPage.CHAT, arg = convId)          // 入栈
nav.replace(WxPage.PROFILE, arg)             // 替换栈顶
nav.pop()                                    // 返回（系统返回也走它）
nav.popToRoot()                              // 回栈底
nav.switchTab(WxPage.CHATS)                  // 切底部 Tab（回栈底并替换）
```
一级 Tab 页系统返回回 `CHATS`（`popToRoot`）；二级页返回走 `nav.pop()`。`WxApp(nav, repository)` 已在 `WxNav.kt` 内把 30 个路由 `when` 分发到各页面。

### 2.9 图标体系（`WxIcons` / `WxBrandIcons` / `WxButtons`）

v3 页面**禁止**直接 `import androidx.compose.material.icons.*` 并写 `Icons.Outlined.*` / `Icons.Filled.*`；统一使用图标体系（由图标基础层任务交付，页面组直接引用）：

| 命名空间 | 用途 | 典型调用（以图标体系实际签名为准） |
| --- | --- | --- |
| `WxIcons` | 通用线性图标（搜索、添加、设置、收藏、二维码、箭头、相机、铃铛等） | `WxLineIcon(WxIcons.Search, ...)` / `WxIconBtn(WxIcons.Search, ...)` |
| `WxBrandIcons` | 品牌图形（聊天双气泡、订阅号/服务通知等品牌化图形） | Tab 首项双气泡已内置于 `WxTabBar`，页面内品牌图形取此对象 |
| `WxButtons` | 按钮内专用图标（主按钮/胶囊/圆形按钮的 glyph） | `WxPrimaryButton(icon = WxButtons.XXX, ...)` |

规则：

1. 页面只引用上述三套对象；`WxComponents.kt` 内现存的 Material `Icons.*` 仅为**未迁移旧 27 页**的兼容实现，新页面不得照抄。
2. 图标尺寸取实测：01 头像 40dp、02 方块 33dp、03 线性 18dp、04 头像 57dp / 胶囊 21dp / 二维码 16dp、chevron 16dp；顶栏返回与 Tab 图标固定 24dp。
3. 三套对象的成员清单与参数签名以图标体系任务交付为准；若某图标缺失，先在图标体系内补齐并回填本文件，**不得**在页面内退回 `Icons.*`。
4. 过渡期说明：三套对象落地前，`pages/ChatsPage.kt`、`pages/MePage.kt` 暂保留 Material 调用以保证 `compileDebugKotlin` 通过；对象就绪后由图标体系任务统一替换，后续 5 组页面直接使用 `WxIcons.*`。

---

## 3. 种子页对照（复制样板）

| 样板 | 文件 | 覆盖的基础层用法 |
| --- | --- | --- |
| 01 聊天列表 | `pages/ChatsPage.kt` | `WxHomeTopBar(leading)`、`WxTabBar(chatBadge)`、`WxAvatar(badge)`、页面内 `OfficialIcon` 蓝方块（40dp，区别于 02 的 `WxIconSquare=33dp`）、`WxDivider(63dp)`、`WxCell`（Sheet 取消）、`WxSheet`、`WxType.chatName/rowSub/caption` |
| 04 我 | `pages/MePage.kt` | 无顶栏白色 200dp 头部、`WxAvatar(avatarLg=57dp)`（左 22dp）、`WxType.bigTitle/idText`、21dp 描边胶囊（＋状态宽约 53dp / 圆钮约 22dp）、16dp 二维码、`WxCell` + `WxLineIcon`、`WxDivider(53dp)`、`WxTabBar(active=ME)` |

实现新页面时：先选顶栏类型（二级 `WxTopBar` / Tab `WxHomeTopBar` / 无顶栏自定义头部），再用 `WxCell`/`WxCard`/`WxSectionBand` 组织内容，末尾 Tab 页放 `WxTabBar`、二级页用 `navigationBarsPadding` 收尾。

---

## 4. 种子页「实测 vs 实现」对照（PIL 实测 600×1336，dp=px×0.6）

| 指标 | 01 聊天列表 PIL 实测 | 实现（v3 令牌/组件） |
| --- | --- | --- |
| 顶栏高（含状态栏） | 约 85.8dp（顶栏底分割线 y≈143px） | 状态栏 `statusBarsPadding` + `WxHomeTopBar` 44dp（`navHeight`） |
| 会话行高 | 64.8dp（分隔线 pitch 108px） | `WxDimen.chatCellHeight = 65dp` |
| 头像尺寸 | 39.0dp（x25–90 / y166–231） | `WxDimen.avatar = 40dp`，左 15dp |
| 头像字号/会话名 | 字形高约 16.8dp | `WxType.chatName = 17sp SemiBold` |
| 顶栏标题 | 字形高约 13.2dp（17sp 字形） | `WxType.navTitle = 17sp SemiBold` |
| 时间字号 | 12sp 级弱文字 | `WxType.caption = 12sp ink3` |
| divider 起点 | **63.0dp**（x=105px，=头像左15+头像40+间距8） | `WxDivider(insetStart = 63.dp)` |
| 未读角标 | 直径约 17.4dp（白字约 11sp） | `WxBadge`（约 17dp，白字 10sp） |
| 订阅号/服务通知方块 | 39dp 蓝方块 + 红点约 11.4dp | 40dp `WxColor.blue` 方块 + 11dp 红点 |
| Tab 栏 | 内容区自 y≈1234px，背景 `#F8F8F8`，底含手势区 | `WxTabBar` 内容 45dp（`tabBarHeight`）+ `navigationBarsPadding`，背景 `#FBFBFB` |
| 04 头部高 | 白色区 y0–335px ≈ 201.6dp | 头部 `height(200.dp)` 白底（保持 200dp） |
| 04 头像 | 灰块本体约 57.0dp（x37–131 / y143–237），左缘 x37px ≈ 22.2dp | `WxDimen.avatarLg = 57dp`，头部 Row 起始 padding 22dp |
| 04 昵称 | 字形高约 19.2dp | `WxType.bigTitle = 22sp SemiBold` |
| 04 ID | 字形高约 9.0dp（14sp 字形） | `WxType.idText = 14sp ink3` |
| 04 列表行高 | chevron 中心间距约 50.5dp | `WxDimen.cellHeight = 49dp` |
| 04 状态胶囊 | 高约 21dp（y264–301）；「＋状态」宽约 53dp；右侧圆钮约 22dp | `WxDimen.pill = 21dp`、圆角 11dp、13sp；首颗 `width(53.dp)`，圆钮 `22.dp`，1px `#DCDCDC` 描边 |
| 04 二维码 | 右上图标约 16dp | `WxDimen.iconSm = 16dp` |
| 04 Tab 选中 | 「我」绿色图标/文字（y1234–1280） | `WxTabBar(active = WxPage.ME)`，选中 `green` |
| 02 功能方块 | 约 33dp（8dp 圆角） | `WxDimen.iconSquare = 33dp`（`WxIconSquare` 默认） |
| 03 线性图标 | 约 18dp | `WxDimen.icon = 18dp`（`WxLineIcon` 默认） |
| chevron | 约 16dp | `WxDimen.chevron = 16dp`（`WxCell` 右侧箭头） |
| 顶栏返回 / Tab 图标 | 规范固定 24dp | 组件内部显式 `24.dp`（不引用 `WxDimen.icon`） |

> 说明：04 头像（57dp）、状态胶囊（21dp）、二维码（16dp）、02 方块（33dp）、03 线性图标（18dp）已按 PIL 实测回改 `WxDimen` 令牌；01 头像 40dp、会话行 65dp、divider 63dp、Tab 45dp 与实测一致（取整误差 ≤1dp）。顶栏返回键与 Tab 图标按规范固定 24dp。PIL 数值用于核对比例与位置，令牌为实现唯一依据。

---

## 5. 自检清单（每个页面交付前）

- [ ] `bash scripts/ui/compile-check.sh` 通过（不要并发构建）。
- [ ] 无 `WxStateBanner(` 调用、无 `http(s)://`、无旧商标词（可跑 `bash scripts/ui/audit-pages-ui.sh` 辅助，注意该脚本仍按 27 页清单审计，新增 3 路由不影响其全局词表检查）。
- [ ] 只引用 `WxColor/WxType/WxDimen/WxBrand/WxPage` 与本文件组件；无裸色值/裸间距。
- [ ] 不直接写 `Icons.Outlined.* / Icons.Filled.*`，图标一律走 `WxIcons.* / WxBrandIcons.* / WxButtons.*`（过渡期三套对象落地后替换种子页）；图标尺寸符合第 1.3/4 节实测值。
- [ ] 顶栏类型、分组数量与顺序、行高、灰块尺寸、chevron、Tab 选中态与 `ui-v3-spec.md` 第 5 节一致。
- [ ] 新增可复用组件已回填 `WxComponents.kt` 并登记到本文件。
- [ ] 页面末尾无残留 `WxStubPage` / `TODO()`。
