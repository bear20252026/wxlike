/**
 * win 桌面壳 service 层唯一 barrel。
 * A–E 五个并行代理只允许从 `../service`（或本目录）导入契约，不要绕过本层直接 invoke。
 */
export { ServiceError, mapDomainCode, stableIdempotencyKey, type ServiceErrorCode } from "./errors";
export { createCoreClient, type CoreClient, type CreateCoreClientDeps } from "./core-client";
export {
  createCommerceClient,
  COMMERCE_ACTION,
  asMoney,
  yuanToMinor,
  minorToYuan,
  isPositiveMinor,
  formatMoney,
  newCommerceIdempotencyKey,
  peerUserIdFromConv,
  transferStatusText,
  redpacketStatusText,
  commerceErrorText,
  type Money,
  type WalletBalance,
  type StatementEntry,
  type StatementPage,
  type TransferDraft,
  type Transfer,
  type RedPacket,
  type RedPacketClaim,
  type RedPacketClaimView,
  type RedPacketDetail,
  type CommerceClient,
} from "@service/commerce";
export {
  createCallClient,
  type CallClient,
  type CallParticipant,
  type CallRoomState,
  type CallSignalPage,
  type LiveKitTokenInfo,
} from "@service/call";
export {
  createChannelClient,
  type ChannelClient,
  type ChannelComment,
  type ChannelCommentsPage,
  type ChannelFeedMode,
  type ChannelFeedPage,
  type ChannelVideo,
} from "@service/channel";
export {
  createHistoryClient,
  type HistoryClient,
  type HistoryHit,
  type HistoryJumpWindow,
  type HistorySearchPage,
  type LocalHistoryMessage,
  type LocalHistoryPage,
  type RetentionPolicy,
} from "@service/history";
export {
  createSecurityClient,
  type SecurityClient,
  type SessionInfo,
  type DeviceInfo,
  type SessionList,
  type RevokeOthersResult,
} from "@service/security";
export {
  createSecretClient,
  DEFAULT_POLICY as DEFAULT_SECRET_POLICY,
  type SecretClient,
  type SecretPolicy,
  type SecretSessionStatus,
} from "@service/secret";
export {
  readFileChunked,
  openFile,
  readFileChunk,
  closeFile,
  type ReadFileChunkedOptions,
  type WinFileChunk,
  type WinOpenFileResult,
} from "@service/file-chunk";
export {
  ResumeCoordinator,
  type ResumeCoordinatorSnapshot,
  type ResumeGapContext,
  type ResumeHandlers,
} from "@service/cursor";
export {
  DesktopAppService,
  createAppService,
  type AppServiceSnapshot,
  type AuthState,
  type AuthActions,
  type ConversationState,
  type ConversationActions,
  type Conversation,
  type MessageState,
  type MessageActions,
  type ChatMessage,
  type MessageBody,
  type ContactState,
  type ContactActions,
  type Contact,
  type ContactProfile,
  type CommonGroup,
  type FriendRequest,
  type SettingsState,
  type SettingsActions,
  type Preferences,
  type ServerConfig,
  type ResumeState,
  type Domain,
  type SessionBoundaryReport,
  type CreateAppServiceDeps,
} from "./app-service";
export {
  getDesktopAppService,
  getWinCoreClient,
  getWinBridgeApi,
  getCommerceClient,
  getSecretClient,
  getCallClient,
  getHistoryClient,
  getChannelClient,
  getSecurityClient,
  __resetDesktopAppServiceForTests,
} from "./singleton";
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
export {
  DesktopAppServiceProvider,
  useDesktopAppService,
  useDomainSnapshot,
  useAuth,
  useConversation,
  useMessage,
  useContact,
  useSettings,
  useResume,
} from "./react";
