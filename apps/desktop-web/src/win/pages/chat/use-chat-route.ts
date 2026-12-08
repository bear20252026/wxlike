/**
 * chat/ 子目录专用路由读取。
 *
 * 背景：`win/pages/chat.tsx`（B 代理拥有，本轮禁改）渲染 `<MessageList/>` /
 * `<Composer/>` / `<MembersPanel/>` 时**不把 chatId 作为 props 下传**，只传
 * msgs/isGroup/onSend/onClose/open。chat/ 组件因此自行从 hash 路由
 * （`#/chats/:convId`）读取当前会话 id，不修改 chat.tsx 的 props 契约。
 *
 * 只读消费 `win/router.ts`，不新增路由、不改路由语义。
 */
import { useRoute, segments } from "../../router";

/** 当前聊天会话 id（`/chats/:convId`）；`/chats` 空态或其它路由返回 undefined。 */
export function useChatConvId(): string | undefined {
  const route = useRoute();
  const seg = segments(route.path);
  return seg[0] === "chats" ? seg[1] : undefined;
}

/** 读取当前 hash query 上的某个参数（如 `preview=1&media=...`）。 */
export function useChatRouteParam(name: string): string | null {
  const route = useRoute();
  return route.params.get(name);
}
