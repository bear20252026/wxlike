/**
 * win/service 单测共用的 fake CoreHandle（Node/vitest 直接驱动，不依赖 Tauri/DOM）。
 * 只实现 CoreHandle 契约：dispatch 记录请求并按 route 返回 ActionResponse；
 * subscribe 记录订阅并允许测试手动 emit 事件 / 触发 onResume 回执。
 */
import type {
  ActionRequest,
  ActionResponse,
  CoreCapabilities,
  CoreHandle,
  DomainError,
  EventCursor,
  EventEnvelope,
  ResumeResult,
  SubscribeOptions,
} from "../../shell/core-contract";

export interface FakeSubscription {
  cursor: EventCursor | null;
  handler: (event: EventEnvelope) => void;
  options?: SubscribeOptions;
  unsubscribe: () => void;
}

export interface FakeCore {
  handle: CoreHandle;
  /** 所有 dispatch 请求（断言 action_id/params/idempotency_key/request_id）。 */
  calls: ActionRequest[];
  subscriptions: FakeSubscription[];
  lastSubscription: FakeSubscription | undefined;
  /** 手动推送一条事件到最近一次订阅。 */
  emit(event: EventEnvelope): void;
  /** 手动触发最近一次订阅的 onResume 回执（正常/gap/unavailable）。 */
  resume(result: ResumeResult): void;
  /** 替换 dispatch 路由。 */
  setRoute(route: (request: ActionRequest) => ActionResponse<unknown> | Promise<ActionResponse<unknown>>): void;
}

export function ok<T>(data: T): ActionResponse<T> {
  return { ok: true, data };
}

export function fail(error: DomainError): ActionResponse<never> {
  return { ok: false, error };
}

export function domainError(
  code: DomainError["code"],
  message: string,
  extra: Partial<DomainError> = {},
): DomainError {
  return {
    code,
    message,
    request_id: extra.request_id ?? "req-test",
    retryable: extra.retryable ?? false,
    ...extra,
  };
}

export function createFakeCore(
  initialRoute?: (request: ActionRequest) => ActionResponse<unknown> | Promise<ActionResponse<unknown>>,
): FakeCore {
  const calls: ActionRequest[] = [];
  const subscriptions: FakeSubscription[] = [];
  let route = initialRoute ?? (() => ok({}));

  const handle: CoreHandle = {
    async dispatch<T>(request: ActionRequest): Promise<ActionResponse<T>> {
      calls.push(request);
      return (await route(request)) as ActionResponse<T>;
    },
    subscribe(cursor: EventCursor | null, handler: (event: EventEnvelope) => void, options?: SubscribeOptions) {
      const sub: FakeSubscription = {
        cursor,
        handler,
        options,
        unsubscribe: () => {
          const idx = subscriptions.indexOf(sub);
          if (idx >= 0) subscriptions.splice(idx, 1);
        },
      };
      subscriptions.push(sub);
      return sub.unsubscribe;
    },
    async capabilities(): Promise<CoreCapabilities> {
      return {
        contract_version: "test",
        transport: "fixture",
        actions: [],
        qr_login: false,
        secrets_os_backed: false,
        sync_range: false,
      };
    },
  };

  return {
    handle,
    calls,
    subscriptions,
    get lastSubscription() {
      return subscriptions[subscriptions.length - 1];
    },
    emit(event: EventEnvelope) {
      const sub = subscriptions[subscriptions.length - 1];
      if (!sub) throw new Error("fake core: 尚无订阅，无法 emit");
      sub.handler(event);
    },
    resume(result: ResumeResult) {
      const sub = subscriptions[subscriptions.length - 1];
      if (!sub?.options?.onResume) throw new Error("fake core: 订阅未提供 onResume");
      sub.options.onResume(result);
    },
    setRoute(next) {
      route = next;
    },
  };
}

/** 可控制 resolve 时机的 deferred，用于 generation/在途响应丢弃测试。 */
export function deferred<T>(): { promise: Promise<T>; resolve: (value: T) => void; reject: (reason?: unknown) => void } {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}
