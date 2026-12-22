/**
 * DesktopAppService —— win 桌面壳唯一领域服务的装配层（React 无关）。
 *
 * 本文件只负责把按域拆分的 controller（auth/conversation/message/contact/settings/events）
 * 与六个 DomainStore 组合成 `DesktopAppService`，并 re-export 公共类型，供 barrel
 * `./index.ts` 与既有页面导入。领域实现见同目录 `*-domain.ts` / `win-bridge.ts`。
 *
 * 页面取数唯一姿势：`useDesktopAppService()` / `getDesktopAppService()`；
 * 群/平台/存储等桥能力经 `getWinBridgeApi()`；禁止在 win/pages 直连传输层。
 */
import { createServiceContext, type ServiceContext } from "./context";
import { bindDomain } from "./domain-store";
import {
  initialAuth,
  initialContact,
  initialConversation,
  initialMessage,
  initialResume,
  initialSettings,
} from "./domain-store";
import { createAuthDomain, type AuthDomain } from "./auth-domain";
import { createConversationDomain, type ConversationDomain } from "./conversation-domain";
import { createMessageDomain, type MessageDomain } from "@service/message-domain";
import { createContactDomain, type ContactDomain } from "./contact-domain";
import { createSettingsDomain, type SettingsDomain } from "./settings-domain";
import { createEventsDomain, type EventsDomain } from "./events-domain";
import type {
  AppServiceSnapshot,
  AuthActions,
  AuthState,
  ContactActions,
  ContactState,
  ConversationActions,
  ConversationState,
  CreateAppServiceDeps,
  Domain,
  MessageActions,
  MessageState,
  ResumeState,
  SessionBoundaryReport,
  SettingsActions,
  SettingsState,
} from "./domain-types";

export type {
  AccountInfo,
  AuthPhase,
  AuthState,
  AuthActions,
  QrChallenge,
  Conversation,
  ConversationFilter,
  ConversationState,
  ConversationActions,
  MessageSendState,
  MessageBody,
  ChatMessage,
  MessageState,
  MessageActions,
  Contact,
  FriendRequest,
  ContactProfile,
  CommonGroup,
  ContactState,
  ContactActions,
  Preferences,
  ServerConfig,
  SettingsState,
  SettingsActions,
  ResumeState,
  AppServiceSnapshot,
  Domain,
  SessionBoundaryReport,
  CreateAppServiceDeps,
} from "./domain-types";

export { WinBridgeApi, createWinBridgeApi } from "./win-bridge";
export type {
  WinGroupMember,
  WinGroupAnnouncement,
  WinGroupSettings,
  WinStorageStatus,
  WinStorageLocation,
  WinAppInfo,
  WinUpdateCheck,
  WinAutostartStatus,
} from "./win-bridge";

export class DesktopAppService {
  private readonly ctx: ServiceContext;
  private readonly authDomain: AuthDomain;
  private readonly conversationDomain: ConversationDomain;
  private readonly messageDomain: MessageDomain;
  private readonly contactDomain: ContactDomain;
  private readonly settingsDomain: SettingsDomain;
  private readonly eventsDomain: EventsDomain;

  readonly auth: Domain<AuthState> & AuthActions;
  readonly conversation: Domain<ConversationState> & ConversationActions;
  readonly message: Domain<MessageState> & MessageActions;
  readonly contact: Domain<ContactState> & ContactActions;
  readonly settings: Domain<SettingsState> & SettingsActions;
  readonly resume: Domain<ResumeState>;

  constructor(deps: CreateAppServiceDeps) {
    this.ctx = createServiceContext(deps);
    this.authDomain = createAuthDomain(this.ctx);
    this.conversationDomain = createConversationDomain(this.ctx);
    this.messageDomain = createMessageDomain(this.ctx);
    this.contactDomain = createContactDomain(this.ctx);
    this.settingsDomain = createSettingsDomain(this.ctx);
    this.eventsDomain = createEventsDomain(this.ctx, {
      applyAuthProjection: (raw) => this.authDomain.applyProjection(raw),
      listConversations: () => this.conversationDomain.actions.list(),
      listContacts: () => this.contactDomain.actions.list(),
      listIncomingRequests: () => this.contactDomain.actions.incomingRequests(),
      getPreferences: () => this.settingsDomain.actions.getPreferences(),
      pageActiveMessages: (convId) => this.messageDomain.actions.page(convId),
    });
    this.ctx.sessionBoundary = (reason) => this.beginSessionBoundary(reason);

    this.auth = bindDomain(this.authDomain.store, this.authDomain.actions);
    this.conversation = bindDomain(this.conversationDomain.store, this.conversationDomain.actions);
    this.message = bindDomain(this.messageDomain.store, this.messageDomain.actions);
    this.contact = bindDomain(this.contactDomain.store, this.contactDomain.actions);
    this.settings = bindDomain(this.settingsDomain.store, this.settingsDomain.actions);
    this.resume = {
      snapshot: this.ctx.resumeStore.getSnapshot,
      subscribe: this.ctx.resumeStore.subscribe,
    };
  }

  /** 顶层聚合快照（Node/E2E 用；React 请按域订阅，避免每次渲染新建对象）。 */
  snapshot(): AppServiceSnapshot {
    return {
      generation: this.ctx.generation,
      auth: this.ctx.authStore.getSnapshot(),
      conversation: this.ctx.conversationStore.getSnapshot(),
      message: this.ctx.messageStore.getSnapshot(),
      contact: this.ctx.contactStore.getSnapshot(),
      settings: this.ctx.settingsStore.getSnapshot(),
      resume: this.ctx.resumeStore.getSnapshot(),
    };
  }

  getGeneration(): number {
    return this.ctx.generation;
  }

  /** 顶层登出（测试与既有调用方使用）；实现委托 auth 域，内部完成会话边界。 */
  async logout(): Promise<void> {
    await this.authDomain.actions.logout();
  }

  /** 登出/切号/切服务器/锁定后调用：generation++，清空五域内存态与游标，旧代次在途响应丢弃。 */
  beginSessionBoundary(reason: SessionBoundaryReport["reason"]): SessionBoundaryReport {
    this.ctx.generation += 1;
    this.ctx.authStore.set(() => ({ ...initialAuth }));
    this.ctx.conversationStore.set(() => ({ ...initialConversation }));
    this.ctx.messageStore.set(() => ({ ...initialMessage }));
    this.ctx.contactStore.set(() => ({ ...initialContact }));
    this.ctx.settingsStore.set(() => ({ ...initialSettings }));
    this.ctx.resumeStore.set(() => ({ ...initialResume }));
    this.eventsDomain.resetForBoundary();
    return { reason, generation: this.ctx.generation };
  }

  startEvents(scope?: { serverBaseUrl?: string | null; accountId?: string | null }): void {
    this.eventsDomain.start(scope);
  }

  stopEvents(): void {
    this.eventsDomain.stop();
  }

  async refetch(actionIds: string[]): Promise<void> {
    await this.eventsDomain.refetch(actionIds);
  }
}

/** 工厂入口：测试注入 fake CoreClient；生产用 singleton.ts 的懒加载单例。 */
export function createAppService(deps: CreateAppServiceDeps): DesktopAppService {
  return new DesktopAppService(deps);
}
