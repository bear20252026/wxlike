/**
 * G07 发现域桌面动作表（唯一 action id 来源）。
 *
 * 面板（ScanPanel / VisionPanel / NearbyPanel / ServiceHubPanel /
 * ContactCardPanel）只通过 `core_dispatch` 走这里列出的
 * `qr.*` / `ocr.*` / `translate.*` / `location.*` / `services.*` /
 * `discover.*` / `card.*` action，不新增 raw IPC（不直接 invoke/fetch）。
 * action id 与 `contracts/domains/discovery/actions.yaml`、
 * `contracts/domains/services/actions.yaml` 及
 * `integration-requests/G07/G07-0{1..9}.yaml` 对齐。
 *
 * 注册状态（待 R1/W1，本代理无权改 shell 与 dispatch.inc）：
 * - 桥碎片：`ui/src-tauri/src/core_bridge/domains/discover.inc`（G07 新建，
 *   尚未被 core_bridge.rs include、尚未在 dispatch.inc::route_for 挂前缀臂）。
 * - 前端注入：shell 尚未调用 {@link setDiscoverDispatcher}；未注入时
 *   {@link discoverCall} 本地抛 NOT_IMPLEMENTED，面板显示“待注册”，绝不伪造成功。
 * - 跨命名空间借用：购物/游戏/应用的“运行时启动”借用 G08 `mini.*`
 *   （mini.catalog.search / mini.host.launch），已在本文件 APP_ROUTES 登记；
 *   按契约跨命名空间借用须在 G08 注册清单同步登记，G07 不重复实现小程序运行时。
 *
 * 诚实口径：桥/服务端未接供应商时回 NOT_IMPLEMENTED / DEPENDENCY_UNAVAILABLE /
 * 501 / 503，面板原样展示真实原因，不渲染假报价、假票、假 POI、假名片。
 */

import {
  newRequest,
  type ActionResponse,
  type CoreHandle,
  type DomainError,
} from "../../shell/core-contract";

/** 与 shell `useCoreAction()` 返回值同构的派发函数（内部构造 ActionRequest）。 */
export type DiscoverDispatcher = <T = unknown>(
  actionId: string,
  params: unknown,
  options?: { idempotencyKey?: string; silent?: boolean },
) => Promise<ActionResponse<T>>;

/** 把底层 CoreHandle 适配成 DiscoverDispatcher（仍走 core_dispatch，不新增 IPC）。 */
export function coreDispatcher(core: CoreHandle): DiscoverDispatcher {
  return (actionId, params, options) =>
    core.dispatch(newRequest(actionId, params, options?.idempotencyKey));
}

