/**
 * 会话草稿生命周期（win/shell 专用）。
 *
 * 职责（任务 §2.4）：
 *  - 进入会话：`svc.conversation.getDraft(convId)` 拉取草稿；
 *  - 离开 / 切换会话：`svc.conversation.saveDraft(convId, text)`；
 *  - 保存失败：toast 真实 `ServiceError.code`，**不清空输入**（本 hook 不写 textarea）。
 *
 * 协作边界（重要遗留）：
 *  `win/pages/chat/composer.tsx` 归 C 代理所有（本轮禁改），它自持 textarea 文本、
 *  只暴露 `onSend`，没有 draft value/onChange props。因此这里用「事件委托记录输入 +
 *  切会话时读当前 textarea」的只读桥接实现生命周期；待 C 的 Composer 支持
 *  `draft` / `onDraftChange` 后，应把本 hook 接到正式 props 上，移除 DOM 桥接。
 *  列表行的 `[草稿]` 前缀不依赖本 hook，直接读 `conversation.drafts` 快照。
 */
import { useEffect, useRef } from "react";
import { useDesktopAppService } from "../service";
import { useToast } from "../ui";
import { isDemoMode } from "../demo";
import { serviceErrorCode } from "./conversation-actions";

/** 用原生 value setter + input 事件把草稿写进 React 受控 textarea（仅进入会话时 best-effort）。 */
function setTextareaValue(ta: HTMLTextAreaElement, value: string): void {
  const setter = Object.getOwnPropertyDescriptor(window.HTMLTextAreaElement.prototype, "value")?.set;
  if (setter) setter.call(ta, value);
  else ta.value = value;
  ta.dispatchEvent(new Event("input", { bubbles: true }));
}

/**
 * 绑定当前会话的草稿读写。必须在 `ChatContent` 顶层无条件调用（hooks 顺序稳定），
 * 传 `undefined`（未选会话）时不发请求。
 */
export function useConversationDraftLifecycle(convId: string | undefined): void {
  const svc = useDesktopAppService();
  const toast = useToast();
  const convIdRef = useRef<string | undefined>(convId);
  convIdRef.current = convId;
  /** 事件委托记录的各会话最新输入，作为组件卸载（textarea 已移除）时的兜底。 */
  const textRef = useRef<Record<string, string>>({});

  // 记录 Composer textarea 的用户输入（捕获阶段，React onChange 之前也能拿到值）。
  useEffect(() => {
    const onInput = (e: Event) => {
      const el = e.target;
      if (
        el instanceof HTMLTextAreaElement &&
        el.classList.contains("wx-textarea") &&
        convIdRef.current
      ) {
        textRef.current[convIdRef.current] = el.value;
      }
    };
    document.addEventListener("input", onInput, true);
    return () => document.removeEventListener("input", onInput, true);
  }, []);

  useEffect(() => {
    // 演示态：只渲染 fixture，不发任何真实 action（任务 §2.7）。
    if (!convId || isDemoMode()) return;
    // 复制 ref 当前持有的草稿记录引用：cleanup 运行时 textRef.current 可能已变化，
    // 规则要求 cleanup 不直接读 ref.current；本 hook 只原地变更该记录对象，副本与之一致。
    const textByConv = textRef.current;
    const cancelled = false;

    // 进入会话：拉草稿并 best-effort 回填到输入框。
    void svc.conversation
      .getDraft(convId)
      .then((text) => {
        if (cancelled || !text) return;
        const ta = document.querySelector<HTMLTextAreaElement>(".wx-chat .wx-textarea");
        if (ta && ta.value !== text) {
          setTextareaValue(ta, text);
          textRef.current[convId] = text;
        }
      })
      .catch((e: unknown) => {
        if (!cancelled) toast(`草稿读取失败（${serviceErrorCode(e)}）`);
      });

    // 离开 / 切会话：保存当前输入；失败只提示，不清空。
    return () => {
      const live = document.querySelector<HTMLTextAreaElement>(".wx-chat .wx-textarea")?.value;
      const text = live != null ? live : textByConv[convId];
      if (text && text.trim()) {
        void svc.conversation.saveDraft(convId, text).catch((e: unknown) => {
          toast(`草稿保存失败（${serviceErrorCode(e)}），输入内容已保留`);
        });
      }
    };
  }, [convId, svc, toast]);
}
