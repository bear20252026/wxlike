/**
 * 锁定态前端策略（消费构建期生成物）。
 *
 * 清单来源：`../generated/lock-policy`，由 `scripts/gen-lock-policy-ts.mjs`
 * 从仓库级唯一事实源 `contracts/lock-policy.json` 生成（pretypecheck/prebuild 自动跑）。
 * 本文件禁止再 import JSON 或手写 allow/deny 清单——改策略只改 contracts/lock-policy.json，
 * 重新生成后前后端拿到的是同一句话。生成物目录已 gitignore，缺失时 tsc 直接失败。
 *
 * 锁定判定以会话投影为准（session.phase === "locked"），不靠解析错误文案。
 * - allow：锁定时仍可调用（窗口控制、托盘角标、通知权限、自启、快捷键、服务器配置读取、
 *   连接状态/重连/水位清理、解锁/锁定、会话投影/恢复/退出、密钥状态、app.info/capabilities）。
 * - deny：锁定时前端直接拦截不发 dispatch，并给“锁定状态下不可用：<reason>，请先解锁”。
 * - protected：其余业务数据 action；平台操作不适用该分类。
 *
 * 判定顺序冻结：allow → deny 精确 → deny 前缀 → protected。
 */
import { LOCK_ALLOW, LOCK_DENY, LOCK_DENY_PREFIXES } from "../generated/lock-policy";

export type LockDecision = "allow" | "deny" | "protected";

/** 精确 allow 集合（来自生成常量 LOCK_ALLOW）。 */
const ALLOW_ACTIONS = new Set<string>(LOCK_ALLOW);

/** 精确 deny 动作 → 中文原因（来自生成常量 LOCK_DENY，前后端同一句话）。 */
const DENY_REASONS = new Map<string, string>(
  LOCK_DENY.map((entry) => [entry.action, entry.reason]),
);

/** deny 前缀表（如 platform.secrets. / platform.file.），按生成顺序匹配。 */
const DENY_PREFIXES: Array<{ prefix: string; reason: string }> = LOCK_DENY_PREFIXES.map(
  (entry) => ({ prefix: entry.prefix, reason: entry.reason }),
);

export function lockDecision(actionId: string): LockDecision {
  if (ALLOW_ACTIONS.has(actionId)) return "allow";
  if (DENY_REASONS.has(actionId)) return "deny";
  if (DENY_PREFIXES.some((entry) => actionId.startsWith(entry.prefix))) return "deny";
  return "protected";
}

/** deny 时返回生成常量中的中文原因（不含“请先解锁”后缀，由调用方拼提示）；非 deny 返回 null。 */
export function lockDenyReason(actionId: string): string | null {
  const exact = DENY_REASONS.get(actionId);
  if (exact) return exact;
  for (const entry of DENY_PREFIXES) {
    if (actionId.startsWith(entry.prefix)) return entry.reason;
  }
  return null;
}

/**
 * 运行时锁定态来源：AppProvider 挂载时注册 `() => store.getSnapshot().session.phase === "locked"`。
 * 纯策略函数（lockDecision/lockDenyReason）不依赖 React；平台适配器据此在调用前拦截。
 */
let lockStateSource: (() => boolean) | null = null;

export function setLockStateSource(source: (() => boolean) | null): void {
  lockStateSource = source;
}

/** 当前是否处于锁定态；来源未注册或读取异常时按未锁定处理（fail-open 给桥裁决，不臆造锁定）。 */
export function isSessionLocked(): boolean {
  try {
    return lockStateSource?.() === true;
  } catch {
    return false;
  }
}