export const DISCOVER_ACTIONS = Object.freeze({
  // G07-01 二维码解码与安全深链
  qrScanDecode: "qr.scan.decode",
  qrConfirmExternal: "qr.scan.confirm_external",
  qrApprovePayment: "qr.scan.approve_payment",
  qrRender: "qr.render",

  // G07-02 识物 / OCR / 语音
  ocrIdentify: "ocr.vision.identify",
  ocrText: "ocr.vision.ocr",
  ocrTranscribe: "ocr.speech.transcribe",
  ocrConsentGrant: "ocr.vision.consent.grant",
  ocrConsentRevoke: "ocr.vision.consent.revoke",
  ocrDataDelete: "ocr.vision.data.delete",

  // G07-02 翻译
  translateText: "translate.text",
  translateConsentGrant: "translate.consent.grant",
  translateConsentRevoke: "translate.consent.revoke",
  translateDataDelete: "translate.data.delete",

  // G07-03 位置 / 附近 / 摇一摇
  geoOptIn: "location.geo.opt_in",
  geoPublish: "location.geo.publish",
  geoRevoke: "location.geo.revoke",
  geoNearby: "location.geo.nearby",
  geoBlock: "location.geo.block",
  geoReport: "location.geo.report",
  matchStart: "location.match.start",
  matchJoin: "location.match.join",
  matchConfirm: "location.match.confirm",
  matchCancel: "location.match.cancel",

  // G07-08 POI / 导航 / 实时位置共享
  poiSearch: "location.poi.search",
  navigate: "location.navigate",
  shareStart: "location.share.start",
  shareJoin: "location.share.join",
  shareUpdate: "location.share.update",
  shareLatest: "location.share.latest",
  shareLeave: "location.share.leave",
  shareStop: "location.share.stop",

  // G07-04 服务目录 / 报价 / 统一订单
  catalogList: "services.catalog.list",
  catalogGet: "services.catalog.get",
  quoteCreate: "services.quote.create",
  quoteGet: "services.quote.get",
  orderCreate: "services.order.create",
  orderList: "services.order.list",
  orderGet: "services.order.get",
  orderFulfill: "services.order.fulfill",
  orderCancel: "services.order.cancel",
  orderRefund: "services.order.refund",
  orderQuery: "services.order.query",

  // G07-05 缴费 / 公益
  utilitiesBillLookup: "services.utilities.bill_lookup",
  utilitiesPayBill: "services.utilities.pay_bill",
  utilitiesDonate: "services.utilities.donate",

  // G07-06 出行 / 酒店 / 电影 / 医疗
  reservationSearch: "services.reservations.search",
  reservationHold: "services.reservations.hold",
  reservationConfirm: "services.reservations.confirm",
  reservationProfileSeal: "services.reservations.profile.seal",
  reservationProfileOpen: "services.reservations.profile.open",
  reservationProfileDelete: "services.reservations.profile.delete",
  reservationCancel: "services.reservations.cancel",

  // G07-07 购物 / 游戏
  retailSearch: "services.retail.search",
  retailCartAdd: "services.retail.cart.add",
  retailCartRemove: "services.retail.cart.remove",
  retailCheckout: "services.retail.checkout",
  gamesList: "services.games.list",
  gamesPurchase: "services.games.purchase",
  gamesLaunch: "services.games.launch",
  gamesSaveWrite: "services.games.save.write",
  gamesSaveRead: "services.games.save.read",
  gamesSaveDelete: "services.games.save.delete",
  gamesExternalLink: "services.games.external_link",

  // discover.* 旧控制面（顶层 discover.inc 已注册，保留兼容）
  discoverServices: "discover.services",
  discoverQuote: "discover.quote",
  discoverOrderCreate: "discover.order_create",
  discoverOrderGet: "discover.order_get",
  discoverOrders: "discover.orders",
  discoverOrderRefund: "discover.order_refund",

  // G07-09 个人名片二维码
  cardCreate: "card.create",
  cardRender: "card.render",
  cardResolve: "card.resolve",
  cardRotate: "card.rotate",
  cardRevokeAll: "card.revoke_all",
  cardRequestFriend: "card.request_friend",
  cardSave: "card.save",
  cardShare: "card.share",
} as const);

export type DiscoverActionId =
  (typeof DISCOVER_ACTIONS)[keyof typeof DISCOVER_ACTIONS];

/** 桥返回的领域错误；code 取 core ErrorCode。 */
export class DiscoverActionError extends Error {
  readonly code: string;
  readonly requestId: string;
  readonly retryable: boolean;

  constructor(code: string, message: string, requestId = "local", retryable = false) {
    super(message);
    this.name = "DiscoverActionError";
    this.code = code;
    this.requestId = requestId;
    this.retryable = retryable;
  }
}

let discoverDispatcher: DiscoverDispatcher | null = null;

/**
 * 注入 core_dispatch 派发函数。shell/store 或 W1 注册完成后调用
 * `setDiscoverDispatcher(coreDispatcher(core))`；测试可注入替身。
 * 本代理无权改 shell/**，故注入点先在此暴露。
 */
export function setDiscoverDispatcher(d: DiscoverDispatcher | null): void {
  discoverDispatcher = d;
}

/** 统一 core_dispatch 出口：把 `{ok:false}` 折成 DiscoverActionError，成功返回 data。 */
export async function discoverCall<T>(
  action: DiscoverActionId | string,
  params: unknown,
  options?: { idempotencyKey?: string },
): Promise<T> {
  if (!discoverDispatcher) {
    throw new DiscoverActionError(
      "NOT_IMPLEMENTED",
      "discover.* 核心桥尚未注册（待 R1 注册 domains/discover.inc 路由臂、W1 登记 " +
        "ACTIONS 并注入 dispatcher），当前无法经 core_dispatch 调用 G07 动作面",
      "local",
      false,
    );
  }
  const response: ActionResponse<T> = await discoverDispatcher<T>(
    action,
    params,
    { idempotencyKey: options?.idempotencyKey },
  );
  if (!response.ok) {
    const error: DomainError = response.error;
    throw new DiscoverActionError(
      error.code,
      error.message,
      error.request_id,
      error.retryable,
    );
  }
  return response.data;
}

