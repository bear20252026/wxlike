/**
 * typed CoreClient —— win 桌面壳唯一的核心业务出口（协议层）。
 *
 * 设计约束（Wave 0 冻结，A–E 五个代理只允许消费本文件与 app-service，不许各写一套）：
 * 1. 只暴露 `call<T>(actionId, params, opts?)`，内部用 shell 的 `newRequest` 生成
 *    `{action_id, request_id, schema_version, idempotency_key, params}`，**不**再复制一份
 *    CoreRequest/CoreReply 协议解析；协议解析复用 `shell/adapters/tauri-core.ts` 的
 *    `createTauriCore`（经 `selectCore()` 选 tauri/fixture/wasm/unavailable）。
 * 2. `CoreReply.Err` 一律转成 `ServiceError` 抛出，**绝不**返回 `null`/`undefined` 冒充成功；
 *    调用方（DesktopAppService）负责 catch 并落失败态 / 回滚乐观更新。
 * 3. 写操作的幂等键由领域层（app-service）用 `stableIdempotencyKey` 按逻辑操作生成，
 *    重试复用同一 key；本层只负责把它透传进 `newRequest`。
 * 4. 订阅 / 能力面原样委托 `CoreHandle`，不另造传输；游标与补发在 `cursor.ts` 处理。
 *
 * Node/vitest 可直接 `createCoreClient({ core: fakeCore })` 注入替身，不依赖 React/DOM。
 */
import {
  newRequest,
  type ActionId,
  type ActionResponse,
  type CoreCapabilities,
  type CoreHandle,
  type EventCursor,
  type EventEnvelope,
  type SubscribeOptions,
  type Unsubscribe,
} from "../../shell/core-contract";
import { selectCore } from "../../shell/adapters/index";
import { ServiceError } from "./errors";

/** 对外只暴露这一个业务方法签名；params 缺省为 `{}`，opts 仅承载幂等键。 */
export interface CoreClient {
  /**
   * 调用一个 core action。成功返回 `CoreReply.Ok.data`（已解包）；
   * 失败抛 `ServiceError`（含 code/requestId/actionId/retryable），不吞错。
   */
  call<T>(
    actionId: ActionId,
    params?: Record<string, unknown>,
    opts?: { idempotencyKey?: string },
  ): Promise<T>;

  /** 订阅核心事件；cursor 为上次位点（null=从头/由桥决定），options.onResume 收补发/gap 回执。 */
  subscribe(
    cursor: EventCursor | null,
    handler: (event: EventEnvelope) => void,
    options?: SubscribeOptions,
  ): Unsubscribe;

  /** 平台/桥能力快照（core_capabilities）；桥不可用时由适配器返回降级快照，不抛。 */
  capabilities(): Promise<CoreCapabilities>;
}

export interface CreateCoreClientDeps {
  /** 直接注入 CoreHandle（测试 fake / 真实 tauri core）；提供后不再走 selectCore。 */
  core?: CoreHandle;
  /** 懒加载核心（生产默认 `selectCore()`）；返回的 CoreHandle 会被缓存复用。 */
  loadCore?: () => Promise<CoreHandle>;
}

/**
 * 创建 typed client。
 * - 生产：`createCoreClient()` 不传参，首次 call/subscribe 时异步 `selectCore()`；
 * - 测试：`createCoreClient({ core: fakeCore })` 同步可用。
 */
export function createCoreClient(deps: CreateCoreClientDeps = {}): CoreClient {
  let corePromise: Promise<CoreHandle> | null = null;

  const ensureCore = (): Promise<CoreHandle> => {
    if (deps.core) return Promise.resolve(deps.core);
    if (!corePromise) {
      if (deps.loadCore) {
        corePromise = deps.loadCore();
      } else {
        // 复用 shell 既有适配器选择：tauri 宿主 → createTauriCore；DEV fixture / wasm / unavailable。
        corePromise = selectCore().then((selection) => selection.core);
      }
    }
    return corePromise;
  };

  return {
    async call<T>(
      actionId: ActionId,
      params: Record<string, unknown> = {},
      opts?: { idempotencyKey?: string },
    ): Promise<T> {
      const core = await ensureCore();
      // newRequest 负责 request_id 生成与 schema_version；幂等键可选透传。
      const request = newRequest(actionId, params, opts?.idempotencyKey);

      let response: ActionResponse<unknown>;
      try {
        response = await core.dispatch(request);
      } catch (thrown) {
        // 适配器理论上已把 invoke 异常包成 ActionResponse.fail；这里再兜一层，
        // 防止自定义 CoreHandle 直接 reject 时把异常漏成未处理 rejection。
        throw ServiceError.fromTransport(actionId, request.request_id, thrown);
      }

      if (response.ok) {
        return response.data as T;
      }
      // CoreReply.Err：转成有类型的 ServiceError，绝不返回 null。
      throw ServiceError.fromDomainError(actionId, response.error);
    },

    subscribe(cursor, handler, options): Unsubscribe {
      // CoreHandle.subscribe 是同步返回解绑函数；但核心可能还在懒加载，
      // 因此先挂起，核心就绪后再订阅；卸载发生在就绪前则不订阅。
      let unsubscribe: Unsubscribe | null = null;
      let disposed = false;
      void ensureCore()
        .then((core) => {
          if (disposed) return;
          unsubscribe = core.subscribe(cursor, handler, options);
        })
        .catch(() => {
          // 核心加载失败：不伪造订阅成功；调用方（ResumeCoordinator）按 unavailable 走全量重拉。
        });
      return () => {
        disposed = true;
        unsubscribe?.();
        unsubscribe = null;
      };
    },

    async capabilities(): Promise<CoreCapabilities> {
      const core = await ensureCore();
      return core.capabilities();
    },
  };
}
