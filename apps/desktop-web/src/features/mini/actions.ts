/**
 * G08 小程序域桌面动作表（唯一 action id 来源）。
 *
 * 面板（MiniAppsPage / GrantsDialog）只通过 `core_dispatch` 走这里列出的
 * `mini.*` action，不新增 raw IPC（不直接 invoke/fetch）。action id 与
 * `contracts/domains/miniapps/*.json` 及 `integration-requests/G08/` 对齐：
 *
 * - 已在桌面桥注册（旧服务端代理控制面，见 ui/src-tauri/src/core_bridge/mini.inc）：
 *   mini.grants / mini.grant / mini.revoke / mini.uninstall。
 * - G08 本地域，待 R1 在 `core_bridge/dispatch.inc` 注册（见
 *   `ui/src-tauri/src/core_bridge/domains/mini.inc` 注册提案）：
 *   mini.catalog.* / mini.host.* / mini.release.*。
 *
 * 桥未注册时 core.dispatch 如实回 NOT_IMPLEMENTED/未知 action，面板显示明确
 * 的“待注册/未接入”状态，绝不伪造成功。
 */

import {
  newRequest,
  type ActionResponse,
  type CoreHandle,
  type DomainError,
} from "../../shell/core-contract";

/**
 * 与 shell `useCoreAction()` 返回值同构的派发函数：内部构造 ActionRequest
 * 并返回 ActionResponse。CoreHandle 可经 {@link coreDispatcher} 适配成该形状。
 */
export type MiniDispatcher = <T = unknown>(
  actionId: string,
  params: unknown,
  options?: { idempotencyKey?: string; silent?: boolean },
) => Promise<ActionResponse<T>>;

/** 把底层 CoreHandle 适配成 MiniDispatcher（仍走 core_dispatch，不新增 IPC）。 */
export function coreDispatcher(core: CoreHandle): MiniDispatcher {
  return (actionId, params, options) =>
    core.dispatch(newRequest(actionId, params, options?.idempotencyKey));
}
import type {
  MiniCatalogEntry,
  MiniCategory,
  MiniDecision,
  MiniGrant,
  MiniHostRequest,
  MiniHostResult,
  MiniInstallResult,
  MiniPanelPorts,
  MiniRecentView,
  MiniReleaseVerification,
  MiniRuntimeState,
  MiniScope,
  MiniUninstallReport,
  MiniUpgradePlan,
  MiniAppRecord,
  MiniAppRelease,
  RequestOpts,
} from "./model";

export const MINI_ACTIONS = Object.freeze({
  // mini-catalog.v1（审核目录 / 最近 / 收藏 / 安装升级卸载）
  catalogSearch: "mini.catalog.search",
  catalogRecommend: "mini.catalog.recommend",
  catalogRecent: "mini.catalog.recent",
  catalogFavorite: "mini.catalog.favorite",
  catalogInstall: "mini.catalog.install",
  catalogUpgrade: "mini.catalog.upgrade",
  catalogUninstall: "mini.catalog.uninstall",
  // mini-host.v1（访客能力 broker；生命周期为 G08-02 提案）
  hostRequest: "mini.host.request",
  hostLaunch: "mini.host.launch",
  hostPause: "mini.host.pause",
  hostResume: "mini.host.resume",
  hostTerminate: "mini.host.terminate",
  hostStatus: "mini.host.status",
  // G08-01 发布验签 / 安装 / 升级 / 回滚
  releaseVerify: "mini.release.verify",
  releaseInstall: "mini.release.install",
  releaseUpdate: "mini.release.update",
  releaseRollback: "mini.release.rollback",
  // 已注册的授权/卸载控制面（旧代理，保留兼容）
  grantsList: "mini.grants",
  grantSet: "mini.grant",
  revoke: "mini.revoke",
  uninstall: "mini.uninstall",
} as const);

export type MiniActionId = (typeof MINI_ACTIONS)[keyof typeof MINI_ACTIONS];

/** 桥返回的领域错误；code 取 core ErrorCode 或 mini-host x-errors。 */
export class MiniActionError extends Error {
  readonly code: string;
  readonly requestId: string;
  readonly retryable: boolean;

  constructor(code: string, message: string, requestId = "local", retryable = false) {
    super(message);
    this.name = "MiniActionError";
    this.code = code;
    this.requestId = requestId;
    this.retryable = retryable;
  }
}

/**
 * 统一的 core_dispatch 出口：调用派发函数、把 `{ok:false}` 折成
 * MiniActionError。成功返回 data。派发函数来自 useCoreAction 或
 * {@link coreDispatcher}，二者都只走 core_dispatch。
 */
