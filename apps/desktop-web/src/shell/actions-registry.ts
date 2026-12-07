/**
 * 第八轮 W1：各领域 action id 的 shell 侧汇总登记。
 *
 * 背景：`shell/core-contract.ts` 的 `ACTIONS` 是早期扁平 camelCase 表（旧 key 必须保持
 * 不动，已有测试/页面依赖）。第七轮起各领域代理在 `features/<域>/actions.ts` 各自维护
 * 唯一 id 常量（calls/commerce/mini/discover/content/search/chat），数量大且命名空间不同，
 * 手抄进 `ACTIONS` 会漂移、还可能与旧 key 语义重复。因此按契约第七节允许的兜底方案：
 *
 * 1. 本文件按域汇总各 `*_ACTIONS` 常量（运行时 `Object.keys` 计数，不手抄条数）；
 * 2. `REGISTERED_ACTIONS` 先 `...ACTIONS` 展开旧表（key 原样保留、不覆盖），再以
 *    `<domain>.<constKey>` 命名空间展开各域常量，避免跨域同名 key 冲突；
 * 3. 组合根 `main.tsx` 以 side-effect import 本文件完成登记；需要按域取表时用
 *    `domainActions(domain)` / `DOMAIN_ACTION_REGISTRY`。
 *
 * 注意：本文件只做“登记/汇总”，不改变任何 action id 字符串，也不向 `core-contract.ts`
 * 的 `ACTIONS` 增删 key。identity 域只有后端 action（已在旧 `ACTIONS` 中），无前端页面，
 * 故不在 `DOMAIN_ACTION_REGISTRY` 内。
 */

import { ACTIONS } from "./core-contract";
import { CALL_ACTIONS } from "../features/calls/actions";
import { COMMERCE_ACTIONS } from "../features/commerce/actions";
import { MINI_ACTIONS } from "../features/mini/actions";
import { DISCOVER_ACTIONS } from "../features/discover/actions";
import { CONTENT_ACTIONS, FAVORITES_ACTIONS } from "../features/content/actions";
import { SEARCH_ACTIONS } from "../features/search/actions";
import { CHAT_ACTIONS } from "../features/chat/actions";

/** 各域 actions.ts 导出的 id 常量表（值即桥 action id 字符串）。 */
export const DOMAIN_ACTION_REGISTRY = {
  calls: CALL_ACTIONS,
  commerce: COMMERCE_ACTIONS,
  mini: MINI_ACTIONS,
  discover: DISCOVER_ACTIONS,
  // content 域 = 46 内容动作 + 25 收藏动作（同一 actions.ts 内两个常量）。
  content: { ...CONTENT_ACTIONS, ...FAVORITES_ACTIONS },
  search: SEARCH_ACTIONS,
  chat: CHAT_ACTIONS,
} as const;

export type DomainActionName = keyof typeof DOMAIN_ACTION_REGISTRY;

function countActionEntries(map: Readonly<Record<string, string>>): number {
  return Object.keys(map).length;
}

/** 按域真实登记条数（运行时从常量计算，避免手抄漂移）。 */
export const DOMAIN_ACTION_COUNTS: Record<DomainActionName, number> = {
  calls: countActionEntries(CALL_ACTIONS),
  commerce: countActionEntries(COMMERCE_ACTIONS),
  mini: countActionEntries(MINI_ACTIONS),
  discover: countActionEntries(DISCOVER_ACTIONS),
  content: countActionEntries({ ...CONTENT_ACTIONS, ...FAVORITES_ACTIONS }),
  search: countActionEntries(SEARCH_ACTIONS),
  chat: countActionEntries(CHAT_ACTIONS),
};

/**
 * 合并登记表：先展开 shell 旧 `ACTIONS`（camelCase key 原样保留，不改名/不覆盖），
 * 再以 `<domain>.<constKey>` 命名空间展开各域常量。值为真实 action id 字符串。
 */
export const REGISTERED_ACTIONS: Readonly<Record<string, string>> = Object.freeze({
  ...ACTIONS,
  ...Object.fromEntries(
    (Object.entries(DOMAIN_ACTION_REGISTRY) as Array<[DomainActionName, Readonly<Record<string, string>>]>).flatMap(
      ([domain, map]) => Object.entries(map).map(([key, id]) => [`${domain}.${key}`, id]),
    ),
  ),
});

/** 全部 action id 字符串（旧 ACTIONS 值 + 各域常量值），去重后冻结。 */
export const REGISTERED_ACTION_IDS: readonly string[] = Object.freeze(
  Array.from(new Set(Object.values(REGISTERED_ACTIONS))),
);

/** 按域取原始 id 常量（组合根/测试/文档使用）。 */
export function domainActions(domain: DomainActionName): Readonly<Record<string, string>> {
  return DOMAIN_ACTION_REGISTRY[domain];
}
