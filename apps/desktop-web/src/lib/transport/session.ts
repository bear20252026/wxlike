/**
 * 核心会话生命周期与账号本地状态清理（B3 从 core-transport.ts 拆出，issue #527）。
 *
 * 可变状态/代次台账在 ./state；本模块负责装配按域路由的 transport、会话切换副作用
 * （清遗留 localStorage 会话）以及账号本地状态（localStorage/sessionStorage/核心 IndexedDB）清理。
 */
import {
  clearAccountLocalStorage,
  clearLegacySession,
  setFallbackTransport,
} from "../http";
import { clearBrowserSecretCache } from "../../shell/platform/web-platform";
import type { CoreHandle } from "../../shell/core-contract";
import { coreRoutingTransport } from "./dispatch";
import {
  advanceSessionGeneration,
  clearSessionCore,
  session,
  setSessionCore,
} from "./state";

/** 装上 Rust 核心：把默认出口换成"按域路由"。返回装好后的代次。 */
export function installCoreSession(core: CoreHandle): number {
  setSessionCore(core);
  setFallbackTransport(coreRoutingTransport());
  return session.generation;
}

/** 卸载（宿主没了/测试收尾）：默认出口退回遗留 fetch。 */
export function uninstallCoreSession(): void {
  clearSessionCore();
  setFallbackTransport(null);
}

/**
 * 服务器切换 / 账号切换 / 退出登录时必须走这里。三件事一次做完，返回值让断言有得比：
 *
 * * `generation += 1`：旧代次在途请求落地时**一律丢弃**（`staleError`），所以
 *   上一个用户的转账/领红包结果不会写进新会话的界面；
 * * `pending` 台账清空、`dropped` 计数增加 —— 用例断言"切换前挂着的这条确实被算了"；
 * * `clearLegacySession()` 抹掉 localStorage 里残留的 bearer/base/身份（分裂会话的
 *   另一半来源），返回实际删掉的键名，断言得以落在"真的删了哪几个键"。
 */
export function resetCoreSession(reason: string): {
  generation: number;
  dropped: number;
  clearedKeys: string[];
  reason: string;
} {
  const dropped = advanceSessionGeneration();
  const generation = session.generation;
  const clearedKeys = clearLegacySession();
  return { generation, dropped, clearedKeys, reason };
}

/**
 * H-40: 清本账号的完整本地状态。
 *
 * localStorage 部分（缓存密钥、设备 id、旧服务器地址）在这里同步清；
 * IndexedDB 部分（outbox / 事件 / 敏感缓存密文）走核心 `clearLocalState()`。
 * 必须 await 这个函数，才能加载新账号的工作区。核心没有 clearLocalState
 * （测试替身或旧产物）时只清 localStorage，并如实记错误；不能把"没清"说成"清了"。
 */
export interface AccountLocalPurge {
  /** 实际删掉的 localStorage 键。 */
  keys: string[];
  /** IndexedDB 是否已经被核心清空。 */
  core: boolean;
  /** sessionStorage/内存里清掉的会话级 secret 条目数。 */
  secretsCleared: number;
  /** 核心清空失败时的原因；成功为 undefined。 */
  error?: string;
}

/** 浏览器侧（localStorage/sessionStorage/内存）的清理结果。 */
export interface AccountBrowserState {
  keys: string[];
  secretsCleared: number;
}

/** 同步清 localStorage 的账号键与 sessionStorage/内存的 secret 缓存。 */
export function clearAccountBrowserState(): AccountBrowserState {
  return {
    keys: clearAccountLocalStorage(),
    secretsCleared: clearBrowserSecretCache(),
  };
}

/** 只清核心 IndexedDB；不抛异常，把失败原因交给调用方展示。 */
export async function clearCoreLocalState(): Promise<{ core: boolean; error?: string }> {
  const core = session.core;
  if (!core || typeof core.clearLocalState !== "function") {
    return { core: false, error: "核心未提供 clearLocalState" };
  }
  try {
    await core.clearLocalState();
    return { core: true };
  } catch (error) {
    return { core: false, error: error instanceof Error ? error.message : String(error) };
  }
}

export async function purgeAccountLocalState(): Promise<AccountLocalPurge> {
  const local = clearAccountBrowserState();
  const status = await clearCoreLocalState();
  return { ...local, ...status };
}
