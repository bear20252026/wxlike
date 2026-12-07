/**
 * G05-05 统一搜索 action 面（search.*）—— 桌面端唯一 action id 出处。
 *
 * 契约：contracts/domains/search/contract.json（search-v1）。
 * 桥侧碎片：ui/src-tauri/src/core_bridge/domains/content.inc 的 g05_search_router。
 *
 * 跨实体检索：人 / 群 / 消息 / 内容（朋友圈·文章·视频·状态）/ 收藏，由服务端
 * wxlike-search 的 SearchService 多 Provider 归并；**先授权后投影**，搜不到无权限内容。
 * 热搜无真实热度源时服务端返回 not_implemented，UI 显示真实原因，绝不伪造榜单。
 *
 * 注册：W1 登记 SEARCH_ACTIONS 到 shell ACTIONS；R1 注册 search 路由臂与
 * IMPLEMENTED_ACTIONS；服务端 search_mount 挂载 wxlike-search（待注册）。
 */

import { newRequest, type ActionResponse, type CoreHandle } from "../../shell/core-contract";

export const SEARCH_ACTIONS = {
  /** 旧消息检索兼容 id（根 search.inc 已实现，g05 路由也覆盖）。 */
  query: "search.query",
  /** 统一跨实体授权检索（search-v1）。 */
  content: "search.content",
  /** 热搜（无真实热度源 → not_implemented，不伪造）。 */
  trends: "search.trends",
} as const;

export type SearchActionId = string;

export class SearchActionError extends Error {
  constructor(
    readonly code: string,
    message: string,
    readonly retryable: boolean,
    readonly requestId: string,
  ) {
    super(message);
    this.name = "SearchActionError";
  }
}

export type SearchDispatcher = Pick<CoreHandle, "dispatch">;

let dispatcher: SearchDispatcher | null = null;

/** W1/shell 注入 CoreHandle；未注入时如实报 NOT_IMPLEMENTED。 */
export function setSearchDispatcher(d: SearchDispatcher | null): void {
  dispatcher = d;
}

export function getSearchDispatcher(): SearchDispatcher | null {
  return dispatcher;
}

export async function searchCall<T>(
  action: SearchActionId,
  params: Record<string, unknown>,
  idempotencyKey?: string,
): Promise<T> {
  const d = dispatcher;
  if (!d) {
    throw new SearchActionError(
      "NOT_IMPLEMENTED",
      "统一搜索桥尚未注册（待 R1 注册 search 路由臂、W1 登记 ACTIONS 并注入 dispatcher），当前无法经 core_dispatch 调用 search.*",
      false,
      "local",
    );
  }
  const response: ActionResponse<T> = await d.dispatch<T>(newRequest(action, params, idempotencyKey));
  if (!response.ok) {
    throw new SearchActionError(
      response.error.code,
      response.error.message,
      response.error.retryable,
      response.error.request_id,
    );
  }
  return response.data;
}

export function searchErrorText(err: unknown): string {
  if (err instanceof SearchActionError) {
    if (err.code === "NOT_IMPLEMENTED") return err.message;
    return `${err.code}：${err.message}`;
  }
  return err instanceof Error ? err.message : String(err);
}

/** 统一搜索命中（服务端先授权后投影的宽松形状）。 */
export interface SearchHit {
  kind: string;
  id: string;
  title?: string;
  snippet?: string;
  author_id?: string;
  created_at?: number;
  [key: string]: unknown;
}

export interface SearchContentResult {
  items: SearchHit[];
  next_cursor?: string;
  has_more?: boolean;
  /** 被授权过滤掉的候选数（仅服务端愿意回传时展示，不用于推断越权内容）。 */
  filtered_count?: number;
}

/** 热搜响应：available=false 时必须展示 reason，不得渲染假榜单。 */
export interface TrendsResult {
  available: boolean;
  not_implemented?: boolean;
  reason?: string;
  terms?: Array<{ term: string; score?: number; doc_count?: number; distinct_authors?: number }>;
  window_ms?: number;
}

/** 统一搜索：scopes 为空 = 全部已注册实体；不认识的 scope 服务端报错而非静默全量。 */
export async function searchContent(
  query: string,
  scopes: string[],
  cursor?: string,
  limit = 20,
): Promise<SearchContentResult> {
  return searchCall<SearchContentResult>(SEARCH_ACTIONS.content, {
    q: query,
    scopes,
    cursor,
    limit,
  });
}

/** 热搜：无真实源时服务端回 not_implemented / available=false。 */
export async function fetchTrends(limit = 10): Promise<TrendsResult> {
  return searchCall<TrendsResult>(SEARCH_ACTIONS.trends, { limit });
}