/** 上游未开通/未注册：NOT_IMPLEMENTED、依赖不可用、离线、未认证或旧 HTTP 404/501/503。 */
export function isDiscoverUpstreamMissing(err: unknown): boolean {
  if (err instanceof DiscoverActionError) {
    return (
      err.code === "NOT_IMPLEMENTED" ||
      err.code === "DEPENDENCY_UNAVAILABLE" ||
      err.code === "OFFLINE" ||
      err.code === "UNAUTHENTICATED"
    );
  }
  const status = (err as { status?: number } | null)?.status;
  return status === 404 || status === 501 || status === 503;
}

/** 把 DiscoverActionError / 普通异常转成用户可见中文原因（不泄露内部细节）。 */
export function discoverErrorText(err: unknown): string {
  if (err instanceof DiscoverActionError) {
    if (err.code === "NOT_IMPLEMENTED") return err.message;
    if (err.code === "DEPENDENCY_UNAVAILABLE") {
      return `供应商暂不可用：${err.message}（未接入真实供应商，不会伪造结果）`;
    }
    if (err.code === "REQUIRES_CONFIRMATION") {
      return `需要二次确认：${err.message}`;
    }
    return `${err.code}：${err.message}`;
  }
  return err instanceof Error ? err.message : String(err);
}

// ---------------------------------------------------------------------------
// 购物 / 游戏 / 应用路由表（G07-07）
// ---------------------------------------------------------------------------

export type AppRouteKind = "mini" | "service" | "external";

export interface AppRouteTarget {
  key: string;
  label: string;
  kind: AppRouteKind;
  /** service 类：走 services.* 动作；mini 类：借用 G08 mini.* 动作。 */
  action?: DiscoverActionId | string;
  /** external 类：经白名单校验的 https 深链（桥侧仍会二次校验）。 */
  url?: string;
  /** 前端前置权限提示；最终鉴权以桥/服务端为准，前端不做安全边界。 */
  permission?: string;
  /** 缺失运行时/供应商时的诚实说明。 */
  hint: string;
}

/**
 * 固定入口路由表：只登记真实存在的动作/深链，不写死假商品/假游戏。
 * 游戏与小程序运行时由 G08 签名分发承接，G07 不重复实现运行时。
 */
export const APP_ROUTES: readonly AppRouteTarget[] = Object.freeze([
  {
    key: "games",
    label: "游戏中心",
    kind: "mini",
    action: "mini.catalog.search",
    permission: "mini.runtime",
    hint: "游戏运行时由 G08 小程序签名分发承接；未安装运行时时跳转 G08 mini 动作，不重复实现。",
  },
  {
    key: "shopping",
    label: "购物商城",
    kind: "service",
    action: DISCOVER_ACTIONS.retailSearch,
    permission: "service.catalog",
    hint: "零售购物车/实价复核/结算走 services.retail.*，支付经 G06；未接供应商时如实报错。",
  },
  {
    key: "travel",
    label: "出行打车",
    kind: "service",
    action: DISCOVER_ACTIONS.reservationSearch,
    permission: "provider.travel",
    hint: "出行预订走 services.reservations.*（供应商预占+确认），未接供应商不放假票。",
  },
  {
    key: "hotel",
    label: "酒店预订",
    kind: "service",
    action: DISCOVER_ACTIONS.reservationSearch,
    permission: "provider.hotel",
    hint: "酒店预订走 services.reservations.*，未接供应商时如实报错。",
  },
  {
    key: "movie",
    label: "电影演出",
    kind: "service",
    action: DISCOVER_ACTIONS.reservationSearch,
    permission: "provider.movie",
    hint: "电影演出走 services.reservations.*，未接供应商不放假票。",
  },
  {
    key: "medical",
    label: "医疗挂号",
    kind: "service",
    action: DISCOVER_ACTIONS.reservationSearch,
    permission: "provider.medical",
    hint: "医疗预约走 services.reservations.*，敏感资料加密+审计，未接医疗机构不放假号源。",
  },
  {
    key: "utilities",
    label: "生活缴费",
    kind: "service",
    action: DISCOVER_ACTIONS.utilitiesBillLookup,
    permission: "provider.utilities",
    hint: "缴费账单 HMAC 验签+金额绑定，未接供应商不放假账单。",
  },
  {
    key: "donation",
    label: "公益捐赠",
    kind: "service",
    action: DISCOVER_ACTIONS.utilitiesDonate,
    permission: "provider.donation",
    hint: "公益捐赠校验授权机构与收款方一致，未接供应商不放假受理。",
  },
]);

