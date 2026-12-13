/**
 * 桌面端内置表情 token 解析（与 Android `BuiltInEmoji` / `EmojiTokenLogic` 同一套体系）。
 *
 * token 形态固定为 `[emoji:001]`（三位编号，1..86 对应
 * `public/builtin-emoji/emoji_builtin_###.webp`，与 Android drawable-nodpi 同源拷贝）。
 * 服务端仍按普通 text 落库/同步，桌面端只在渲染层把 token 内联成图片；
 * 会话列表、通知等纯文本面统一走 {@link sanitizeEmojiTokens} 降级为 `[表情]`。
 */

export const EMOJI_TOKEN_RE = /\[emoji:(\d{3})\]/g;

/** 内置表情数量（与 apps/mobile-android 资源清单 86 个一致）。 */
export const BUILTIN_EMOJI_COUNT = 86;

export interface EmojiPart {
  type: "text" | "emoji";
  /** type=text 时的原文片段。 */
  text?: string;
  /** type=emoji 时的表情编号（1..86）。 */
  index?: number;
  /** type=emoji 时的静态资源 URL。 */
  src?: string;
}

/** 编号 → public 静态资源 URL（Vite BASE_URL 兼容子路径部署）。 */
export function emojiAssetUrl(index: number): string {
  const n = String(index).padStart(3, "0");
  const base = import.meta.env.BASE_URL || "/";
  const prefix = base.endsWith("/") ? base : `${base}/`;
  return `${prefix}builtin-emoji/emoji_builtin_${n}.webp`;
}

/**
 * 把消息文本拆成文字/表情段。
 * - 命中 1..86 的 token → emoji 段（渲染 `<img>`）；
 * - 未知编号 token → 原样保留为 text 段（跨端未识别不吞内容，与 Android 一致）。
 */
export function parseEmojiParts(text: string, knownCount: number = BUILTIN_EMOJI_COUNT): EmojiPart[] {
  if (!text) return [];
  const parts: EmojiPart[] = [];
  let last = 0;
  EMOJI_TOKEN_RE.lastIndex = 0;
  for (const match of text.matchAll(EMOJI_TOKEN_RE)) {
    const index = Number(match[1]);
    const start = match.index ?? 0;
    if (start > last) {
      parts.push({ type: "text", text: text.slice(last, start) });
    }
    if (index >= 1 && index <= knownCount) {
      parts.push({ type: "emoji", index, src: emojiAssetUrl(index) });
    } else {
      parts.push({ type: "text", text: match[0] });
    }
    last = start + match[0].length;
  }
  if (last < text.length) {
    parts.push({ type: "text", text: text.slice(last) });
  }
  return parts;
}

/** 纯文本面降级：所有 `[emoji:0xx]` → `[表情]`（会话列表/通知/搜索/转发预览）。 */
export function sanitizeEmojiTokens(text: string): string {
  return text.replace(EMOJI_TOKEN_RE, "[表情]");
}
