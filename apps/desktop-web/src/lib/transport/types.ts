/**
 * 传输层共享类型（B3 从 core-transport.ts 拆出，issue #527）。
 */
import type { Json } from "../http";

/** 路径段参数与 query（由 matchRoute 解析）。 */
export interface Match {
  params: Record<string, string>;
  query: URLSearchParams;
}

/** 一条已迁移域的遗留 HTTP 路由：URL 模板 → 核心 action → 参数/响应投影。 */
export interface WalletRoute {
  method: "GET" | "POST" | "DELETE" | "PUT" | "PATCH";
  /** 路径模板，`:x` 为段参数；不含 query。 */
  pattern: string;
  action: string;
  /** 从 HTTP 形状拼 action params。缺字段就少传，由桥如实报错——这里不兜默认值。 */
  toParams(match: Match, body: Json): Json;
  /** 桥的返回形状 → 调用方本来就在解析的形状。 */
  project?(data: unknown): unknown;
}
