/** 收藏组本地演示数据（中性夹具；不修改共享 data.ts）。 */

export type FavKind = "link" | "video" | "file" | "image" | "chat" | "voice" | "channels" | "mini";

export interface FavNavItem {
  id: string;
  label: string;
  icon: string;
  /** 右侧附加（如标签的 chevron） */
  chevron?: boolean;
}

/** 二级导航：全部收藏 + 最近使用/链接/图片与视频/文件/聊天记录/语音/视频号/小程序/标签。 */
export const FAV_NAV: FavNavItem[] = [
  { id: "all", label: "全部收藏", icon: "grid" },
  { id: "recent", label: "最近使用", icon: "clock" },
  { id: "link", label: "链接", icon: "link" },
  { id: "media", label: "图片与视频", icon: "image" },
  { id: "file", label: "文件", icon: "file" },
  { id: "chat", label: "聊天记录", icon: "chat" },
  { id: "voice", label: "语音", icon: "mic" },
  { id: "channels", label: "视频号", icon: "video" },
  { id: "mini", label: "小程序", icon: "grid" },
  { id: "tags", label: "标签", icon: "tag", chevron: true },
];

export interface FavCardItem {
  id: string;
  title: string;
  desc?: string;
  source?: string;
  author?: string;
  time: string;
  kind: FavKind;
  tag?: string;
  /** 文件大小等副信息 */
  meta?: string;
}

/** 「全部收藏」混合流（依据 09 深色参考）。 */
export const FAV_ALL: FavCardItem[] = [
  { id: "a1", title: "e路畅通", source: "e路畅通", author: "Bear", time: "9月28日", kind: "link", tag: "链接" },
  { id: "a2", title: "羽希8320的视频", source: "羽希8320", author: "Bear", time: "7月29日", kind: "video", tag: "视频" },
  {
    id: "a3",
    title: "夜读 | 我没活成你想要的样子，但这样也挺好",
    desc: "我学会了在平凡的生活里发现惊奇，这件事其实比环游世界更难。",
    source: "南方都市报",
    author: "Bear",
    time: "7月19日",
    kind: "link",
    tag: "链接",
  },
  { id: "a4", title: "base", desc: "APK 36.3MB", source: "Bear", time: "2024年8月12日", kind: "file", meta: "APK 36.3MB" },
  {
    id: "a5",
    title: "人民日报顶级新年贺词—诗词版",
    desc: "“辞暮尔尔，烟火年年。朝朝暮暮，岁岁平安。”",
    source: "Bear",
    time: "2024年2月8日",
    kind: "image",
    tag: "图片",
  },
  {
    id: "a6",
    title: "龙年高级罕见的春节诗词",
    desc: "大家沉醉对芳筵yán。愿新年，胜旧年。",
    source: "Bear",
    time: "2024年2月8日",
    kind: "image",
    tag: "图片",
  },
];

/** 「链接」列表（依据 19 浅色 / 28 窄版参考）。 */
export const FAV_LINKS: FavCardItem[] = [
  {
    id: "l1",
    title: "夜读 | 我没活成你想要的样子，但这样也挺好",
    desc: "我学会了在平凡的生活里发现惊奇，这件事其实比环游世界更难。",
    source: "南方都市报",
    author: "Bear",
    time: "7月19日",
    kind: "link",
    tag: "链接",
  },
  {
    id: "l2",
    title: "人民日报顶级新年贺词—诗词版",
    desc: "“辞暮尔尔，烟火年年。朝朝暮暮，岁岁平安。”",
    source: "Bear",
    time: "2024年2月8日",
    kind: "link",
    tag: "链接",
  },
  {
    id: "l3",
    title: "龙年高级罕见的春节诗词",
    desc: "大家沉醉对芳筵yán。愿新年，胜旧年。",
    source: "Bear",
    time: "2024年2月8日",
    kind: "link",
    tag: "链接",
  },
  {
    id: "l4",
    title: "无限卡 · ∞",
    desc: "用最高效的方法，付出不亚于他人的努力",
    source: "内容号用户",
    time: "2023年9月17日",
    kind: "link",
    tag: "链接",
  },
  {
    id: "l5",
    title: "免费领取 | 小升初语文必考课外知识电子版（题目 + 答案）",
    desc: "快帮孩子收藏吧！",
    source: "群聊",
    time: "2020年5月22日",
    kind: "link",
    tag: "链接",
  },
];

export const FAV_CATEGORY_TITLE: Record<string, string> = {
  all: "全部收藏",
  recent: "最近使用",
  link: "链接",
  media: "图片与视频",
  file: "文件",
  chat: "聊天记录",
  voice: "语音",
  channels: "视频号",
  mini: "小程序",
  tags: "标签",
};

export function favItemsFor(id?: string): FavCardItem[] {
  switch (id) {
    case "link":
      return FAV_LINKS;
    case "recent":
      return FAV_LINKS.slice(0, 3);
    case "all":
    case undefined:
      return FAV_ALL;
    default:
      return [];
  }
}
