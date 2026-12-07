/**
 * features 侧平台操作锁定前置守卫（第四轮第 3 项）。
 *
 * 契约第二节：
 * - 锁定判定以会话投影为准（`session.phase === "locked"`）；shell 的
 *   `lock-policy.ts` 由 AppProvider 把 store 快照注册为 `isSessionLocked()` 源，
 *   本模块直接复用，不自行解析错误文案；
 * - 策略镜像来自 shell `lock-policy.ts`（与 Rust `dispatch.inc::lock_policy` 一致），
 *   `lockDecision(actionId) === "deny"` 表示该平台操作在锁定态被拒；
 * - dispatch 返回 FORBIDDEN 的统一错误入口在 shell store（锁定会转锁屏提示），
 *   页面不要自己解析 FORBIDDEN 文案；本守卫只用于“直接调 PlatformPort”的分支，
 *   在发起调用前拦截，避免先调用再报错。
 *
 * 业务数据页（protected）在锁定态由 shell 切到锁屏，features 不自行渲染业务 UI；
 * 本守卫只覆盖可绕过锁屏的独立平台入口（选图/选文件/保存/复制/通知展示等）。
 * 未注册锁定源（如纯组件单测）时 fail-open 按未锁定处理，不臆造锁定。
 */

import { isSessionLocked, lockDecision, lockDenyReason } from "../../shell/lock-policy";

export interface LockGuard {
  /** 会话当前是否处于锁定态（投影为准）。 */
  readonly locked: boolean;
  /** 锁定态下该平台 action 是否被策略拒绝（deny）。 */
  isDenied: (actionId: string) => boolean;
  /**
   * 锁定且策略 deny 时返回可直接展示的中文提示（含原因与“请先解锁”）；
   * 未锁定或策略允许时返回 null。
   */
  denyMessage: (actionId: string) => string | null;
}

/** 命令式入口：在事件处理器里调用，返回非 null 即应中止本次平台调用。 */
export function lockedPlatformDeny(actionId: string): string | null {
  if (!isSessionLocked() || lockDecision(actionId) !== "deny") return null;
  const reason = lockDenyReason(actionId) ?? "该平台操作在锁定状态下不可用";
  return `锁定状态下不可用：${reason}，请先解锁`;
}

/** 渲染期入口：用于按钮 disabled / title 提示；点击时仍应再调一次 lockedPlatformDeny。 */
export function useLockGuard(): LockGuard {
  const locked = isSessionLocked();
  return {
    locked,
    isDenied: (actionId) => locked && lockDecision(actionId) === "deny",
    denyMessage: lockedPlatformDeny,
  };
}
