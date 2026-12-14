/**
 * 各域 controller 共享的运行时上下文：client、时钟、generation 与六个域 store。
 * 装配层（app-service.ts）创建一次，域工厂闭包持有；跨域写（如已读更新未读总数）
 * 直接经 ctx 访问对应 store，避免域之间循环 import。
 */
import type { CoreClient } from "./core-client";
import {
  DomainStore,
  initialAuth,
  initialContact,
  initialConversation,
  initialMessage,
  initialResume,
  initialSettings,
} from "./domain-store";
import type {
  AuthState,
  ContactState,
  ConversationState,
  MessageState,
  ResumeState,
  SessionBoundaryReport,
  SettingsState,
} from "./domain-types";

export interface ServiceContext {
  client: CoreClient;
  now: () => number;
  uuid: () => string;
  /** 会话边界代次；登出/切号/切服务器后 +1，旧代次在途响应一律丢弃。 */
  generation: number;
  /** 登出等域动作触发的全局会话边界（由装配层注入，重置全部域 store 与游标）。 */
  sessionBoundary: (reason: SessionBoundaryReport["reason"]) => void;
  authStore: DomainStore<AuthState>;
  conversationStore: DomainStore<ConversationState>;
  messageStore: DomainStore<MessageState>;
  contactStore: DomainStore<ContactState>;
  settingsStore: DomainStore<SettingsState>;
  resumeStore: DomainStore<ResumeState>;
  isStale(gen: number): boolean;
}

export interface CreateContextDeps {
  client: CoreClient;
  now?: () => number;
  uuid?: () => string;
}

export function createServiceContext(deps: CreateContextDeps): ServiceContext {
  const ctx: ServiceContext = {
    client: deps.client,
    now: deps.now ?? (() => Date.now()),
    uuid:
      deps.uuid ??
      (() =>
        globalThis.crypto?.randomUUID
          ? globalThis.crypto.randomUUID()
          : `id-${Date.now()}-${Math.random().toString(36).slice(2)}`),
    generation: 0,
    sessionBoundary: () => undefined,
    authStore: new DomainStore<AuthState>(initialAuth),
    conversationStore: new DomainStore<ConversationState>(initialConversation),
    messageStore: new DomainStore<MessageState>(initialMessage),
    contactStore: new DomainStore<ContactState>(initialContact),
    settingsStore: new DomainStore<SettingsState>(initialSettings),
    resumeStore: new DomainStore<ResumeState>(initialResume),
    isStale: (gen: number) => gen !== ctx.generation,
  };
  return ctx;
}
