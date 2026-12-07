/**
 * resume registry（shell 提供，features 逐页接）——第四轮契约第一节，签名冻结。
 *
 * 用途：core_subscribe 出现缺口（gap）或断线重连恢复后，shell 先完成工作区全量
 * 补拉（loadWorkspace），再经 notifyResume 通知**当前已挂载**的业务页面按各自
 * 既有挂载逻辑重拉；页面没挂载就不会被调用，不能假装刷新过。
 *
 * 注册语义（二选一里采用"替换 + 注销只认自己那次"）：
 * - 同一 id 重复 register：替换旧 handler 并 console.warn；
 * - 返回的注销函数只在 map 里当前 handler 仍是本次注册的那个时才删除，
 *   因此旧注册的注销函数不会误删后来替换上去的新 handler。
 *
 * 错误面：notifyResume 用 allSettled，单条 handler 失败不中断其它订阅者；
 * 失败逐条 console.error，并经 AppProvider 注入的 toast sink 汇总提示
 * “有 N 个页面刷新失败”，不静默吞错。
 */
import { useEffect, useRef } from "react";

export type ResumeReason =
  | "stream_reset" // 核心进程重启，事件流重置
  | "journal_truncated" // 补发窗口已被清理策略滚过
  | "journal_lost" // 持久层缺失/损坏，确实补不出来
  | "retention_expired" // 超出保留窗口
  | "invalid_cursor" // 游标形状/流 id 不认
  | "cursor_ahead" // 游标超前于 head，状态不可信
  | "unknown"; // 桥不可用/回执坏，按最保守处理

export interface ResumeContext {
  /** 桥回执里的 refetch action_id 清单（可能为空）。 */
  refetch: string[];
  reason: ResumeReason;
}

export type ResumeHandler = (ctx: ResumeContext) => void | Promise<void>;

type ResumeToastSink = (text: string, tone?: "info" | "error") => void;

const subscribers = new Map<string, ResumeHandler>();
let toastSink: ResumeToastSink | null = null;

/**
 * 内部接线：AppProvider 挂载时把 store.toast 注入，让 notifyResume 的汇总失败
 * 能在界面上可见；卸载时置 null。不属于冻结的公开签名。
 */
export function __setResumeToastSink(sink: ResumeToastSink | null): void {
  toastSink = sink;
}

/** 测试/重置用：清空注册表与 toast sink。 */
export function __resetResumeRegistryForTests(): void {
  subscribers.clear();
  toastSink = null;
}

export function registerResumeSubscriber(id: string, handler: ResumeHandler): () => void {
  if (subscribers.has(id)) {
    // 重复注册：替换旧 handler 并留痕，避免静默覆盖。
    console.warn(`[resume-registry] 订阅 id "${id}" 重复注册，已替换旧 handler`);
  }
  subscribers.set(id, handler);
  return () => {
    // 只注销自己那次：若 id 已被更新的 handler 替换，不动新 handler。
    if (subscribers.get(id) === handler) {
      subscribers.delete(id);
    }
  };
}

/**
 * React hook：组件挂载时注册、卸载时注销；handler 用 ref 包一层，
 * 避免每次渲染都因闭包变化而重复注册。
 */
export function useResumeOnReconnect(id: string, handler: ResumeHandler): void {
  const handlerRef = useRef(handler);
  handlerRef.current = handler;
  useEffect(() => {
    const unregister = registerResumeSubscriber(id, (ctx) => handlerRef.current(ctx));
    return unregister;
  }, [id]);
}

export async function notifyResume(ctx: ResumeContext): Promise<void> {
  // 只通知当前已挂载的订阅者；没有订阅者时直接 resolve，不伪造刷新。
  const handlers = Array.from(subscribers.values());
  if (handlers.length === 0) return;

  const results = await Promise.allSettled(
    handlers.map((handler) => Promise.resolve().then(() => handler(ctx))),
  );
  const failures = results.filter(
    (result): result is PromiseRejectedResult => result.status === "rejected",
  );
  if (failures.length === 0) return;

  for (const failure of failures) {
    console.error("[resume-registry] 页面刷新失败：", failure.reason);
  }
  const summary = `有 ${failures.length} 个页面刷新失败，请手动刷新`;
  console.error(`[resume-registry] ${summary}`);
  toastSink?.(summary, "error");
}
