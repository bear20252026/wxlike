/**
 * DesktopAppService 的领域模型与动作接口类型（React 无关）。
 *
 * 从旧 app-service.ts 巨石中拆出：只放类型，不含运行时逻辑。
 * 运行时实现按域落在 auth-domain / conversation-domain / message-domain /
 * contact-domain / settings-domain / events-domain，装配在 app-service.ts。
 */
import type { ServiceError } from "./errors";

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
  client: import("./core-client").CoreClient;
  /** 可注入时钟（测试固定时间）；默认 Date.now。 */
  now?: () => number;
  /** 可注入 id 生成器（测试固定 client_msg_id）；默认 crypto.randomUUID。 */
  uuid?: () => string;
}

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
  send(
    convId: string,
    body: MessageBody,
    opts?: { clientMsgId?: string; idempotencyKey?: string },
  ): Promise<ChatMessage>;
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
