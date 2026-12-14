/**
 * DesktopAppService —— win 桌面壳唯一领域服务层（React 无关）。
 *
 * 定位（Wave 0 阻塞门）：
 * - 一个单例 + `createAppService(deps)` 工厂两种入口；工厂可注入 fake CoreClient，
 *   因此 Node/vitest 与 Wave 2 E2E 能直接驱动，不依赖 React/DOM。
 * - 五个域（auth / conversation / message / contact / settings）各自持有不可变快照
 *   （`snapshot()`）与订阅（`subscribe(listener)`），React 侧用 `useSyncExternalStore` 包一层；
 *   页面**不许**直接拿 CoreHandle，也不许自建 store。
 * - 所有 core 调用经 `CoreClient.call`；错误以 `ServiceError` 抛出，不吞错、不返回 null 假成功。
 * - 写操作默认带确定性幂等键（见 errors.stableIdempotencyKey），重试复用同一 key。
 * - 乐观更新必须可回滚：message.send 先追加 PENDING，Err 落 FAILED 并保留重试入口；
 *   会话置顶/免打扰/全部已读/偏好保存同样先改本地、失败回滚。
 * - 会话边界（登出/切号/切服务器）`generation++`，旧代次在途响应一律丢弃（参考
 *   `src/lib/core-transport.ts` 的 generation 语义），旧账号数据不写进新会话。
 *
 * 本文件不 import React；React 绑定见 `react.tsx`。
 */
import { ACTIONS, type EventEnvelope } from "../../shell/core-contract";
import { CoreClient } from "./core-client";
import { ServiceError, stableIdempotencyKey } from "./errors";
import { ResumeCoordinator, type ResumeGapContext } from "./cursor";
import {
  closeFile,
  openFile,
  readFileChunk,
  readFileChunked,
  type ReadFileChunkedOptions,
  type WinFileChunk,
  type WinOpenFileResult,
} from "./file-chunk";

/**
 * `identity.qr_login.poll` 桥已实现（identity.inc 委托 G02），但 shell/core-contract.ts
 * 的 ACTIONS 常量暂未收录该 id（shell 只读，本轮不改），这里用字面量并在契约文档登记。
 */
const QR_LOGIN_POLL_ACTION = "identity.qr_login.poll" as const;

/* ============================== 领域模型类型 ============================== */

export interface AccountInfo {
  user_id: string;
  name: string;
  avatar?: string;
  device_id?: string;
  session_id?: string;
}

export type AuthPhase =
  | "loading" // 尚未 restore/projection
  | "signed_out" // 无凭据
  | "waiting" // 扫码等待
  | "confirm" // 待手机确认
  | "authenticated"
  | "locked"
  | "error";

export interface QrChallenge {
  challenge_id: string;
  state: string;
  qr_content?: string;
  expires_at_ms?: number;
  raw?: unknown;
}

export interface AuthState {
  phase: AuthPhase;
  account: AccountInfo | null;
  qr: QrChallenge | null;
  locked: boolean;
  lockReason: string | null;
  busy: boolean;
  error: ServiceError | null;
}

export interface Conversation {
  conv_id: string;
  kind: string;
  title: string;
  unread: number;
  pinned: boolean;
  muted: boolean;
  last_preview: string;
  last_at_ms: string;
  draft: string;
}

export type ConversationFilter = "all" | "unread" | "groups";

export interface ConversationState {
  items: Conversation[];
  selectedId: string | null;
  unreadTotal: number;
  filter: ConversationFilter;
  query: string;
  loading: boolean;
  loaded: boolean;
  error: ServiceError | null;
  drafts: Record<string, string>;
}

export type MessageSendState = "PENDING" | "SENT" | "FAILED" | "RECALLED";

export interface MessageBody {
  kind: string;
  text?: string;
  media_id?: string;
  name?: string;
  size?: number;
  duration_ms?: number;
  sticker?: string;
  [key: string]: unknown;
}

export interface ChatMessage {
  msg_id: string;
  client_msg_id?: string;
  conv_id: string;
  seq?: string;
  sender: { user_id: string; name: string };
  direction: "in" | "out";
  body: MessageBody;
  state: MessageSendState;
  created_at_ms: string;
  /** 失败原因；仅 FAILED 时有值，供 UI 展示与 E2E 断言。 */
  error?: ServiceError | null;
  /** 发送时使用的幂等键，重试必须复用（内部字段，不渲染）。 */
  idempotency_key?: string;
}

export interface MessageState {
  byConv: Record<string, ChatMessage[]>;
  nextCursor: Record<string, string | null>;
  hasMore: Record<string, boolean>;
  activeConvId: string | null;
  loading: boolean;
  error: ServiceError | null;
}

export interface Contact {
  user_id: string;
  name: string;
  tags: string[];
  star: boolean;
  online: boolean;
  blocked: boolean;
}

export interface FriendRequest {
  request_id: string;
  from: { user_id: string; name: string };
  message: string;
  status: string;
  created_at_ms: string;
}

/** 联系人资料（relations.profile 桥投影；签名服务端暂未下发时为空串，UI 如实显示未设置）。 */
export interface ContactProfile {
  user_id: string;
  name: string;
  avatar: string;
  signature: string;
  note: string;
  common_groups: CommonGroup[];
}

/** 共同群（relations.common_groups 桥投影；group_id 同时是群会话 conv_id）。 */
export interface CommonGroup {
  group_id: string;
  name: string;
}

export interface ContactState {
  items: Contact[];
  requests: FriendRequest[];
  tags: string[];
  loading: boolean;
  loaded: boolean;
  error: ServiceError | null;
}

export interface Preferences {
  theme?: string;
  compact?: boolean;
  notification_preview?: boolean;
  enter_to_send?: boolean;
  sync_range_days?: number;
  auto_login?: boolean;
  [key: string]: unknown;
}

export interface ServerConfig {
  base_url: string;
  default_base_url?: string;
  source?: string;
  configurable?: boolean;
}

export interface SettingsState {
  preferences: Preferences | null;
  serverConfig: ServerConfig | null;
  loading: boolean;
  error: ServiceError | null;
}

export interface ResumeState {
  status: "idle" | "subscribed" | "gap" | "unavailable";
  cursor: { stream_id: string; cursor: string } | null;
  head: number | null;
  reason: string | null;
  refetch: string[];
  lastEventId: string | null;
}

export interface AppServiceSnapshot {
  generation: number;
  auth: AuthState;
  conversation: ConversationState;
  message: MessageState;
  contact: ContactState;
  settings: SettingsState;
  resume: ResumeState;
}

/** 域门面：React 只依赖 snapshot/subscribe，动作挂在同一对象上。 */
export interface Domain<T> {
  snapshot(): T;
  subscribe(listener: () => void): () => void;
}

export interface SessionBoundaryReport {
  reason: "logout" | "account-switch" | "lock" | "server-switch";
  generation: number;
}

export interface CreateAppServiceDeps {
  client: CoreClient;
  /** 可注入时钟（测试固定时间）；默认 Date.now。 */
  now?: () => number;
  /** 可注入 id 生成器（测试固定 client_msg_id）；默认 crypto.randomUUID。 */
  uuid?: () => string;
}

/* ============================== 轻量 Store ============================== */

