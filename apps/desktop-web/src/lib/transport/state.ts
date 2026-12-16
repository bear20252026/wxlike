/**
 * 核心会话的可变状态与代次台账（B3 从 core-transport.ts 拆出，issue #527）。
 *
 * 会话切换（resetCoreSession）会让旧代次在途请求一律丢弃；dispatch 与错误归一化
 * 都从这里读当前 generation / pending 台账。状态集中在本模块，避免 session↔dispatch
 * 循环依赖。
 */
import { setFallbackTransport } from "../http";
import type { CoreHandle } from "../../shell/core-contract";

export interface CoreSessionSnapshot {
  installed: boolean;
  generation: number;
  /** 在途（已 dispatch、还没落地）的 request_id。会话切换会清空这张台账。 */
  pending: string[];
  /** 本代次被丢弃的旧会话结果条数（可观测的"不泄露"计数）。 */
  dropped: number;
}

interface Session {
  core: CoreHandle | null;
  generation: number;
  pending: Set<string>;
  dropped: number;
}

export let session: Session = { core: null, generation: 0, pending: new Set(), dropped: 0 };

export function coreSessionSnapshot(): CoreSessionSnapshot {
  return {
    installed: session.core !== null,
    generation: session.generation,
    pending: [...session.pending],
    dropped: session.dropped,
  };
}

/** 只给用例读：重置全部模块级状态（代次与台账），避免跨用例串味。 */
export function __resetCoreSessionForTests(): void {
  session = { core: null, generation: 0, pending: new Set(), dropped: 0 };
  setFallbackTransport(null);
}

/** 装上核心句柄（installCoreSession 调用）。 */
export function setSessionCore(core: CoreHandle): void {
  session = { ...session, core };
}

/** 卸载核心句柄（uninstallCoreSession 调用）。 */
export function clearSessionCore(): void {
  session = { ...session, core: null };
}

/**
 * 会话切换：generation +1、清空在途台账并把本次在途条数累计进 dropped。
 * 返回被丢弃的在途请求数（resetCoreSession 据此向用例报告）。
 */
export function advanceSessionGeneration(): number {
  const dropped = session.pending.size;
  session = {
    core: session.core,
    generation: session.generation + 1,
    pending: new Set(),
    dropped: session.dropped + dropped,
  };
  return dropped;
}
