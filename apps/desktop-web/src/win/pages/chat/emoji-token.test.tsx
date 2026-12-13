/**
 * 桌面端 [emoji:0xx] token 内联渲染测试（vitest，--pool=vmThreads）。
 *
 * 覆盖：
 *  1. parseEmojiParts 把连续 3 个 token 解析成 3 个 emoji 段（与 Android parts 对齐）；
 *  2. 混合文本 / 未知编号保留；
 *  3. sanitizeEmojiTokens 纯文本面降级；
 *  4. <EmojiText/> 真实渲染出 3 张内联 <img>（src 指向同源 webp 资源）；
 *  5. 通知管线 previewText 不泄漏原始 token。
 */
import { describe, expect, it } from "vitest";
import { render } from "@testing-library/react";
import {
  parseEmojiParts,
  sanitizeEmojiTokens,
  emojiAssetUrl,
  BUILTIN_EMOJI_COUNT,
} from "./emoji-token";
import { EmojiText } from "./EmojiText";
import { previewText } from "../notification-pipeline";

describe("emoji-token 解析", () => {
  it("连续 3 个 token → 3 个 emoji 段，编号与资源 URL 正确", () => {
    const parts = parseEmojiParts("[emoji:001][emoji:002][emoji:003]");
    const emojis = parts.filter((p) => p.type === "emoji");
    expect(emojis).toHaveLength(3);
    expect(emojis.map((p) => p.index)).toEqual([1, 2, 3]);
    expect(emojis[0].src).toContain("builtin-emoji/emoji_builtin_001.webp");
    expect(emojis[2].src).toContain("builtin-emoji/emoji_builtin_003.webp");
  });

  it("表情与文字混合时保留文本段", () => {
    const parts = parseEmojiParts("你好[emoji:001]呀[emoji:086]");
    expect(parts.map((p) => (p.type === "emoji" ? `e${p.index}` : p.text))).toEqual([
      "你好",
      "e1",
      "呀",
      "e86",
    ]);
  });

  it("未知编号 token 原样保留为文本，不吞内容", () => {
    const parts = parseEmojiParts("[emoji:999]");
    expect(parts).toHaveLength(1);
    expect(parts[0].type).toBe("text");
    expect(parts[0].text).toBe("[emoji:999]");
  });

  it("资源编号范围与 Android 86 个内置表情一致", () => {
    expect(BUILTIN_EMOJI_COUNT).toBe(86);
    expect(emojiAssetUrl(86)).toContain("emoji_builtin_086.webp");
  });

  it("sanitizeEmojiTokens 把 token 降级为可读占位", () => {
    expect(sanitizeEmojiTokens("[emoji:001]你好[emoji:086]")).toBe("[表情]你好[表情]");
    expect(sanitizeEmojiTokens("普通文本")).toBe("普通文本");
  });
});

describe("EmojiText 组件", () => {
  it("3 个表情渲染为 3 张内联图片，且不出现原始 token 文本", () => {
    const { container } = render(<EmojiText text="[emoji:001][emoji:002][emoji:003]" />);
    const imgs = container.querySelectorAll("img.wx-c2-emoji-img");
    expect(imgs).toHaveLength(3);
    expect((imgs[0] as HTMLImageElement).src).toContain("emoji_builtin_001.webp");
    expect((imgs[1] as HTMLImageElement).src).toContain("emoji_builtin_002.webp");
    expect((imgs[2] as HTMLImageElement).src).toContain("emoji_builtin_003.webp");
    expect(container.textContent).not.toContain("[emoji:");
  });

  it("混合文本与表情时文字原样可见", () => {
    const { container } = render(<EmojiText text="哈哈[emoji:001]！" />);
    expect(container.textContent).toContain("哈哈");
    expect(container.textContent).toContain("！");
    expect(container.querySelectorAll("img.wx-c2-emoji-img")).toHaveLength(1);
  });
});

describe("通知文案零泄漏", () => {
  it("previewText 把消息正文里的 token 降级为 [表情]", () => {
    const text = previewText({
      msg_id: "m1",
      conv_id: "c1",
      direction: "in",
      body: { kind: "text", text: "[emoji:001][emoji:002]在吗" },
    });
    expect(text).toBe("[表情][表情]在吗");
    expect(text).not.toContain("[emoji:");
  });
});