class DomainStore<T> {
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

/* ============================== 初始状态 ============================== */

const initialAuth: AuthState = {
  phase: "loading",
  account: null,
  qr: null,
  locked: false,
  lockReason: null,
  busy: false,
  error: null,
};

const initialConversation: ConversationState = {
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

const initialMessage: MessageState = {
  byConv: {},
  nextCursor: {},
  hasMore: {},
  activeConvId: null,
  loading: false,
  error: null,
};

const initialContact: ContactState = {
  items: [],
  requests: [],
  tags: [],
  loading: false,
  loaded: false,
  error: null,
};

const initialSettings: SettingsState = {
  preferences: null,
  serverConfig: null,
  loading: false,
  error: null,
};

const initialResume: ResumeState = {
  status: "idle",
  cursor: null,
  head: null,
  reason: null,
  refetch: [],
  lastEventId: null,
};

/* ============================== 防御性归一化 ============================== */

function asRecord(value: unknown): Record<string, unknown> {
  return value && typeof value === "object" ? (value as Record<string, unknown>) : {};
}

function asString(value: unknown, fallback = ""): string {
  return typeof value === "string" ? value : fallback;
}

function asNumber(value: unknown, fallback = 0): number {
  return typeof value === "number" && Number.isFinite(value) ? value : fallback;
}

function asBool(value: unknown, fallback = false): boolean {
  return typeof value === "boolean" ? value : fallback;
}

function normalizeAccount(raw: unknown): AccountInfo | null {
  const r = asRecord(raw);
  const userId = asString(r.user_id);
  if (!userId) return null;
  return {
    user_id: userId,
    name: asString(r.name, userId),
    avatar: asString(r.avatar) || undefined,
    device_id: asString(r.device_id) || undefined,
    session_id: asString(r.session_id) || undefined,
  };
}

function normalizeConversation(raw: unknown): Conversation {
  const r = asRecord(raw);
  return {
    conv_id: asString(r.conv_id),
    kind: asString(r.kind, "direct"),
    title: asString(r.title, asString(r.conv_id, "会话")),
    unread: asNumber(r.unread),
    pinned: asBool(r.pinned),
    muted: asBool(r.muted),
    last_preview: asString(r.last_preview),
    last_at_ms: asString(r.last_at_ms),
    draft: asString(r.draft),
  };
}

function normalizeMessage(raw: unknown): ChatMessage {
  const r = asRecord(raw);
  const sender = asRecord(r.sender);
  const body = asRecord(r.body);
  return {
    msg_id: asString(r.msg_id),
    client_msg_id: asString(r.client_msg_id) || undefined,
    conv_id: asString(r.conv_id),
    seq: r.seq !== undefined ? String(r.seq) : undefined,
    sender: { user_id: asString(sender.user_id), name: asString(sender.name, asString(sender.user_id)) },
    direction: r.direction === "out" ? "out" : "in",
    body: body as MessageBody,
    state: "SENT",
    created_at_ms: asString(r.created_at_ms),
  };
}

function normalizeContact(raw: unknown): Contact {
  const r = asRecord(raw);
  const tags = Array.isArray(r.tags) ? r.tags.map((t) => asString(t)).filter(Boolean) : [];
  return {
    user_id: asString(r.user_id),
    name: asString(r.name, asString(r.user_id)),
    tags,
    star: asBool(r.star),
    online: asBool(r.online),
    blocked: asBool(r.blocked),
  };
}

function normalizeFriendRequest(raw: unknown): FriendRequest {
  const r = asRecord(raw);
  const from = asRecord(r.from);
  return {
    request_id: asString(r.request_id),
    from: { user_id: asString(from.user_id), name: asString(from.name, asString(from.user_id)) },
    message: asString(r.message),
    status: asString(r.status, "PENDING"),
    created_at_ms: asString(r.created_at_ms),
  };
}

function normalizeCommonGroup(raw: unknown): CommonGroup {
  const r = asRecord(raw);
  return {
    group_id: asString(r.group_id, asString(r.groupId, asString(r.id))),
    name: asString(r.name, asString(r.group_name, "群聊")),
  };
}

function normalizeContactProfile(raw: unknown, fallbackUserId: string): ContactProfile {
  const r = asRecord(raw);
  const groups = Array.isArray(r.common_groups) ? r.common_groups.map(normalizeCommonGroup).filter((g) => g.group_id) : [];
  return {
    user_id: asString(r.user_id, fallbackUserId),
    name: asString(r.name, fallbackUserId),
    avatar: asString(r.avatar),
    signature: asString(r.signature),
    note: asString(r.note),
    common_groups: groups,
  };
}

function normalizePreferences(raw: unknown): Preferences {
  return asRecord(raw) as Preferences;
}

function normalizeServerConfig(raw: unknown): ServerConfig {
  const r = asRecord(raw);
  return {
    base_url: asString(r.base_url),
    default_base_url: asString(r.default_base_url) || undefined,
    source: asString(r.source) || undefined,
    configurable: asBool(r.configurable, true),
  };
}

function sortConversations(items: Conversation[]): Conversation[] {
  return [...items].sort(
    (a, b) => Number(b.pinned) - Number(a.pinned) || b.last_at_ms.localeCompare(a.last_at_ms),
  );
}

/* ============================== DesktopAppService ============================== */

export class DesktopAppService {
  private readonly authStore = new DomainStore<AuthState>(initialAuth);
  private readonly conversationStore = new DomainStore<ConversationState>(initialConversation);
  private readonly messageStore = new DomainStore<MessageState>(initialMessage);
  private readonly contactStore = new DomainStore<ContactState>(initialContact);
  private readonly settingsStore = new DomainStore<SettingsState>(initialSettings);
  private readonly resumeStore = new DomainStore<ResumeState>(initialResume);

  private readonly client: CoreClient;
  private readonly now: () => number;
  private readonly uuid: () => string;
  private generation = 0;
  private coordinator: ResumeCoordinator | null = null;

  /** 域门面：snapshot/subscribe 给 React useSyncExternalStore；动作方法见下方。 */
  readonly auth: Domain<AuthState> & AuthActions;
  readonly conversation: Domain<ConversationState> & ConversationActions;
  readonly message: Domain<MessageState> & MessageActions;
  readonly contact: Domain<ContactState> & ContactActions;
  readonly settings: Domain<SettingsState> & SettingsActions;
  readonly resume: Domain<ResumeState>;

  constructor(deps: CreateAppServiceDeps) {
    this.client = deps.client;
    this.now = deps.now ?? (() => Date.now());
    this.uuid =
      deps.uuid ??
      (() => (globalThis.crypto?.randomUUID ? globalThis.crypto.randomUUID() : `id-${this.now()}-${Math.random().toString(36).slice(2)}`));

    this.auth = this.bindDomain<AuthState, AuthActions>(this.authStore, {
      restore: () => this.restoreAuth(),
      refreshProjection: () => this.refreshProjection(),
      login: (u, p) => this.login(u, p),
      startQrLogin: () => this.startQrLogin(),
      pollQr: (id) => this.pollQr(id),
      cancelQrLogin: (id) => this.cancelQrLogin(id),
      lock: () => this.lock(),
      unlock: (p) => this.unlock(p),
      logout: () => this.logout(),
      // 注册（用户未提交 WIP 已把 register 加进 AuthActions，这里补上领域绑定，
      // 否则 tsc 报 TS2345：缺 register）。实现复用 660 行既有 register()。
      register: (u, p) => this.register(u, p),
    });
    this.conversation = this.bindDomain<ConversationState, ConversationActions>(this.conversationStore, {
      list: (filter, query) => this.listConversations(filter, query),
      select: (id) => this.selectConversation(id),
      setFilter: (f) => this.setConversationFilter(f),
      setQuery: (q) => this.setConversationQuery(q),
      setPinned: (id, v) => this.setConversationPinned(id, v),
      setMuted: (id, v) => this.setConversationMuted(id, v),
      readAll: () => this.readAllConversations(),
      getDraft: (id) => this.getDraft(id),
      saveDraft: (id, text) => this.saveDraft(id, text),
      clearDraft: (id) => this.clearDraft(id),
      ensure: (peerUserId) => this.ensureConversation(peerUserId),
    });
    this.message = this.bindDomain<MessageState, MessageActions>(this.messageStore, {
      page: (convId, before) => this.pageMessages(convId, before),
      select: (convId) => this.selectMessageConversation(convId),
      send: (convId, body, opts) => this.sendMessage(convId, body, opts),
      retrySend: (convId, clientMsgId) => this.retrySend(convId, clientMsgId),
      retryServer: (msgId) => this.retryServerMessage(msgId),
      recall: (convId, msgId) => this.recallMessage(convId, msgId),
      forward: (fromConvId, msgIds, targetConvIds) => this.forwardMessage(fromConvId, msgIds, targetConvIds),
      markRead: (convId) => this.markMessageRead(convId),
    });
    this.contact = this.bindDomain<ContactState, ContactActions>(this.contactStore, {
      list: (query, star, tag) => this.listContacts(query, star, tag),
      incomingRequests: () => this.listIncomingRequests(),
      sendRequest: (userId, message) => this.sendFriendRequest(userId, message),
      acceptRequest: (requestId) => this.acceptFriendRequest(requestId),
      declineRequest: (requestId) => this.declineFriendRequest(requestId),
      block: (userId) => this.blockContact(userId),
      setStar: (userId, star) => this.setContactStar(userId, star),
      getProfile: (userId) => this.getContactProfile(userId),
      setNote: (userId, note) => this.setContactNote(userId, note),
      commonGroups: (userId) => this.listCommonGroups(userId),
    });
    this.settings = this.bindDomain<SettingsState, SettingsActions>(this.settingsStore, {
      getPreferences: () => this.getPreferences(),
      setPreferences: (patch) => this.setPreferences(patch),
      getServerConfig: () => this.getServerConfig(),
      setServerConfig: (baseUrl) => this.setServerConfig(baseUrl),
    });
    this.resume = { snapshot: this.resumeStore.getSnapshot, subscribe: this.resumeStore.subscribe };
  }

  /** 把 store 的 snapshot/subscribe 与动作对象合成域门面（动作引用 this，稳定一次）。 */
  private bindDomain<T, A extends object>(store: DomainStore<T>, actions: A): Domain<T> & A {
    return {
      snapshot: store.getSnapshot,
      subscribe: store.subscribe,
      ...actions,
    };
  }

  /** 顶层聚合快照（Node/E2E 用；React 请按域订阅，避免每次渲染新建对象）。 */
  snapshot(): AppServiceSnapshot {
    return {
      generation: this.generation,
      auth: this.authStore.getSnapshot(),
      conversation: this.conversationStore.getSnapshot(),
      message: this.messageStore.getSnapshot(),
      contact: this.contactStore.getSnapshot(),
      settings: this.settingsStore.getSnapshot(),
      resume: this.resumeStore.getSnapshot(),
    };
  }

  getGeneration(): number {
    return this.generation;
  }

  private isStale(gen: number): boolean {
    return gen !== this.generation;
  }

  /* ---------------- 会话边界 / generation ---------------- */

  /**
   * 登出/切号/切服务器/锁定后调用：generation++，清空五域内存态与游标，
   * 旧代次在途响应落地时因 gen 不符被丢弃（见各动作的 `isStale` 检查）。
   */
  beginSessionBoundary(reason: SessionBoundaryReport["reason"]): SessionBoundaryReport {
    this.generation += 1;
    this.authStore.set(() => ({ ...initialAuth }));
    this.conversationStore.set(() => ({ ...initialConversation }));
    this.messageStore.set(() => ({ ...initialMessage }));
    this.contactStore.set(() => ({ ...initialContact }));
    this.settingsStore.set(() => ({ ...initialSettings }));
    this.resumeStore.set(() => ({ ...initialResume }));
    this.coordinator?.resetForBoundary();
    return { reason, generation: this.generation };
  }

  /* ---------------- auth 域 ---------------- */

  private applyProjection(raw: unknown): void {
    const r = asRecord(raw);
    const phase = asString(r.phase, "");
    const account = normalizeAccount(r.account);
    this.authStore.set((prev) => {
      const next: AuthState = { ...prev, account, error: null, busy: false };
      if (phase === "authenticated") next.phase = "authenticated";
      else if (phase === "locked") next.phase = "locked";
      else if (phase === "signed_out") next.phase = "signed_out";
      else if (phase === "loading") next.phase = "loading";
      else if (phase) next.phase = "authenticated"; // 桥只回 authenticated/locked/signed_out
      next.locked = phase === "locked";
      next.lockReason = phase === "locked" ? asString(r.lock_reason, "manual") : null;
      if (phase === "authenticated") next.qr = null;
      return next;
    });
  }

  async restoreAuth(): Promise<void> {
    const gen = this.generation;
    this.authStore.set((p) => ({ ...p, busy: true, error: null }));
    try {
      const data = await this.client.call<unknown>(ACTIONS.restore, {});
      if (this.isStale(gen)) return;
      this.applyProjection(data);
    } catch (error) {
      if (this.isStale(gen)) return;
      const se = error instanceof ServiceError ? error : new ServiceError({ code: "UNKNOWN", message: String(error), actionId: ACTIONS.restore, requestId: "local" });
      this.authStore.set((p) => ({
        ...p,
        busy: false,
        phase: se.code === "UNAUTHENTICATED" ? "signed_out" : "error",
        error: se,
      }));
      throw se;
    }
  }

  async refreshProjection(): Promise<void> {
    const gen = this.generation;
    const data = await this.client.call<unknown>(ACTIONS.sessionProjection, {});
    if (this.isStale(gen)) return;
    this.applyProjection(data);
  }

  async login(username: string, password: string): Promise<void> {
    const gen = this.generation;
    this.authStore.set((p) => ({ ...p, busy: true, error: null }));
    const key = stableIdempotencyKey(ACTIONS.login, username);
    try {
      const data = await this.client.call<unknown>(
        ACTIONS.login,
        { username, password },
        { idempotencyKey: key },
      );
      if (this.isStale(gen)) return;
      this.applyProjection(data);
    } catch (error) {
      if (this.isStale(gen)) return;
      const se = error instanceof ServiceError ? error : new ServiceError({ code: "UNKNOWN", message: String(error), actionId: ACTIONS.login, requestId: "local" });
      this.authStore.set((p) => ({ ...p, busy: false, phase: "error", error: se }));
      throw se;
    }
  }

  async register(username: string, password: string): Promise<void> {
    const gen = this.generation;
    this.authStore.set((p) => ({ ...p, busy: true, error: null }));
    const key = stableIdempotencyKey(ACTIONS.register, username);
    try {
      const data = await this.client.call<unknown>(
        ACTIONS.register,
        { username, password },
        { idempotencyKey: key },
      );
      if (this.isStale(gen)) return;
      this.applyProjection(data);
    } catch (error) {
      if (this.isStale(gen)) return;
      const se = error instanceof ServiceError ? error : new ServiceError({ code: "UNKNOWN", message: String(error), actionId: ACTIONS.register, requestId: "local" });
      this.authStore.set((p) => ({ ...p, busy: false, phase: "error", error: se }));
      throw se;
    }
  }

  async startQrLogin(): Promise<QrChallenge> {
    const gen = this.generation;
    this.authStore.set((p) => ({ ...p, busy: true, phase: "waiting", error: null }));
    const key = stableIdempotencyKey(ACTIONS.qrCreate, "start");
    const data = await this.client.call<unknown>(ACTIONS.qrCreate, {}, { idempotencyKey: key });
    if (this.isStale(gen)) return { challenge_id: "", state: "STALE" };
    const r = asRecord(data);
    const qr: QrChallenge = {
      challenge_id: asString(r.challenge_id, asString(r.ticket_id)),
      state: asString(r.state, "WAITING"),
      qr_content: asString(r.qr_content, asString(r.qr)),
      expires_at_ms: asNumber(r.expires_at_ms, 0) || undefined,
      raw: data,
    };
    this.authStore.set((p) => ({ ...p, busy: false, phase: "waiting", qr }));
    return qr;
  }

  async pollQr(challengeId?: string): Promise<QrChallenge | null> {
    const gen = this.generation;
    const current = this.authStore.getSnapshot().qr;
    const id = challengeId ?? current?.challenge_id ?? "";
    if (!id) return null;
    const data = await this.client.call<unknown>(QR_LOGIN_POLL_ACTION, { challenge_id: id });
    if (this.isStale(gen)) return null;
    const r = asRecord(data);
    const state = asString(r.state, "WAITING");
    const qr: QrChallenge = {
      challenge_id: asString(r.challenge_id, id),
      state,
      qr_content: asString(r.qr_content),
      expires_at_ms: asNumber(r.expires_at_ms, 0) || undefined,
      raw: data,
    };
    this.authStore.set((p) => ({
      ...p,
      qr,
      phase: state === "CONFIRMED" || state === "SUCCESS" ? "confirm" : state === "EXPIRED" ? "error" : "waiting",
    }));
    if (r.account) this.applyProjection({ phase: "authenticated", account: r.account });
    return qr;
  }

  async cancelQrLogin(challengeId?: string): Promise<void> {
    const gen = this.generation;
    const id = challengeId ?? this.authStore.getSnapshot().qr?.challenge_id ?? "";
    const key = stableIdempotencyKey(ACTIONS.qrCancel, id || "active");
    try {
      await this.client.call<unknown>(ACTIONS.qrCancel, id ? { challenge_id: id } : {}, { idempotencyKey: key });
    } finally {
      if (!this.isStale(gen)) {
        this.authStore.set((p) => ({ ...p, qr: null, phase: "signed_out", busy: false }));
      }
    }
  }

  async lock(): Promise<void> {
    const gen = this.generation;
    const data = await this.client.call<unknown>(ACTIONS.lock, {});
    if (this.isStale(gen)) return;
    this.applyProjection(data);
  }

  async unlock(password: string): Promise<void> {
    const gen = this.generation;
    this.authStore.set((p) => ({ ...p, busy: true, error: null }));
    try {
      const data = await this.client.call<unknown>(ACTIONS.unlock, { password });
      if (this.isStale(gen)) return;
      this.applyProjection(data);
    } catch (error) {
      if (this.isStale(gen)) return;
      const se = error instanceof ServiceError ? error : new ServiceError({ code: "UNKNOWN", message: String(error), actionId: ACTIONS.unlock, requestId: "local" });
      this.authStore.set((p) => ({ ...p, busy: false, error: se }));
      throw se;
    }
  }

  async logout(): Promise<void> {
    // 先尽力通知桥撤销服务端会话；网络失败也必须完成本地会话边界（不把用户卡在旧账号）。
    try {
      await this.client.call<unknown>(ACTIONS.logout, {});
    } catch {
      /* 登出的本地清理不依赖服务端撤销成功；错误已在桥侧记录，这里不阻断。 */
    }
    this.beginSessionBoundary("logout");
  }

  /* ---------------- conversation 域 ---------------- */

  async listConversations(filter?: ConversationFilter, query?: string): Promise<Conversation[]> {
    const gen = this.generation;
    this.conversationStore.set((p) => ({ ...p, loading: true, error: null, filter: filter ?? p.filter, query: query ?? p.query }));
    try {
      const data = await this.client.call<{ items?: unknown[]; next_cursor?: unknown; has_more?: boolean }>(
        ACTIONS.conversationsList,
        { filter: filter ?? "all", query: query ?? "", limit: 50, offset: 0 },
      );
      if (this.isStale(gen)) return [];
      const items = (Array.isArray(data.items) ? data.items : []).map(normalizeConversation);
      const sorted = sortConversations(items);
      this.conversationStore.set((p) => ({
        ...p,
        items: sorted,
        unreadTotal: sorted.reduce((sum, c) => sum + c.unread, 0),
        loading: false,
        loaded: true,
        error: null,
      }));
      return sorted;
    } catch (error) {
      if (this.isStale(gen)) return [];
      const se = error instanceof ServiceError ? error : new ServiceError({ code: "UNKNOWN", message: String(error), actionId: ACTIONS.conversationsList, requestId: "local" });
      this.conversationStore.set((p) => ({ ...p, loading: false, error: se }));
      throw se;
    }
  }

  selectConversation(id: string | null): void {
    this.conversationStore.set((p) => ({ ...p, selectedId: id }));
  }

  setConversationFilter(filter: ConversationFilter): void {
    this.conversationStore.set((p) => ({ ...p, filter }));
  }

  setConversationQuery(query: string): void {
    this.conversationStore.set((p) => ({ ...p, query }));
  }

  private patchConversation(convId: string, patch: Partial<Conversation>): void {
    this.conversationStore.set((p) => ({
      ...p,
      items: p.items.map((c) => (c.conv_id === convId ? { ...c, ...patch } : c)),
    }));
  }

  private findConversation(convId: string): Conversation | undefined {
    return this.conversationStore.getSnapshot().items.find((c) => c.conv_id === convId);
  }

  async setConversationPinned(convId: string, value: boolean): Promise<void> {
    const gen = this.generation;
    const prev = this.findConversation(convId);
    this.patchConversation(convId, { pinned: value }); // 乐观更新
    const key = stableIdempotencyKey(ACTIONS.conversationPin, convId, value);
    try {
      const data = await this.client.call<unknown>(ACTIONS.conversationPin, { conv_id: convId, value }, { idempotencyKey: key });
      if (this.isStale(gen)) return;
      this.patchConversation(convId, normalizeConversation(data));
    } catch (error) {
      if (this.isStale(gen)) return;
      this.patchConversation(convId, { pinned: prev?.pinned ?? !value }); // 回滚
      throw error;
    }
  }

  async setConversationMuted(convId: string, value: boolean): Promise<void> {
    const gen = this.generation;
    const prev = this.findConversation(convId);
    this.patchConversation(convId, { muted: value });
    const key = stableIdempotencyKey(ACTIONS.conversationMute, convId, value);
    try {
      const data = await this.client.call<unknown>(ACTIONS.conversationMute, { conv_id: convId, value }, { idempotencyKey: key });
      if (this.isStale(gen)) return;
      this.patchConversation(convId, normalizeConversation(data));
    } catch (error) {
      if (this.isStale(gen)) return;
      this.patchConversation(convId, { muted: prev?.muted ?? !value });
      throw error;
    }
  }

  async readAllConversations(): Promise<void> {
    const gen = this.generation;
    // 保存乐观更新前的完整列表，失败时逐条精确回滚（不能只还原总数）。
    const prevItems = this.conversationStore.getSnapshot().items;
    const prevUnread = this.conversationStore.getSnapshot().unreadTotal;
    this.conversationStore.set((p) => ({
      ...p,
      unreadTotal: 0,
      items: p.items.map((c) => ({ ...c, unread: 0 })),
    }));
    const key = stableIdempotencyKey(ACTIONS.conversationReadAll, "all");
    try {
      await this.client.call<unknown>(ACTIONS.conversationReadAll, {}, { idempotencyKey: key });
      if (this.isStale(gen)) return;
    } catch (error) {
      if (this.isStale(gen)) return;
      // 失败回滚到乐观前的列表与未读总数，绝不把"全部已读"假成功留在 UI。
      this.conversationStore.set((p) => ({ ...p, items: prevItems, unreadTotal: prevUnread }));
      throw error;
    }
  }

  async getDraft(convId: string): Promise<string> {
    const data = await this.client.call<{ text?: string }>(ACTIONS.draftGet, { conv_id: convId });
    const text = asString(data.text);
    this.conversationStore.set((p) => ({ ...p, drafts: { ...p.drafts, [convId]: text } }));
    return text;
  }

  async saveDraft(convId: string, text: string): Promise<void> {
    const gen = this.generation;
    const key = stableIdempotencyKey(ACTIONS.draftSave, convId, text);
    await this.client.call<unknown>(ACTIONS.draftSave, { conv_id: convId, text }, { idempotencyKey: key });
    if (this.isStale(gen)) return;
    this.conversationStore.set((p) => ({ ...p, drafts: { ...p.drafts, [convId]: text } }));
  }

  async clearDraft(convId: string): Promise<void> {
    const gen = this.generation;
    const key = stableIdempotencyKey(ACTIONS.draftClear, convId);
    await this.client.call<unknown>(ACTIONS.draftClear, { conv_id: convId }, { idempotencyKey: key });
    if (this.isStale(gen)) return;
    this.conversationStore.set((p) => {
      const drafts = { ...p.drafts };
      delete drafts[convId];
      return { ...p, drafts };
    });
  }

  async ensureConversation(peerUserId: string): Promise<Conversation> {
    const data = await this.client.call<unknown>(ACTIONS.conversationEnsure, { user_id: peerUserId });
    const conv = normalizeConversation(data);
    this.conversationStore.set((p) => ({
      ...p,
      items: p.items.some((c) => c.conv_id === conv.conv_id)
        ? p.items.map((c) => (c.conv_id === conv.conv_id ? conv : c))
        : [conv, ...p.items],
    }));
    return conv;
  }

  /* ---------------- message 域 ---------------- */

  selectMessageConversation(convId: string): void {
    this.messageStore.set((p) => ({ ...p, activeConvId: convId }));
  }

  async pageMessages(convId: string, before?: string | number | null): Promise<ChatMessage[]> {
    const gen = this.generation;
    this.messageStore.set((p) => ({ ...p, activeConvId: convId, loading: true, error: null }));
    try {
      const data = await this.client.call<{ items?: unknown[]; next_cursor?: unknown; has_more?: boolean }>(
        ACTIONS.messagesPage,
        { conv_id: convId, limit: 30, before: before ?? null },
      );
      if (this.isStale(gen)) return [];
      const items = (Array.isArray(data.items) ? data.items : []).map(normalizeMessage);
      this.messageStore.set((p) => {
        const existing = p.byConv[convId] ?? [];
        const merged = mergeMessages(existing, items);
        return {
          ...p,
          activeConvId: convId,
          byConv: { ...p.byConv, [convId]: merged },
          nextCursor: { ...p.nextCursor, [convId]: data.next_cursor != null ? String(data.next_cursor) : null },
          hasMore: { ...p.hasMore, [convId]: asBool(data.has_more) },
          loading: false,
          error: null,
        };
      });
      return items;
    } catch (error) {
      if (this.isStale(gen)) return [];
      const se = error instanceof ServiceError ? error : new ServiceError({ code: "UNKNOWN", message: String(error), actionId: ACTIONS.messagesPage, requestId: "local" });
      this.messageStore.set((p) => ({ ...p, loading: false, error: se }));
      throw se;
    }
  }

  async sendMessage(
    convId: string,
    body: MessageBody,
    opts?: { clientMsgId?: string; idempotencyKey?: string },
  ): Promise<ChatMessage> {
    const gen = this.generation;
    const clientMsgId = opts?.clientMsgId ?? this.uuid();
    // 同一逻辑消息的幂等键：action + conv + clientMsgId；重试复用，绝不每次换 key。
    const idempotencyKey = opts?.idempotencyKey ?? stableIdempotencyKey(ACTIONS.messageSend, convId, clientMsgId);
    const pending: ChatMessage = {
      msg_id: `local-${clientMsgId}`,
      client_msg_id: clientMsgId,
      conv_id: convId,
      sender: { user_id: this.authStore.getSnapshot().account?.user_id ?? "me", name: "我" },
      direction: "out",
      body,
      state: "PENDING",
      created_at_ms: new Date(this.now()).toISOString(),
      idempotency_key: idempotencyKey,
    };
    this.appendMessage(pending);
    return this.executeSend(gen, convId, pending, clientMsgId, idempotencyKey);
  }

  /**
   * 发送/重试共用的在途执行：只做 call + 状态替换，**不**再 append（重试时消息已在列表里，
   * 否则会产生两条同 client_msg_id 的乐观项）。成功按服务端 state 落 SENT/PENDING，
   * 失败落 FAILED 并保留重试入口；旧代次响应直接丢弃。
   */
  private async executeSend(
    gen: number,
    convId: string,
    base: ChatMessage,
    clientMsgId: string,
    idempotencyKey: string,
  ): Promise<ChatMessage> {
    try {
      const data = await this.client.call<{ msg_id?: string; client_msg_id?: string; state?: string }>(
        ACTIONS.messageSend,
        { conv_id: convId, body: base.body, client_msg_id: clientMsgId },
        { idempotencyKey },
      );
      if (this.isStale(gen)) return base;
      const accepted = data.state === "SERVER_ACCEPTED";
      const sent: ChatMessage = {
        ...base,
        msg_id: data.msg_id || base.msg_id,
        state: accepted ? "SENT" : "PENDING", // LOCAL_QUEUED 仍在排队，绝不冒充已发送
        error: null,
      };
      this.replaceMessageByClientId(convId, clientMsgId, sent);
      return sent;
    } catch (error) {
      if (this.isStale(gen)) return base;
      const se = error instanceof ServiceError ? error : new ServiceError({ code: "UNKNOWN", message: String(error), actionId: ACTIONS.messageSend, requestId: "local" });
      // 失败落 FAILED 并保留 idempotency_key / client_msg_id，重试入口可用；绝不显示已发送。
      this.replaceMessageByClientId(convId, clientMsgId, { ...base, state: "FAILED", error: se });
      throw se;
    }
  }

  /** 失败消息重试：复用原 client_msg_id 与幂等键，重新走 messaging.send（服务端去重）。 */
  async retrySend(convId: string, clientMsgId: string): Promise<ChatMessage> {
    const existing = (this.messageStore.getSnapshot().byConv[convId] ?? []).find(
      (m) => m.client_msg_id === clientMsgId,
    );
    if (!existing) {
      throw new ServiceError({ code: "VALIDATION", message: "找不到待重试的消息", actionId: ACTIONS.messageRetry, requestId: "local" });
    }
    const key = existing.idempotency_key ?? stableIdempotencyKey(ACTIONS.messageSend, convId, clientMsgId);
    const gen = this.generation;
    const retrying: ChatMessage = { ...existing, state: "PENDING", error: null, idempotency_key: key };
    this.replaceMessageByClientId(convId, clientMsgId, retrying);
    return this.executeSend(gen, convId, retrying, clientMsgId, key);
  }

  /** 服务端 outbox 重排队（已有服务端 msg_id 的 LOCAL_QUEUED 消息）。 */
  async retryServerMessage(msgId: string): Promise<void> {
    const gen = this.generation;
    const key = stableIdempotencyKey(ACTIONS.messageRetry, msgId);
    await this.client.call<unknown>(ACTIONS.messageRetry, { msg_id: msgId }, { idempotencyKey: key });
    if (this.isStale(gen)) return;
  }

  async recallMessage(convId: string, msgId: string): Promise<void> {
    const gen = this.generation;
    const key = stableIdempotencyKey(ACTIONS.messageRecall, convId, msgId);
    await this.client.call<unknown>(ACTIONS.messageRecall, { conv_id: convId, msg_id: msgId }, { idempotencyKey: key });
    if (this.isStale(gen)) return;
    this.messageStore.set((p) => ({
      ...p,
      byConv: {
        ...p.byConv,
        [convId]: (p.byConv[convId] ?? []).map((m) =>
          m.msg_id === msgId ? { ...m, state: "RECALLED" as MessageSendState } : m,
        ),
      },
    }));
  }

  async forwardMessage(fromConvId: string, msgIds: string[], targetConvIds: string[]): Promise<number> {
    const gen = this.generation;
    const key = stableIdempotencyKey(ACTIONS.messageForward, fromConvId, msgIds.join(","), targetConvIds.join(","));
    const data = await this.client.call<{ created?: number }>(
      ACTIONS.messageForward,
      { from_conv_id: fromConvId, msg_ids: msgIds, target_conv_ids: targetConvIds },
      { idempotencyKey: key },
    );
    if (this.isStale(gen)) return 0;
    return asNumber(data.created);
  }

  async markMessageRead(convId: string): Promise<void> {
    const gen = this.generation;
    const key = stableIdempotencyKey(ACTIONS.messageRead, convId);
    await this.client.call<unknown>(ACTIONS.messageRead, { conv_id: convId }, { idempotencyKey: key });
    if (this.isStale(gen)) return;
    this.conversationStore.set((p) => ({
      ...p,
      unreadTotal: Math.max(0, p.unreadTotal - (p.items.find((c) => c.conv_id === convId)?.unread ?? 0)),
      items: p.items.map((c) => (c.conv_id === convId ? { ...c, unread: 0 } : c)),
    }));
  }

  private appendMessage(message: ChatMessage): void {
    this.messageStore.set((p) => ({
      ...p,
      byConv: { ...p.byConv, [message.conv_id]: [...(p.byConv[message.conv_id] ?? []), message] },
    }));
  }

  private replaceMessageByClientId(convId: string, clientMsgId: string, next: ChatMessage): void {
    this.messageStore.set((p) => ({
      ...p,
      byConv: {
        ...p.byConv,
        [convId]: (p.byConv[convId] ?? []).map((m) =>
          m.client_msg_id === clientMsgId || m.msg_id === next.msg_id ? next : m,
        ),
      },
    }));
  }

  /* ---------------- contact 域 ---------------- */

  async listContacts(query?: string, star?: boolean, tag?: string): Promise<Contact[]> {
    const gen = this.generation;
    this.contactStore.set((p) => ({ ...p, loading: true, error: null }));
    try {
      const data = await this.client.call<{ items?: unknown[]; tags?: unknown[] }>(ACTIONS.relationsList, {
        query: query ?? "",
        star: star ?? false,
        tag: tag ?? "",
      });
      if (this.isStale(gen)) return [];
      const items = (Array.isArray(data.items) ? data.items : []).map(normalizeContact);
      const tags = Array.isArray(data.tags) ? data.tags.map((t) => asString(t)).filter(Boolean) : [];
      this.contactStore.set((p) => ({ ...p, items, tags, loading: false, loaded: true, error: null }));
      return items;
    } catch (error) {
      if (this.isStale(gen)) return [];
      const se = error instanceof ServiceError ? error : new ServiceError({ code: "UNKNOWN", message: String(error), actionId: ACTIONS.relationsList, requestId: "local" });
      this.contactStore.set((p) => ({ ...p, loading: false, error: se }));
      throw se;
    }
  }

  async listIncomingRequests(): Promise<FriendRequest[]> {
    const gen = this.generation;
    this.contactStore.set((p) => ({ ...p, loading: true, error: null }));
    try {
      const data = await this.client.call<unknown>(ACTIONS.requestsIncoming, {});
      if (this.isStale(gen)) return [];
      const rows = Array.isArray(data) ? data : [];
      const requests = rows.map(normalizeFriendRequest);
      this.contactStore.set((p) => ({ ...p, requests, loading: false, loaded: true, error: null }));
      return requests;
    } catch (error) {
      if (this.isStale(gen)) return [];
      const se = error instanceof ServiceError ? error : new ServiceError({ code: "UNKNOWN", message: String(error), actionId: ACTIONS.requestsIncoming, requestId: "local" });
      this.contactStore.set((p) => ({ ...p, loading: false, error: se }));
      throw se;
    }
  }

  async sendFriendRequest(userId: string, message: string): Promise<void> {
    const gen = this.generation;
    const key = stableIdempotencyKey(ACTIONS.requestSend, userId);
    await this.client.call<unknown>(ACTIONS.requestSend, { user_id: userId, message }, { idempotencyKey: key });
    if (this.isStale(gen)) return;
  }

  async acceptFriendRequest(requestId: string): Promise<void> {
    const gen = this.generation;
    const key = stableIdempotencyKey(ACTIONS.requestAccept, requestId);
    await this.client.call<unknown>(ACTIONS.requestAccept, { request_id: requestId }, { idempotencyKey: key });
    if (this.isStale(gen)) return;
    this.contactStore.set((p) => ({ ...p, requests: p.requests.filter((r) => r.request_id !== requestId) }));
  }

  async declineFriendRequest(requestId: string): Promise<void> {
    const gen = this.generation;
    const key = stableIdempotencyKey(ACTIONS.requestDecline, requestId);
    await this.client.call<unknown>(ACTIONS.requestDecline, { request_id: requestId }, { idempotencyKey: key });
    if (this.isStale(gen)) return;
    this.contactStore.set((p) => ({ ...p, requests: p.requests.filter((r) => r.request_id !== requestId) }));
  }

  async blockContact(userId: string): Promise<void> {
    const gen = this.generation;
    const key = stableIdempotencyKey(ACTIONS.relationBlock, userId);
    // `blocked: true` 是必须的：桥对缺失该字段按 false 处理，会走 DELETE（取消拉黑），
    // 语义正好相反。这里显式带上，测试用 `relations.block.blocked === true` 守住。
    await this.client.call<unknown>(
      ACTIONS.relationBlock,
      { user_id: userId, blocked: true },
      { idempotencyKey: key },
    );
    if (this.isStale(gen)) return;
    this.contactStore.set((p) => ({
      ...p,
      items: p.items.map((c) => (c.user_id === userId ? { ...c, blocked: true } : c)),
    }));
  }

  /**
   * 星标/取消星标（relations.star.set）。桥把 star 写进本地 contact_meta 并回传
   * 该联系人投影；这里先乐观改快照，失败精确回滚到旧 star，绝不假成功。
   */
  async setContactStar(userId: string, star: boolean): Promise<Contact> {
    const gen = this.generation;
    const prev = this.contactStore.getSnapshot().items.find((c) => c.user_id === userId);
    this.contactStore.set((p) => ({
      ...p,
      items: p.items.map((c) => (c.user_id === userId ? { ...c, star } : c)),
    }));
    const key = stableIdempotencyKey(ACTIONS.relationStar, userId, star);
    try {
      const data = await this.client.call<unknown>(
        ACTIONS.relationStar,
        { user_id: userId, star },
        { idempotencyKey: key },
      );
      if (this.isStale(gen)) {
        return prev ?? { user_id: userId, name: userId, tags: [], star, online: false, blocked: false };
      }
      const updated = normalizeContact(data);
      this.contactStore.set((p) => ({
        ...p,
        items: p.items.some((c) => c.user_id === userId)
          ? p.items.map((c) => (c.user_id === userId ? { ...c, ...updated } : c))
          : [...p.items, updated],
      }));
      return updated;
    } catch (error) {
      if (this.isStale(gen)) throw error;
      this.contactStore.set((p) => ({
        ...p,
        items: p.items.map((c) =>
          c.user_id === userId ? { ...c, star: prev?.star ?? !star } : c,
        ),
      }));
      throw error;
    }
  }

  /** 联系人资料（relations.profile）：昵称/头像/签名/备注；签名服务端未下发时为空串。 */
  async getContactProfile(userId: string): Promise<ContactProfile> {
    const gen = this.generation;
    const data = await this.client.call<unknown>(ACTIONS.relationProfile, { user_id: userId });
    if (this.isStale(gen)) {
      return { user_id: userId, name: userId, avatar: "", signature: "", note: "", common_groups: [] };
    }
    return normalizeContactProfile(data, userId);
  }

  /**
   * 备注编辑（relations.note.set → PUT /api/friends/{id}/remark）。
   * 桥成功回 {user_id, note}；列表 name 投影来自 remark，故乐观同步列表名，
   * 失败回滚旧名。详情页备注本地态由组件在成功后更新。
   */
  async setContactNote(userId: string, note: string): Promise<void> {
    const gen = this.generation;
    const prev = this.contactStore.getSnapshot().items.find((c) => c.user_id === userId);
    const optimisticName = note.trim() || userId;
    this.contactStore.set((p) => ({
      ...p,
      items: p.items.map((c) => (c.user_id === userId ? { ...c, name: optimisticName } : c)),
    }));
    const key = stableIdempotencyKey(ACTIONS.relationNote, userId);
    try {
      await this.client.call<unknown>(
        ACTIONS.relationNote,
        { user_id: userId, note },
        { idempotencyKey: key },
      );
      if (this.isStale(gen)) return;
    } catch (error) {
      if (this.isStale(gen)) throw error;
      this.contactStore.set((p) => ({
        ...p,
        items: p.items.map((c) => (c.user_id === userId ? { ...c, name: prev?.name ?? userId } : c)),
      }));
      throw error;
    }
  }

  /** 共同群（relations.common_groups）：桥遍历我的群并核对成员，返回 [{group_id,name}]。 */
  async listCommonGroups(userId: string): Promise<CommonGroup[]> {
    const gen = this.generation;
    const data = await this.client.call<unknown>(ACTIONS.commonGroups, { user_id: userId });
    if (this.isStale(gen)) return [];
    return Array.isArray(data) ? data.map(normalizeCommonGroup).filter((g) => g.group_id) : [];
  }

  /* ---------------- settings 域 ---------------- */

  async getPreferences(): Promise<Preferences> {
    const gen = this.generation;
    this.settingsStore.set((p) => ({ ...p, loading: true, error: null }));
    try {
      const data = await this.client.call<unknown>(ACTIONS.preferencesGet, {});
      if (this.isStale(gen)) return {};
      const preferences = normalizePreferences(data);
      this.settingsStore.set((p) => ({ ...p, preferences, loading: false, error: null }));
      return preferences;
    } catch (error) {
      if (this.isStale(gen)) return {};
      const se = error instanceof ServiceError ? error : new ServiceError({ code: "UNKNOWN", message: String(error), actionId: ACTIONS.preferencesGet, requestId: "local" });
      this.settingsStore.set((p) => ({ ...p, loading: false, error: se }));
      throw se;
    }
  }

  async setPreferences(patch: Record<string, unknown>): Promise<Preferences> {
    const gen = this.generation;
    const prev = this.settingsStore.getSnapshot().preferences ?? {};
    // 乐观合并；失败回滚到旧偏好。
    this.settingsStore.set((p) => ({ ...p, preferences: { ...prev, ...patch } }));
    const patchKey = Object.keys(patch).sort().map((k) => `${k}=${String(patch[k])}`).join("&");
    const key = stableIdempotencyKey(ACTIONS.preferencesSet, patchKey);
    try {
      const data = await this.client.call<unknown>(ACTIONS.preferencesSet, { patch }, { idempotencyKey: key });
      if (this.isStale(gen)) return prev;
      const next = normalizePreferences(data);
      this.settingsStore.set((p) => ({ ...p, preferences: next, error: null }));
      return next;
    } catch (error) {
      if (this.isStale(gen)) return prev;
      this.settingsStore.set((p) => ({ ...p, preferences: prev })); // 回滚
      throw error;
    }
  }

  async getServerConfig(): Promise<ServerConfig> {
    const gen = this.generation;
    this.settingsStore.set((p) => ({ ...p, loading: true, error: null }));
    try {
      const data = await this.client.call<unknown>(ACTIONS.serverConfigGet, {});
      if (this.isStale(gen)) return { base_url: "" };
      const config = normalizeServerConfig(data);
      this.settingsStore.set((p) => ({ ...p, serverConfig: config, loading: false, error: null }));
      return config;
    } catch (error) {
      if (this.isStale(gen)) return { base_url: "" };
      const se = error instanceof ServiceError ? error : new ServiceError({ code: "UNKNOWN", message: String(error), actionId: ACTIONS.serverConfigGet, requestId: "local" });
      this.settingsStore.set((p) => ({ ...p, loading: false, error: se }));
      throw se;
    }
  }

  async setServerConfig(baseUrl: string): Promise<ServerConfig> {
    const gen = this.generation;
    const key = stableIdempotencyKey(ACTIONS.serverConfigSet, baseUrl);
    const data = await this.client.call<unknown>(ACTIONS.serverConfigSet, { base_url: baseUrl }, { idempotencyKey: key });
    if (this.isStale(gen)) return { base_url: baseUrl };
    const config = normalizeServerConfig(data);
    this.settingsStore.set((p) => ({ ...p, serverConfig: config }));
    return config;
  }

  /* ---------------- 订阅 / 游标 / 重连 ---------------- */

  /** 启动事件订阅（幂等）。scope 缺省用当前账号；游标持久化复用 shell/cursor-store。 */
  startEvents(scope?: { serverBaseUrl?: string | null; accountId?: string | null }): void {
    if (this.coordinator) return;
    const accountId = scope?.accountId ?? this.authStore.getSnapshot().account?.user_id ?? null;
    this.coordinator = new ResumeCoordinator(
      this.client,
      { serverBaseUrl: scope?.serverBaseUrl ?? null, accountId },
      {
        onEvent: (event) => this.handleEvent(event),
        onResume: (ack) => {
          this.resumeStore.set((p) => ({
            ...p,
            status: "subscribed",
            cursor: ack.cursor,
            head: ack.head,
            reason: null,
            refetch: [],
          }));
        },
        onGap: (ctx: ResumeGapContext) => {
          this.resumeStore.set((p) => ({
            ...p,
            status: "gap",
            cursor: ctx.ack.cursor,
            head: ctx.ack.head,
            reason: ctx.reason,
            refetch: [...ctx.refetch],
          }));
          void this.refetch(ctx.refetch);
        },
        onUnavailable: (result) => {
          this.resumeStore.set((p) => ({ ...p, status: "unavailable", reason: result.code }));
          // 续订未知：保守全量重拉工作区四格，不伪造 gap:false。
          void this.refetch([
            ACTIONS.conversationsList,
            ACTIONS.relationsList,
            ACTIONS.requestsIncoming,
            ACTIONS.preferencesGet,
          ]);
        },
      },
    );
    this.coordinator.start();
  }

  stopEvents(): void {
    this.coordinator?.stop();
    this.coordinator = null;
    this.resumeStore.set((p) => ({ ...p, status: "idle" }));
  }

  /** gap 时按桥给的 refetch action 清单重拉对应投影；未知 action 只记录不臆造参数。 */
  async refetch(actionIds: string[]): Promise<void> {
    const tasks: Array<Promise<unknown>> = [];
    for (const id of actionIds) {
      switch (id) {
        case ACTIONS.conversationsList:
          tasks.push(this.listConversations().catch(() => undefined));
          break;
        case ACTIONS.relationsList:
          tasks.push(this.listContacts().catch(() => undefined));
          break;
        case ACTIONS.requestsIncoming:
          tasks.push(this.listIncomingRequests().catch(() => undefined));
          break;
        case ACTIONS.preferencesGet:
          tasks.push(this.getPreferences().catch(() => undefined));
          break;
        case ACTIONS.messagesPage: {
          const active = this.messageStore.getSnapshot().activeConvId;
          if (active) tasks.push(this.pageMessages(active).catch(() => undefined));
          break;
        }
        default:
          // 其它域（钱包/通话/视频等）由对应页面自行订阅，service 不臆造参数。
          break;
      }
    }
    await Promise.allSettled(tasks);
  }

  /** 事件路由：只更新本服务拥有的五域投影；畸形事件不炸订阅。 */
  private handleEvent(event: EventEnvelope): void {
    try {
      const payload = asRecord(event.payload);
      switch (event.event_type) {
        case "message.created": {
          const msg = normalizeMessage(event.payload);
          if (msg.conv_id) this.appendMessage(msg);
          break;
        }
        case "conversation.upsert": {
          const conv = normalizeConversation(event.payload);
          if (!conv.conv_id) break;
          this.conversationStore.set((p) => ({
            ...p,
            items: p.items.some((c) => c.conv_id === conv.conv_id)
              ? p.items.map((c) => (c.conv_id === conv.conv_id ? { ...c, ...conv } : c))
              : [conv, ...p.items],
          }));
          break;
        }
        case "unread.updated": {
          const total = asNumber(payload.total);
          this.conversationStore.set((p) => ({ ...p, unreadTotal: total }));
          break;
        }
        case "session.state":
          this.applyProjection(event.payload);
          break;
        case "qr.state": {
          const r = asRecord(event.payload);
          const challengeId = asString(r.challenge_id, asString(r.ticket_id));
          if (challengeId) {
            this.authStore.set((p) => ({
              ...p,
              qr: { challenge_id: challengeId, state: asString(r.state, p.qr?.state ?? "WAITING"), raw: event.payload },
            }));
          }
          break;
        }
        case "preferences.updated":
          this.settingsStore.set((p) => ({ ...p, preferences: normalizePreferences(event.payload) }));
          break;
        default:
          // 未登记事件类型：忽略但不报错（前向兼容桥新增事件）。
          break;
      }
    } catch (err) {
      // 单条畸形事件不得中断事件流（保留事件循环存活），但不许空体吞错：
      // 留一条带事件类型与根因的可观测告警，真实问题由测试与 E2E 覆盖。
      console.warn(`[app-service] 处理 core 事件失败，跳过该条（${event.event_type}）：`, err);
    }
  }
}

/* ============================== 域动作接口（供契约文档/React 消费） ============================== */

export interface AuthActions {
  restore(): Promise<void>;
  refreshProjection(): Promise<void>;
  login(username: string, password: string): Promise<void>;
  register(username: string, password: string): Promise<void>;
  startQrLogin(): Promise<QrChallenge>;
  pollQr(challengeId?: string): Promise<QrChallenge | null>;
  cancelQrLogin(challengeId?: string): Promise<void>;
  lock(): Promise<void>;
  unlock(password: string): Promise<void>;
  logout(): Promise<void>;
}

export interface ConversationActions {
  list(filter?: ConversationFilter, query?: string): Promise<Conversation[]>;
  select(id: string | null): void;
  setFilter(filter: ConversationFilter): void;
  setQuery(query: string): void;
  setPinned(convId: string, value: boolean): Promise<void>;
  setMuted(convId: string, value: boolean): Promise<void>;
  readAll(): Promise<void>;
  getDraft(convId: string): Promise<string>;
  saveDraft(convId: string, text: string): Promise<void>;
  clearDraft(convId: string): Promise<void>;
  ensure(peerUserId: string): Promise<Conversation>;
}

export interface MessageActions {
  page(convId: string, before?: string | number | null): Promise<ChatMessage[]>;
  select(convId: string): void;
  send(convId: string, body: MessageBody, opts?: { clientMsgId?: string; idempotencyKey?: string }): Promise<ChatMessage>;
  retrySend(convId: string, clientMsgId: string): Promise<ChatMessage>;
  retryServer(msgId: string): Promise<void>;
  recall(convId: string, msgId: string): Promise<void>;
  forward(fromConvId: string, msgIds: string[], targetConvIds: string[]): Promise<number>;
  markRead(convId: string): Promise<void>;
}

export interface ContactActions {
  list(query?: string, star?: boolean, tag?: string): Promise<Contact[]>;
  incomingRequests(): Promise<FriendRequest[]>;
  sendRequest(userId: string, message: string): Promise<void>;
  acceptRequest(requestId: string): Promise<void>;
  declineRequest(requestId: string): Promise<void>;
  block(userId: string): Promise<void>;
  /** 星标/取消星标（relations.star.set）；失败回滚快照并抛错。 */
  setStar(userId: string, star: boolean): Promise<Contact>;
  /** 联系人资料（relations.profile）。 */
  getProfile(userId: string): Promise<ContactProfile>;
  /** 编辑备注（relations.note.set）；失败回滚列表名并抛错。 */
  setNote(userId: string, note: string): Promise<void>;
  /** 共同群列表（relations.common_groups）。 */
  commonGroups(userId: string): Promise<CommonGroup[]>;
}

export interface SettingsActions {
  getPreferences(): Promise<Preferences>;
  setPreferences(patch: Record<string, unknown>): Promise<Preferences>;
  getServerConfig(): Promise<ServerConfig>;
  setServerConfig(baseUrl: string): Promise<ServerConfig>;
}

/* ============================== 工具 ============================== */

/** 按 msg_id/client_msg_id 合并消息，去重并保持时间顺序（新消息追加到末尾）。 */
function mergeMessages(existing: ChatMessage[], incoming: ChatMessage[]): ChatMessage[] {
  const map = new Map<string, ChatMessage>();
  for (const m of existing) {
    const key = m.msg_id || m.client_msg_id || "";
    if (key) map.set(key, m);
  }
  for (const m of incoming) {
    const key = m.msg_id || m.client_msg_id || "";
    if (!key) continue;
    const prev = map.get(key);
    map.set(key, prev ? { ...prev, ...m } : m);
  }
  return Array.from(map.values());
}

/** 工厂入口：测试注入 fake CoreClient；生产用 singleton.ts 的懒加载单例。 */
export function createAppService(deps: CreateAppServiceDeps): DesktopAppService {
  return new DesktopAppService(deps);
}

/* ===========================================================================
 * r42/a1 追加：群能力 / 桌面平台 / 存储 / app 信息的桥方法（纯追加，不改既有五域）。
 *
 * 约定：
 * - 只做 action 映射与响应类型收敛；NOT_IMPLEMENTED 由桥以 ServiceError 抛出，
 *   UI 捕获后渲染禁用态 + 人话原因，绝不本地伪造成功。
 * - 写操作带确定性幂等键（stableIdempotencyKey），重试复用同一 key。
 * - 页面可直接 `createWinBridgeApi(getWinCoreClient())` 使用，无需改动 barrel。
 * =========================================================================== */

export interface WinGroupMember {
  user_id: string;
  name: string;
  role: string;
  /** 我在本群的备注（服务端 MemberRow.my_remark）。 */
  my_remark: string;
  joined_at_ms: string;
}

export interface WinGroupAnnouncement {
  group_id: string;
  exists: boolean;
  text: string | null;
  media_id: string | null;
  updated_at_ms: string | null;
}

export interface WinGroupSettings {
  group_id: string;
  name: string;
  owner_uid: string;
  my_role: string;
  visibility: string;
  dissolved: boolean;
  announcement: WinGroupAnnouncement | null;
  all_muted: boolean | null;
  /** 服务端无 GET approval 读接口，恒为 null，join_approval_readable=false。 */
  join_approval: boolean | null;
  join_approval_readable: boolean;
  writable: Record<string, boolean>;
}

export interface WinStorageStatus {
  data_dir?: string;
  cache_dir?: string;
  db_path?: string;
  cache_bytes: number;
  media_bytes: number;
  message_bytes: number;
  total_bytes: number;
  writable: boolean;
  storage: string;
}

export interface WinStorageLocation {
  path?: string;
  exists: boolean;
  writable: boolean;
  cache_dir?: string;
  db_path?: string;
  message_bytes: number;
}

export interface WinAppInfo {
  name: string;
  version: string;
  platform: string;
  arch: string;
  build_profile: string;
  commit: string;
  built_at: string;
}

export interface WinUpdateCheck {
  current: string;
  latest: string;
  available: boolean;
  download_url: string;
}

export interface WinAutostartStatus {
  enabled: boolean;
  supported: boolean;
  mechanism?: string;
  artifact?: string;
}

/**
 * 群 / 平台 / 存储 / app 桥能力集合。方法名与 Rust `core_bridge` action 一一对应；
 * 任何"接不了"的能力（群二维码、应用内更新）桥会抛 NOT_IMPLEMENTED，调用方负责展示原因。
 */
export class WinBridgeApi {
  constructor(private readonly client: CoreClient) {}

  private call<T>(
    action: Parameters<CoreClient["call"]>[0],
    params?: Record<string, unknown>,
    idemSeed?: string,
  ): Promise<T> {
    return this.client.call<T>(
      action,
      params ?? {},
      idemSeed ? { idempotencyKey: stableIdempotencyKey(action, idemSeed) } : undefined,
    );
  }

  // ---- 群能力 ----

  groupMembers(groupId: string): Promise<{
    group_id: string;
    name: string;
    owner_uid: string;
    visibility: string;
    my_role: string;
    members: WinGroupMember[];
  }> {
    return this.call(ACTIONS.groupMembers, { group_id: groupId });
  }

  /** 拉人入群（POST /api/groups/{id}/members）。 */
  groupMemberAdd(groupId: string, userIds: string[]): Promise<{ group_id: string; added: number }> {
    return this.call(
      ACTIONS.groupMemberAdd,
      { group_id: groupId, user_ids: userIds },
      `member-add:${groupId}:${userIds.join(",")}`,
    );
  }

  /** 移除群成员（DELETE /api/groups/{id}/members/{uid}，与 group.kick 同路由）。 */
  groupMemberRemove(groupId: string, userId: string): Promise<{ group_id: string; removed: string }> {
    return this.call(
      ACTIONS.groupMemberRemove,
      { group_id: groupId, user_id: userId },
      `member-remove:${groupId}:${userId}`,
    );
  }

  groupAnnouncementGet(groupId: string): Promise<WinGroupAnnouncement> {
    return this.call(ACTIONS.groupAnnouncementGet, { group_id: groupId });
  }

  groupAnnouncementSet(
    groupId: string,
    text: string,
    mediaId?: string,
  ): Promise<{ group_id: string; text: string; updated: boolean }> {
    return this.call(
      ACTIONS.groupAnnouncementSet,
      { group_id: groupId, text, media_id: mediaId ?? "" },
      `announcement-set:${groupId}:${text.slice(0, 64)}`,
    );
  }

  /** 我在本群的备注（PUT /api/groups/{id}/remark-mine）；空串表示清空。 */
  groupRemarkSet(groupId: string, remark: string): Promise<{ group_id: string; remark: string }> {
    return this.call(
      ACTIONS.groupRemarkSet,
      { group_id: groupId, remark },
      `remark-set:${groupId}`,
    );
  }

  /** 群二维码：服务端无来源，桥抛 NOT_IMPLEMENTED（UI 应直接渲染禁用态，不必调用）。 */
  groupQrGet(groupId: string): Promise<never> {
    return this.call(ACTIONS.groupQrGet, { group_id: groupId });
  }

  groupSettingsGet(groupId: string): Promise<WinGroupSettings> {
    return this.call(ACTIONS.groupSettingsGet, { group_id: groupId });
  }

  /**
   * 群设置写：仅服务端真支持的字段可点 —— join_approval / all_muted / visibility。
   * 传 `name` 会被桥以 NOT_IMPLEMENTED 拒绝（服务端无群改名路由）。
   */
  groupSettingsSet(
    groupId: string,
    patch: { join_approval?: boolean; all_muted?: boolean; visibility?: string },
  ): Promise<{ group_id: string; updated: string[] }> {
    return this.call(
      ACTIONS.groupSettings,
      { group_id: groupId, ...patch },
      `settings-set:${groupId}:${JSON.stringify(patch)}`,
    );
  }

  // ---- 存储 ----

  storageStatus(): Promise<WinStorageStatus> {
    return this.call(ACTIONS.storageStatus);
  }

  storageLocation(): Promise<WinStorageLocation> {
    return this.call(ACTIONS.storageLocation);
  }

  storageCacheClear(): Promise<{
    freed_bytes: number;
    cleared: string[];
    cache_dir: string;
    kept: string[];
    note: string;
  }> {
    return this.call(ACTIONS.cacheClear, {}, "cache-clear");
  }

  // ---- app ----

  appInfo(): Promise<WinAppInfo> {
    return this.call(ACTIONS.appInfo);
  }

  /** 应用内更新：无 updater 插件/发布源时桥抛 NOT_IMPLEMENTED，不做静默下载安装。 */
  appUpdateCheck(): Promise<WinUpdateCheck> {
    return this.call(ACTIONS.appUpdateCheck);
  }

  // ---- 桌面平台 ----

  autostartGet(): Promise<WinAutostartStatus> {
    return this.call(ACTIONS.platformAutostartGet);
  }

  autostartSet(enabled: boolean): Promise<{ enabled: boolean }> {
    return this.call(
      ACTIONS.platformAutostartSet,
      { enabled },
      `autostart-set:${enabled}`,
    );
  }

  notificationShow(title: string, body = ""): Promise<{ shown: boolean }> {
    return this.call(ACTIONS.platformNotificationShow, { title, body });
  }

  /**
   * 注册系统级全局快捷键（tauri-plugin-global-shortcut）。
   * accelerator 形如 "CmdOrCtrl+Shift+K"；冲突/非法时桥返回错误（ServiceError），
   * 调用方必须回显错误，不得在失败时把 UI 标成“已注册”。
   */
  shortcutRegister(accelerator: string): Promise<{ registered: boolean }> {
    return this.call(
      ACTIONS.platformShortcutRegister,
      { accelerator },
      `shortcut-register:${accelerator}`,
    );
  }

  /** 注销系统级全局快捷键；未注册时桥可能返回错误，调用方按失败回显。 */
  shortcutUnregister(accelerator: string): Promise<{ registered: boolean }> {
    return this.call(
      ACTIONS.platformShortcutUnregister,
      { accelerator },
      `shortcut-unregister:${accelerator}`,
    );
  }

  // ---- 本地文件（P0：句柄令牌 open→read_chunk→close；Rust 侧授权，前端不拦路径）----

  /** 打开允许根内/对话框授权的文件，返回不透明句柄。 */
  fileOpen(path: string): Promise<WinOpenFileResult> {
    return openFile(this.client, path);
  }

  /** 按句柄分块读取（不再接受 path）。 */
  fileReadChunk(handle: number, offset: number, length: number): Promise<WinFileChunk> {
    return readFileChunk(this.client, handle, offset, length);
  }

  /** 关闭句柄（幂等）。 */
  fileClose(handle: number): Promise<{ handle: number; closed: boolean }> {
    return closeFile(this.client, handle);
  }

  /**
   * 分块读完整个本地文件：内部 open → 循环 read_chunk → close（finally 保证释放）。
   * 调用方不要再直接拼 `platform.file.read_chunk` 的 path 入参。
   */
  readFileChunked(path: string, options?: ReadFileChunkedOptions): Promise<Uint8Array> {
    return readFileChunked(this.client, path, options);
  }
}

/** 工厂入口：页面用 `createWinBridgeApi(getWinCoreClient())` 取得桥方法集合。 */
export function createWinBridgeApi(client: CoreClient): WinBridgeApi {
  return new WinBridgeApi(client);
}
