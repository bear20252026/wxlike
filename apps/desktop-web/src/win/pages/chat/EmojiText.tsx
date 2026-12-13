import { useMemo } from "react";
import { parseEmojiParts } from "./emoji-token";

/**
 * 聊天气泡内联表情文本：把 `[emoji:001]` 渲染成内置 webp 图片，
 * 其余文字原样输出。一条消息里可同时有文字和多个表情，视觉上是一个气泡内一串表情。
 *
 * 与 Android `InlineEmojiText` 语义对齐：未知 token 原样显示，不吞内容。
 */
export function EmojiText({ text, className }: { text: string; className?: string }) {
  const parts = useMemo(() => parseEmojiParts(text), [text]);
  return (
    <span className={className} data-testid="wx-emoji-text">
      {parts.map((part, i) =>
        part.type === "emoji" ? (
          <img
            key={`emoji-${i}`}
            className="wx-c2-emoji-img"
            src={part.src}
            alt=""
            draggable={false}
          />
        ) : (
          <span key={`text-${i}`}>{part.text}</span>
        ),
      )}
    </span>
  );
}
