/** 发现域 + 小程序域路由表。B3 从 core-transport.ts 拆出（issue #527）。 */
import { ACTIONS } from "../../shell/core-contract";
import type { WalletRoute } from "./types";
import { asRecord, needArray } from "./projection";

/**
 * 发现域 action 别名（名单只留一处）。服务目录控制面（目录/报价/下单/查单/
 * 列举/退款）；识图/翻译（multipart + 外部 AI）显式阻塞，不在这张表里。
 */
const DISCOVER_ACTIONS = {
  services: ACTIONS.discoverServices,
  quote: ACTIONS.discoverQuote,
  orderCreate: ACTIONS.discoverOrderCreate,
  orderGet: ACTIONS.discoverOrderGet,
  orders: ACTIONS.discoverOrders,
  orderRefund: ACTIONS.discoverOrderRefund,
} as const;

// ---------------------------------------------------------------------------
// 发现路由表：服务目录控制面（目录/报价/下单/查单/列举/退款）。
//
// 前端旧路径 /api/services、/api/quotes、/api/orders* 经此映射到 discover.*
// action，桥打到 G07 服务目录服务端。服务端已把内部模型投影成前端契约形状
// （ServiceEntry/Quote/ServiceOrder），这里只做信封拆包：services 与 orders 的
// {items}→裸数组。识图/翻译（/api/vision）无核心提供者，归 BLOCKED 显式阻塞。
// ---------------------------------------------------------------------------


export const DISCOVER_ROUTES: readonly WalletRoute[] = [
  {
    method: "GET",
    pattern: "/api/services",
    action: DISCOVER_ACTIONS.services,
    toParams: () => ({}),
    project: (data) => needArray(asRecord(data, "services"), "items"),
  },
  {
    method: "GET",
    pattern: "/api/quotes",
    action: DISCOVER_ACTIONS.quote,
    toParams: ({ query }) => ({ service_id: query.get("service_id") }),
    // 服务端已投影成 {quote_id, service_id, price_minor, currency, expires_at}。
  },
  {
    method: "POST",
    pattern: "/api/orders",
    action: DISCOVER_ACTIONS.orderCreate,
    toParams: (_m, body) => ({ service_id: body.service_id, quote_id: body.quote_id }),
    // 服务端已投影成 ServiceOrder。
  },
  {
    method: "GET",
    pattern: "/api/orders/:id",
    action: DISCOVER_ACTIONS.orderGet,
    toParams: (m) => ({ order_id: m.params.id }),
  },
  {
    method: "GET",
    pattern: "/api/orders",
    action: DISCOVER_ACTIONS.orders,
    toParams: () => ({}),
    project: (data) => needArray(asRecord(data, "orders"), "items"),
  },
  {
    method: "POST",
    pattern: "/api/orders/:id/refund",
    action: DISCOVER_ACTIONS.orderRefund,
    toParams: (m) => ({ order_id: m.params.id }),
  },
];

export function discoverRouteCensus(): string[] {
  return DISCOVER_ROUTES.map((route) => `${route.method} ${route.pattern} -> ${route.action}`);
}

/**
 * 小程序域 action 别名（名单只留一处）。目录/授权/卸载控制面；install 与
 * 包体下载（二进制 + sha256 校验）显式阻塞，不在这张表里。
 */
const MINI_ACTIONS = {
  list: ACTIONS.miniList,
  releases: ACTIONS.miniReleases,
  grants: ACTIONS.miniGrants,
  grant: ACTIONS.miniGrant,
  revoke: ACTIONS.miniRevoke,
  uninstall: ACTIONS.miniUninstall,
} as const;

// ---------------------------------------------------------------------------
// 小程序路由表：目录/授权/卸载控制面。
//
// 前端旧路径 /api/miniapps*、/api/mini-grants*、/api/mini-installs/{id} 经此
// 映射到 mini.* action，桥打到 G08 服务端。list/releases/grants 的 {items}
// 信封投影成裸数组。install（POST /api/mini-installs）与包体下载（二进制 +
// sha256 校验）无核心提供者，归 BLOCKED 显式阻塞。
// ---------------------------------------------------------------------------


export const MINI_ROUTES: readonly WalletRoute[] = [
  {
    method: "GET",
    pattern: "/api/miniapps",
    action: MINI_ACTIONS.list,
    toParams: () => ({}),
    project: (data) => needArray(asRecord(data, "miniapps"), "items"),
  },
  {
    method: "GET",
    pattern: "/api/miniapps/:id/releases",
    action: MINI_ACTIONS.releases,
    toParams: (m) => ({ app_id: m.params.id }),
    project: (data) => needArray(asRecord(data, "releases"), "items"),
  },
  {
    method: "GET",
    pattern: "/api/mini-grants",
    action: MINI_ACTIONS.grants,
    toParams: ({ query }) => {
      const appId = query.get("app_id");
      return appId !== null ? { app_id: appId } : {};
    },
    project: (data) => needArray(asRecord(data, "grants"), "items"),
  },
  {
    method: "POST",
    pattern: "/api/mini-grants",
    action: MINI_ACTIONS.grant,
    toParams: (_m, body) => ({ app_id: body.app_id, scopes: body.scopes }),
  },
  {
    method: "DELETE",
    pattern: "/api/mini-grants/:id",
    action: MINI_ACTIONS.revoke,
    toParams: (m) => ({ app_id: m.params.id }),
  },
  {
    method: "DELETE",
    pattern: "/api/mini-installs/:id",
    action: MINI_ACTIONS.uninstall,
    toParams: (m) => ({ app_id: m.params.id }),
  },
];

export function miniRouteCensus(): string[] {
  return MINI_ROUTES.map((route) => `${route.method} ${route.pattern} -> ${route.action}`);
}
