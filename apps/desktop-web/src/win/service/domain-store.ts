/**
 * 域状态容器：不可变快照 + 订阅，React 侧用 useSyncExternalStore 包一层。
 * 从旧 app-service.ts 拆出，供各域 controller 与装配层共用。
 */
import type {
  AuthState,
  ContactState,
  ConversationState,
  Domain,
  MessageState,
  ResumeState,
  SettingsState,
} from "./domain-types";

export class DomainStore<T> {
  private state: T;
  private readonly listeners = new Set<() => void>();

  constructor(initial: T) {
    this.state = initial;
  }

  getSnapshot = (): T => this.state;

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };

  /** 不可变更新：producer 返回新状态；引用不变则不通知（避免 useSyncExternalStore 死循环）。 */
  set(producer: (prev: T) => T): void {
    const next = producer(this.state);
    if (next === this.state) return;
    this.state = next;
    this.listeners.forEach((listener) => listener());
  }
}

/** 把 store 的 snapshot/subscribe 与动作对象合成域门面（动作引用 this，稳定一次）。 */
export function bindDomain<T, A extends object>(
  store: DomainStore<T>,
  actions: A,
): Domain<T> & A {
  return {
    snapshot: store.getSnapshot,
    subscribe: store.subscribe,
    ...actions,
  };
}

export const initialAuth: AuthState = {
  phase: "loading",
  account: null,
  qr: null,
  locked: false,
  lockReason: null,
  busy: false,
  error: null,
};

export const initialConversation: ConversationState = {
  items: [],
  selectedId: null,
  unreadTotal: 0,
  filter: "all",
  query: "",
  loading: false,
  loaded: false,
  error: null,
  drafts: {},
};

export const initialMessage: MessageState = {
  byConv: {},
  nextCursor: {},
  hasMore: {},
  activeConvId: null,
  loading: false,
  error: null,
};

export const initialContact: ContactState = {
  items: [],
  requests: [],
  tags: [],
  loading: false,
  loaded: false,
  error: null,
};

export const initialSettings: SettingsState = {
  preferences: null,
  serverConfig: null,
  loading: false,
  error: null,
};

export const initialResume: ResumeState = {
  status: "idle",
  cursor: null,
  head: null,
  reason: null,
  refetch: [],
  lastEventId: null,
};
