/**
 * 第八轮 W1 组合根：把各域 `actions.ts` 暴露的全局 dispatcher 注入点接到当前 CoreHandle。
 *
 * 仅组合根 `app.tsx` 调用本模块；`shell/store.tsx`、`core-contract.ts` 等不依赖它，
 * 避免把 `features/**` 拉进 `src/shell` 单测的模块图。
 *
 * 注入形态（以各域 actions.ts 实际导出为准）：
 * - commerce / content / search：`setXDispatcher(d: Pick<CoreHandle,"dispatch"> | null)`，
 *   直接注入 `core`（CoreHandle 结构上满足该 Pick）。
 * - discover：`setDiscoverDispatcher(d: DiscoverDispatcher | null)`，其派发函数签名是
 *   `(actionId, params, options) => Promise<ActionResponse>`，需用 `coreDispatcher(core)` 适配。
 * - calls / mini / chat：**没有全局 setter**；其页面/客户端经 shell `useCoreAction()`
 *   （React context）自取 dispatch，因此不在本文件注入，也不伪造 setter。
 *
 * 每个域独立 try/catch：单域注入失败不影响其它域，结果原样返回，由组合根 console.error
 * + error toast 真实记录，绝不静默。
 */

import type { CoreHandle } from "./core-contract";
import { setCommerceDispatcher } from "../features/commerce/actions";
import { setContentDispatcher } from "../features/content/actions";
import { setSearchDispatcher } from "../features/search/actions";
import { setDiscoverDispatcher, coreDispatcher } from "../features/discover/actions";

export interface DomainInjectionError {
  domain: string;
  message: string;
}

export interface DomainInjectionResult {
  /** 成功完成注入的域 id（与下面 errors 互斥）。 */
  injected: string[];
  errors: DomainInjectionError[];
}

/**
 * 用当前核心句柄重注全部“setXDispatcher 式”域。core 就绪、core 身份切换或断线重连
 * （connectionEpoch 变化）后都应重新调用；setter 只是保存函数引用，重复注入幂等。
 */
export function injectDomainDispatchers(core: CoreHandle): DomainInjectionResult {
  const injected: string[] = [];
  const errors: DomainInjectionError[] = [];

  const run = (domain: string, inject: () => void): void => {
    try {
      inject();
      injected.push(domain);
    } catch (error) {
      errors.push({
        domain,
        message: error instanceof Error ? error.message : String(error),
      });
    }
  };

  run("commerce", () => setCommerceDispatcher(core));
  run("content", () => setContentDispatcher(core));
  run("search", () => setSearchDispatcher(core));
  run("discover", () => setDiscoverDispatcher(coreDispatcher(core)));

  return { injected, errors };
}

/** 卸载/测试收尾：把全局 dispatcher 复位为 null，避免跨核心/跨用例残留。 */
export function clearDomainDispatchers(): void {
  setCommerceDispatcher(null);
  setContentDispatcher(null);
  setSearchDispatcher(null);
  setDiscoverDispatcher(null);
}
