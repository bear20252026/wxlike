# WxLike v5 · macOS 平台层契约（冻结）

> 目的：0.3.0 Windows 页面层（`apps/desktop-web/src/win/**`）是唯一页面实现，macOS 版**不复制页面**，只加平台层。
> 本文件是并行子代理之间的接口契约，改动前先读。

## 0. 硬约束

1. **不改页面布局**：`tokens.css` 的颜色/间距/字号层级、`ui.tsx` 组件尺寸、各 `pages/**` 的结构与栅格一律不动。
2. 允许的差异只有：标题栏 inset、字体栈、滚动条样式、菜单/快捷键/弹窗呈现方式、平台控件可见性。
3. 同一文件只能由一个子代理写（见 §3 所有权表）。
4. 35 张视觉基线（`ui-design-reference-windows/`）仍是验收基准；macOS 版在这 35 项上不得因适配而退化（对照时忽略标题栏左侧 traffic light 区域）。

## 1. 平台判定与共享 API（`src/win/platform.ts`，已冻结，勿改签名）

```ts
export type Platform = "macos" | "windows" | "web";
export const PLATFORM: Platform;
export const isMac: boolean;      // PLATFORM === "macos"
export const isWindows: boolean;
export const isHost: boolean;     // 运行在 Tauri 宿主里
export const modKey: "⌘" | "Ctrl";        // 展示用
export const modKeyAlt: "⌥" | "Alt";
export const MENU_LABELS: Record<string, string>; // 菜单项展示名（⌘ 版 / Ctrl 版）
export async function invokeHost<T>(cmd: string, args?): Promise<T | null>; // 宿主不可用返回 null
export function onHostEvent(name: string, cb: (payload: unknown) => void): Promise<() => void>;
```

判定顺序：`__TAURI_INTERNALS__` 存在时读宿主平台（`platform()` 异步探测 + `PLATFORM_HINT` 注入），否则按 UA 兜底。

## 2. 宿主侧契约（`ui/src-tauri`）

### 2.1 配置分层（不改 Windows 产物）

- `tauri.conf.json`：**保持 Windows 现状**（`decorations:false`、`targets:["msi","nsis"]`），macOS workflow 用 `--config` 深合并覆盖。
- `tauri.macos.conf.json`（新增）：`decorations:true`、`titleBarStyle:"Overlay"`、`hiddenTitle:true`、`trafficLightPosition:{x:20,y:22}`、`targets:["app","dmg"]`、`bundle.macOS.minimumSystemVersion:"11.0"`。
- 前端靠 `PLATFORM` 判断是否渲染自绘窗口按钮，**不靠配置探测**。

### 2.2 Rust 命令面（新增，前缀 `mac_`）

| 命令 | 入参 | 返回 | 说明 |
|---|---|---|---|
| `mac_prefs` | — | `{appearance:"system"｜"light"｜"dark", unread:number, dockBadge:boolean}` | 宿主偏好读取 |
| `mac_set_appearance` | `{mode}` | `{ok:boolean}` | `app.set_theme`/窗口 appearance |
| `mac_set_badge` | `{count}` | `{ok:boolean}` | Dock badge（`set_badge_count`） |
| `mac_focus_window` | — | `{ok:boolean}` | 通知点击后聚焦主窗 |
| `win_control` / `win_state` | 既有 | 既有 | macOS 下 pin 无效、maximize→zoom、fullscreen 走原生 |

### 2.3 生命周期

- `RunEvent::Reopen`：显示并聚焦主窗（Dock 点击重开）。
- `WindowEvent::CloseRequested`：隐藏窗口、不退出进程；`Cmd+Q` / 菜单 Quit 才真退出（`app.exit(0)`）。
- `activation_policy`: `Regular`。

### 2.4 原生菜单项 id（前后端共用）

`about` / `preferences`（⌘,）/ `new_chat`（⌘N）/ `find`（⌘F）/ `close_window`（⌘W）/ `hide`（⌘H）/ `quit`（⌘Q）/ `toggle_fullscreen`（Ctrl⌘F）/ `minimize`（⌘M）/ 标准 Edit 角色（undo/redo/cut/copy/paste/select_all）。
菜单事件通过 `emit("mac:menu", { id })` 广播，前端 `onHostEvent("mac:menu", …)` 消费。

## 3. 文件所有权（互斥）

| 子代理 | 独占文件 |
|---|---|
| M1 宿主/壳 | `ui/src-tauri/**`、`apps/desktop-web/src/win/platform.ts`、`shell.tsx`、`win.css`（仅追加 `/* macOS */` 段）、`theme.tsx`、`main.tsx` |
| M2 交互/系统 | `apps/desktop-web/src/win/macos/**`（新目录）、`pages/settings.tsx`、`pages/settings/settings.css`、`pages/login.tsx`、`pages/overlays.tsx`、`pages/chat/**` |
| M3 CI | `.github/workflows/macos-installer.yml`、`ui/src-tauri/tauri.macos.conf.json`（若 M1 未建则由 M3 建）、`scripts/mac-*.sh` |
| 禁改 | `tokens.css` 的颜色/间距/字号、`ui.tsx`、`icons.tsx`、`data.ts`、`router.ts`、其余 `pages/**`（M2 名单外）、`package.json`（需加依赖先报） |

## 4. macOS 视觉细节（数值冻结）

- 标题栏高度沿用 40px；macOS 下 `.wx-titlebar` 增加 `padding-left: 78px`（traffic light 区），`--wx-titlebar-inset: 78px`。
- 右侧组 `.wx-titlebar__controls` 在 `isMac` 时不渲染（用 `display:none` 也会留白，直接不渲染）。
- 字体栈：`--wx-font: -apple-system, BlinkMacSystemFont, "SF Pro Text", "PingFang SC", "Helvetica Neue", sans-serif`（仅 macOS 生效，Windows/Web 保持原栈）。
- 滚动条：macOS 下 `::-webkit-scrollbar{width:0;height:0}` + `overlay` 语义（不占位、hover 才显形由系统负责）。
- 弹性滚动：`html,body{overscroll-behavior:contain}`，列表容器 `-webkit-overflow-scrolling:touch`。
- sheet：`position:fixed; top:0; left:0; right:0; margin:0 auto`，宽 = `min(720px, 100% - 32px)`，圆角 `0 0 12px 12px`（上圆角贴标题栏）、阴影 `0 24px 60px rgba(0,0,0,.28)`，进场 `translateY(-16px)+opacity` 180ms ease-out。

## 5. 验收

1. `npm run build` + `npx tsc --noEmit` 干净；`npm run check:host` 通过。
2. 35 张基线在 macOS 平台层下重拍（忽略左侧 traffic light 区），MAE 不得比 Windows 版劣化超过 +3。
3. 5 档窗口尺寸 + 全屏 + 明暗双主题截图齐全。
4. `lipo -info` 显示 `x86_64 arm64`；`codesign -dv` 记录 ad-hoc 状态（不假装已公证）。
5. 真实 `.dmg` 安装启动截图（Mac Mini 实机）。