export async function dispatchMini<T>(
  dispatch: MiniDispatcher,
  actionId: string,
  params: unknown,
  idempotencyKey?: string,
): Promise<T> {
  const response: ActionResponse<T> = await dispatch<T>(actionId, params, {
    idempotencyKey,
  });
  if (!response.ok) {
    const error: DomainError = response.error;
    throw new MiniActionError(error.code, error.message, error.request_id, error.retryable);
  }
  return response.data;
}

/** 上游未开通/未注册：NOT_IMPLEMENTED、依赖不可用、离线，或旧 HTTP 404/501。 */
export function isMiniUpstreamMissing(err: unknown): boolean {
  if (err instanceof MiniActionError) {
    return (
      err.code === "NOT_IMPLEMENTED" ||
      err.code === "DEPENDENCY_UNAVAILABLE" ||
      err.code === "OFFLINE" ||
      err.code === "UNAUTHENTICATED"
    );
  }
  const status = (err as { status?: number } | null)?.status;
  return status === 404 || status === 501;
}

/** 桌面宿主侧稳定 device_id（host shell 提供，非访客输入）。 */
export function hostDeviceId(): string {
  const KEY = "wxlike.mini.device_id";
  try {
    let id = globalThis.localStorage?.getItem(KEY) ?? "";
    if (!id) {
      id = `desktop-${Math.random().toString(36).slice(2, 10)}`;
      globalThis.localStorage?.setItem(KEY, id);
    }
    return id;
  } catch {
    return "desktop-web";
  }
}

function asGrantList(data: unknown): MiniGrant[] {
  if (Array.isArray(data)) return data as MiniGrant[];
  const items = (data as { items?: MiniGrant[] } | null)?.items;
  return Array.isArray(items) ? items : [];
}

function toAppRecord(entry: MiniCatalogEntry): MiniAppRecord {
  return {
    app_id: entry.app_id,
    name: entry.name,
    description: entry.summary,
    origins: [],
    latest: {
      version: entry.version,
      manifest_digest: "",
      signature: "",
      package_url: "",
      released_at: 0,
      revoked: false,
    },
    installed_version: undefined,
  };
}

/**
 * CoreHandle 支撑的 MiniPanelPorts。生产面板默认使用它；测试可注入自定义
 * ports（GrantsDialog 即通过 props 注入，不依赖本类）。
 */
export class CoreMiniPorts implements MiniPanelPorts {
  constructor(private readonly dispatch: MiniDispatcher) {}

  // -- MiniPorts（既有授权/卸载控制面，GrantsDialog 与旧弹窗使用） ---------

  async list(_opts?: RequestOpts): Promise<MiniAppRecord[]> {
    const entries = await this.search("", undefined, 50);
    return entries.map(toAppRecord);
  }

  async releases(appId: string, _opts?: RequestOpts): Promise<MiniAppRelease[]> {
    // 发布元数据（digest/签名/包地址）由 mini.release.* 提供者返回；桥未注册
    // 前不编造字段，显式 NOT_IMPLEMENTED。
    throw new MiniActionError(
      "NOT_IMPLEMENTED",
      `mini.release 发布元数据尚未在桌面桥注册（${appId}）`,
    );
  }

  async install(
    appId: string,
    version: string,
    _manifestDigest: string,
    _opts?: RequestOpts,
  ): Promise<{ installed_version: string }> {
    const result = await this.installCatalog(appId, version, hostDeviceId());
    return { installed_version: result.version };
  }

  async grants(appId?: string, opts?: RequestOpts): Promise<MiniGrant[]> {
    const data = await dispatchMini<unknown>(
      this.dispatch,
      MINI_ACTIONS.grantsList,
      appId ? { app_id: appId } : {},
      opts?.idempotencyKey,
    );
    return asGrantList(data);
  }

  async grant(appId: string, scopes: MiniScope[], opts?: RequestOpts): Promise<MiniGrant> {
    return dispatchMini<MiniGrant>(
      this.dispatch,
      MINI_ACTIONS.grantSet,
      { app_id: appId, scopes },
      opts?.idempotencyKey,
    );
  }

  async revoke(appId: string, opts?: RequestOpts): Promise<void> {
    await dispatchMini<unknown>(
      this.dispatch,
      MINI_ACTIONS.revoke,
      { app_id: appId },
      opts?.idempotencyKey,
    );
  }

