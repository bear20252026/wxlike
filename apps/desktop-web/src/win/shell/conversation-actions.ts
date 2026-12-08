/**
 * 会话列表写动作的 UI 包装（win/shell 专用）。
 *
 * 铁律（docs/win-service-contract.md §3/§8）：
 *  - 写操作只经 `win/service` barrel 的 `svc.conversation.*`，幂等键由 service 生成；
 *  - service 已做乐观更新 + 失败回滚，这里只负责把真实 `ServiceError.code` 提示给用户，
 *    绝不静默 catch、绝不把失败当成功；
 *  - macOS 原生右键菜单（`win/macos/context-menu.tsx`，本轮禁改）后续应复用本模块的
 *    回调，而不是在菜单里各自 toast。
 */
import { ServiceError, type Conversation, type DesktopAppService } from "../service";

/** 从任意抛出值取稳定错误码；非 ServiceError 归一为 UNKNOWN（不吞错）。 */
export function serviceErrorCode(e: unknown): string {
  return e instanceof ServiceError ? e.code : "UNKNOWN";
}

/** 置顶 / 取消置顶；失败时 service 已回滚，这里 toast 真实错误码。 */
export async function toggleConversationPinned(
  svc: DesktopAppService,
  toast: (message: string) => void,
  conv: Conversation,
): Promise<void> {
  const next = !conv.pinned;
  try {
    await svc.conversation.setPinned(conv.conv_id, next);
  } catch (e) {
    toast(`置顶操作失败（${serviceErrorCode(e)}）`);
  }
}

/** 免打扰 / 取消免打扰；失败时 service 已回滚，这里 toast 真实错误码。 */
export async function toggleConversationMuted(
  svc: DesktopAppService,
  toast: (message: string) => void,
  conv: Conversation,
): Promise<void> {
  const next = !conv.muted;
  try {
    await svc.conversation.setMuted(conv.conv_id, next);
  } catch (e) {
    toast(`免打扰设置失败（${serviceErrorCode(e)}）`);
  }
}

/** 全部已读；失败时 service 已回滚未读数与各行 unread，这里 toast 真实错误码。 */
export async function markAllConversationsRead(
  svc: DesktopAppService,
  toast: (message: string) => void,
): Promise<void> {
  try {
    await svc.conversation.readAll();
  } catch (e) {
    toast(`全部已读失败（${serviceErrorCode(e)}）`);
  }
}
