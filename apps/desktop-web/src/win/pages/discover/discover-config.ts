/**
 * 发现页生产静态配置（非 demo 种子数据）。
 *
 * 从旧 `discover/fixtures.ts` 拆出：DISCOVER_ENTRIES 是真实菜单入口的元数据
 * （图标/色调/跳转），SETTINGS_NAV 是发现设置弹窗的左侧导航；它们在生产 UI 中直接使用，
 * 不属于演示假数据。演示用的小程序/文章种子数据已迁到 `win/demo/discover-fixtures.ts`，
 * 仅在显式 demo 模式下经动态 import 加载，不进入生产静态依赖图。
 */

export type Tone = "brand" | "warning" | "danger" | "link";

export interface DiscoverEntry {
  id: string;
  name: string;
  icon: string;
  tone: Tone;
  to?: string;
  thumb?: boolean;
}

/* 发现九宫格入口（基线 10/11/30：动态 / 短视频 / 搜索 / 游戏 / 小程序） */
export const DISCOVER_ENTRIES: DiscoverEntry[] = [
  { id: "moments", name: "动态", icon: "image", tone: "brand", to: "/discover/moments", thumb: true },
  { id: "channels", name: "短视频", icon: "video", tone: "warning", to: "/discover/channels" },
  { id: "search", name: "搜索", icon: "search", tone: "danger", to: "/discover/search" },
  { id: "games", name: "游戏", icon: "play", tone: "link" },
  { id: "mini", name: "小程序", icon: "grid", tone: "link", to: "/discover/mini" },
];

/* 发现设置弹窗 · 左侧导航（基线 12） */
export const SETTINGS_NAV = [
  { id: "account", name: "账号与存储", icon: "account" },
  { id: "general", name: "通用", icon: "gear" },
  { id: "shortcut", name: "快捷键", icon: "keyboard" },
  { id: "notify", name: "通知", icon: "bell" },
  { id: "plugin", name: "插件", icon: "plugin" },
  { id: "about", name: "关于", icon: "info" },
] as const;