  async uninstall(appId: string, opts?: RequestOpts): Promise<void> {
    await dispatchMini<unknown>(
      this.dispatch,
      MINI_ACTIONS.uninstall,
      { app_id: appId },
      opts?.idempotencyKey,
    );
  }

  // -- MiniCatalogPorts（G08 目录/运行态/发布） -----------------------------

  async search(
    query: string,
    category?: MiniCategory,
    limit = 20,
  ): Promise<MiniCatalogEntry[]> {
    return dispatchMini<MiniCatalogEntry[]>(this.dispatch, MINI_ACTIONS.catalogSearch, {
      query,
      ...(category ? { category } : {}),
      limit,
    });
  }

  async recommend(limit = 20): Promise<MiniCatalogEntry[]> {
    return dispatchMini<MiniCatalogEntry[]>(this.dispatch, MINI_ACTIONS.catalogRecommend, { limit });
  }

  async recent(limit = 20): Promise<MiniRecentView> {
    return dispatchMini<MiniRecentView>(this.dispatch, MINI_ACTIONS.catalogRecent, { limit });
  }

  async setFavorite(appId: string, favorite: boolean): Promise<boolean> {
    return dispatchMini<boolean>(this.dispatch, MINI_ACTIONS.catalogFavorite, {
      app_id: appId,
      favorite,
    });
  }

  async installCatalog(
    appId: string,
    version: string,
    deviceId: string,
  ): Promise<MiniInstallResult> {
    return dispatchMini<MiniInstallResult>(this.dispatch, MINI_ACTIONS.catalogInstall, {
      app_id: appId,
      version,
      device_id: deviceId,
    });
  }

  async upgrade(
    appId: string,
    version: string,
    deviceId: string,
    decision: MiniDecision,
  ): Promise<MiniUpgradePlan> {
    return dispatchMini<MiniUpgradePlan>(this.dispatch, MINI_ACTIONS.catalogUpgrade, {
      app_id: appId,
      version,
      device_id: deviceId,
      decision,
    });
  }

  async uninstallCatalog(
    appId: string,
    deviceId: string,
    decision: MiniDecision,
  ): Promise<MiniUninstallReport> {
    return dispatchMini<MiniUninstallReport>(this.dispatch, MINI_ACTIONS.catalogUninstall, {
      app_id: appId,
      device_id: deviceId,
      decision,
    });
  }

  async launch(appId: string, deviceId: string): Promise<MiniRuntimeState> {
    return dispatchMini<MiniRuntimeState>(this.dispatch, MINI_ACTIONS.hostLaunch, {
      app_id: appId,
      device_id: deviceId,
    });
  }

  async pause(appId: string): Promise<MiniRuntimeState> {
    return dispatchMini<MiniRuntimeState>(this.dispatch, MINI_ACTIONS.hostPause, { app_id: appId });
  }

  async resume(appId: string): Promise<MiniRuntimeState> {
    return dispatchMini<MiniRuntimeState>(this.dispatch, MINI_ACTIONS.hostResume, { app_id: appId });
  }

  async terminate(appId: string): Promise<MiniRuntimeState> {
    return dispatchMini<MiniRuntimeState>(this.dispatch, MINI_ACTIONS.hostTerminate, {
      app_id: appId,
    });
  }

  async runtimeStatus(appId: string): Promise<MiniRuntimeState> {
    return dispatchMini<MiniRuntimeState>(this.dispatch, MINI_ACTIONS.hostStatus, { app_id: appId });
  }

  async hostRequest(request: MiniHostRequest): Promise<MiniHostResult> {
    return dispatchMini<MiniHostResult>(this.dispatch, MINI_ACTIONS.hostRequest, request);
  }

  async verifyRelease(
    appId: string,
    version: string,
    manifestDigest: string,
    signature: string,
  ): Promise<MiniReleaseVerification> {
    return dispatchMini<MiniReleaseVerification>(this.dispatch, MINI_ACTIONS.releaseVerify, {
      app_id: appId,
      version,
      manifest_digest: manifestDigest,
      signature,
    });
  }
}

/** 工厂：供组合根/面板在拿到 CoreHandle 后构造端口。 */
export function createCoreMiniPorts(core: CoreHandle): MiniPanelPorts {
  return new CoreMiniPorts(coreDispatcher(core));
}

/** 工厂：供面板在 useCoreAction() 拿到 dispatch 后构造端口。 */
export function createDispatchMiniPorts(dispatch: MiniDispatcher): MiniPanelPorts {
  return new CoreMiniPorts(dispatch);
}
