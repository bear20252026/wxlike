/**
 * 核心会话生命周期与账号本地状态清理（B3 从 core-transport.ts 拆出，issue #527；
 * #686 旧 HTTP 传输层清理：移除 setFallbackTransport 依赖，存储清理助手从已删除的
 * lib/http.ts 迁入本模块，行为保持不变）。
 *
 * 可变状态/代次台账在 ./state；本模块负责会话切换副作用（清遗留 localStorage 会话）
 * 以及账号本地状态（localStorage/sessionStorage/核心 IndexedDB）清理。
 */
import { clearBrowserSecretCache } from "../../shell/platform/web-platform";
import type { CoreHandle } from "../../shell/core-contract";
import {
  advanceSessionGeneration,
  clearSessionCore,
  session,
  setSessionCore,
} from "./state";

const KEY_BASE = "wxlike-server";
const KEY_TOKEN = "wxlike-web-token";
const KEY_USER = "wxlike-web-user";

/** 旧 Web 会话键（#294 切换账号时必须清掉，否则新账号读到旧 token/user）。 */
const LEGACY_SESSION_KEYS: readonly string[] = [KEY_TOKEN, KEY_USER, KEY_BASE];

/** 账号级本地缓存前缀（设备指纹、缓存、草稿等）；切换账号时整前缀清除。 */
const ACCOUNT_LOCAL_PREFIXES = ["wxlike.", "wxlike-web-", "wxlike-server"] as const;

/**
 * 会话切换/账号切换/退出时必须调用的清理：把旧用户留下的 bearer、base 与身份
 * 一次性抹掉。返回实际删掉的键名；无 localStorage（jsdom 之外）返回空数组。
 */
function clearLegacySession(): string[] {
  if (typeof localStorage === "undefined") return [];
  const removed: string[] = [];
  for (const key of LEGACY_SESSION_KEYS) {
    if (localStorage.getItem(key) !== null) removed.push(key);
    localStorage.removeItem(key);
  }
  return removed;
}

/** 同步清 localStorage 的账号键（wxlike.* / wxlike-web-* / wxlike-server），返回被删键。 */
function clearAccountLocalStorage(): string[] {
  if (typeof localStorage === "undefined") return [];
  const removed: string[] = [];
  for (let i = localStorage.length - 1; i >= 0; i -= 1) {
    const key = localStorage.key(i);
    if (!key) continue;
    if (!ACCOUNT_LOCAL_PREFIXES.some((prefix) => key.startsWith(prefix))) continue;
    removed.push(key);
    localStorage.removeItem(key);
  }
  return removed;
}

/** 装上 Rust 核心会话。#686 起不再向旧 HTTP 层注册 fallback transport。返回装好后的代次。 */
export function installCoreSession(core: CoreHandle): number {
  setSessionCore(core);
  return session.generation;
}

/** 卸载（宿主没了/测试收尾）：清空核心句柄；不回落旧 HTTP。 */
export function uninstallCoreSession(): void {
  clearSessionCore();
}

/**
 * 服务器切换 / 账号切换 / 退出登录时必须走这里。三件事一次做完，返回值让断言有得比：
 *
 * * `generation += 1`：旧代次在途请求落地时**一律丢弃**（`staleError`）；
 * * `pending` 台账清空、`dropped` 计数增加；
 * * `clearLegacySession()` 抹掉 localStorage 里残留的 bearer/base/身份，返回实际删掉的键名。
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