export interface RouteResolution {
  ok: boolean;
  /** 可派发的 action（mini 借用或 services.*）。 */
  action?: string;
  params?: Record<string, unknown>;
  /** external 类校验通过后的深链。 */
  url?: string;
  /** 失败时的稳定错误码与中文原因。 */
  code?: "MINI_RUNTIME_MISSING" | "EXTERNAL_BLOCKED" | "PERMISSION_MISSING";
  reason?: string;
}

/**
 * 外链白名单校验（前端前置，桥侧 qr.scan.confirm_external 会再校验一次）。
 * 仅允许 https 且主机命中白名单（支持 *.example.com 通配）；拒绝 javascript:/http:。
 */
export function checkExternalDeepLink(
  rawUrl: string,
  allowlist: readonly string[],
): { ok: true; url: string } | { ok: false; reason: string } {
  let url: URL;
  try {
    url = new URL(rawUrl);
  } catch {
    return { ok: false, reason: "链接无法解析" };
  }
  if (url.protocol !== "https:") {
    return { ok: false, reason: "仅允许 https 安全深链" };
  }
  const host = url.hostname.toLowerCase();
  const hit = allowlist.some((pattern) => {
    const p = pattern.toLowerCase().trim();
    if (!p) return false;
    if (p.startsWith("*.")) {
      const suffix = p.slice(1); // ".example.com"
      return host.endsWith(suffix);
    }
    return host === p;
  });
  if (!hit) return { ok: false, reason: "域名不在安全白名单内，已阻止跳转" };
  return { ok: true, url: url.toString() };
}

/**
 * 路由解析：
 * - mini 类：运行时未就绪 → MINI_RUNTIME_MISSING（指向 G08 mini.*，不重复实现）；
 *   就绪 → 返回 mini.host.launch 派发参数（最终由 G08 验签/授权）。
 * - external 类：白名单校验，失败 EXTERNAL_BLOCKED。
 * - service 类：返回 services.* action，由面板经 discoverCall 派发；
 *   前端权限前置仅提示，最终鉴权在桥/服务端。
 */
export function resolveAppRoute(
  target: AppRouteTarget,
  opts: { miniRuntimeReady: boolean; externalAllowlist?: readonly string[]; permissionGranted?: boolean },
): RouteResolution {
  if (target.kind === "mini") {
    if (!opts.miniRuntimeReady) {
      return {
        ok: false,
        code: "MINI_RUNTIME_MISSING",
        reason:
          "小程序运行时（G08）尚未就绪：已指向 G08 mini.* 动作，G07 不重复实现运行时；" +
          "待 G08 注册 mini.host.launch 并完成验签授权后可启动。",
      };
    }
    return {
      ok: true,
      action: "mini.host.launch",
      params: { app_id: target.key, source: "discover" },
    };
  }
  if (target.kind === "external") {
    const checked = checkExternalDeepLink(target.url ?? "", opts.externalAllowlist ?? []);
    if (!checked.ok) return { ok: false, code: "EXTERNAL_BLOCKED", reason: checked.reason };
    return { ok: true, url: checked.url };
  }
  if (target.permission && opts.permissionGranted === false) {
    return {
      ok: false,
      code: "PERMISSION_MISSING",
      reason: `缺少前置能力 ${target.permission}；最终权限以桥/服务端鉴权为准。`,
    };
  }
  return { ok: true, action: target.action, params: { route_key: target.key } };
}
