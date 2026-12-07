/**
 * G05 内容域 action 面（moment 点星、official 点星、favorite 点星、note 点星、sticker 点星、
 * channel 点星、status 点星、notification 点星）—— 桌面端唯一 action id 出处。
 *
 * 契约：contracts/domains/content/contract.json、favorites/contract.json。
 * 桥侧碎片：ui/src-tauri/src/core_bridge/domains/content.inc（R1 注册路由臂）。
 *
 * 注册协议（desktop-bridge-contract.md 第七节）：
 * - 本文件只在 features/content 内声明 action id 与类型，**不改** shell/core-contract.ts
 *   的 ACTIONS（W1 独占）；
 * - W1 需把 CONTENT_ACTIONS / FAVORITES_ACTIONS 的值登记进 shell ACTIONS 映射；
 * - R1 需在 dispatch.inc::route_for 加 g05_*_router 臂、在 support_state.inc
 *   IMPLEMENTED_ACTIONS 追加清单，并 include 桥碎片；
 * - 服务端挂载（父代理另行注册）：/api/v1/content/actions/* → wxlike_content::http::dispatch，
 *   /api/v1/favorites/actions/* → wxlike_favorites::http::dispatch。
 *
 * 传输：UI → core_dispatch → 桥碎片 POST 动作面 → 服务端 crate。
 * 桥/服务端未注册、播放器/推送/热度源缺失时抛 NOT_IMPLEMENTED，由面板如实展示原因，
 * 绝不回退成假成功或伪造列表。
 */

import { newRequest, type ActionResponse, type CoreHandle } from "../../shell/core-contract";

/** 朋友圈 / 公众号 / 视频号 / 状态 / 通知（content-v1）。 */
export const CONTENT_ACTIONS = {
  // G05-01 朋友圈
  momentPublish: "moment.publish",
  momentDraftSave: "moment.draft.save",
  momentDraftList: "moment.draft.list",
  momentDraftDelete: "moment.draft.delete",
  momentFeed: "moment.feed",
  momentDetail: "moment.detail",
  momentDelete: "moment.delete",
  momentLike: "moment.like",
  momentUnlike: "moment.unlike",
  momentComment: "moment.comment",
  momentCommentDelete: "moment.comment.delete",
  momentAlbum: "moment.album",
  momentReport: "moment.report",
  // G05-02 公众号 / 文章
  publisherCreate: "official.publisher.create",
  publisherList: "official.publisher.list",
  publisherGet: "official.publisher.get",
  publisherFollow: "official.publisher.follow",
  publisherUnfollow: "official.publisher.unfollow",
  publisherArticles: "official.publisher.articles",
  publisherUnread: "official.publisher.unread",
  articleCreate: "official.article.create",
  articleUpdate: "official.article.update",
  articleGet: "official.article.get",
  articleRead: "official.article.read",
  articleReact: "official.article.react",
  articleDelete: "official.article.delete",
  // G05-04 视频号
  channelPublish: "channel.publish",
  channelFeed: "channel.feed",
  channelDetail: "channel.detail",
  channelPlay: "channel.play",
  channelLike: "channel.like",
  channelUnlike: "channel.unlike",
  channelComment: "channel.comment",
  channelFollow: "channel.follow",
  channelUnfollow: "channel.unfollow",
  channelDelete: "channel.delete",
  // G05-06 状态
  statusSet: "status.set",
  statusList: "status.list",
  statusDetail: "status.detail",
  statusClear: "status.clear",
  statusBackgroundSave: "status.background.save",
  statusBackgroundGet: "status.background.get",
  statusReact: "status.react",
  statusSweep: "status.sweep",
  // G05-05 通知收件箱
  notificationList: "notification.list",
  notificationRead: "notification.read",
} as const;

/** G05-03 收藏 / 笔记 / 表情包（favorites-v1）。 */
export const FAVORITES_ACTIONS = {
  favoriteMessageAdd: "favorite.message.add",
  favoriteObjectAdd: "favorite.object.add",
  favoriteList: "favorite.list",
  favoriteGet: "favorite.get",
  favoriteUpdate: "favorite.update",
  favoriteDelete: "favorite.delete",
  favoriteSearch: "favorite.search",
  favoriteReorder: "favorite.reorder",
  noteCreate: "note.create",
  noteList: "note.list",
  noteGet: "note.get",
  noteUpdate: "note.update",
  noteAutosave: "note.autosave",
  noteVersions: "note.versions",
  noteDelete: "note.delete",
  stickerPackCreate: "sticker.pack.create",
  stickerPackList: "sticker.pack.list",
  stickerPackGet: "sticker.pack.get",
  stickerPackDelete: "sticker.pack.delete",
  stickerInstall: "sticker.install",
  stickerUninstall: "sticker.uninstall",
  stickerList: "sticker.list",
  stickerOrder: "sticker.order",
  stickerDelete: "sticker.delete",
  stickerSend: "sticker.send",
} as const;

export type ContentActionId = string;

/** 调用失败：携带桥/服务端稳定错误码，UI 据此显示真实原因。 */
export class ContentActionError extends Error {
  constructor(
    readonly code: string,
    message: string,
    readonly retryable: boolean,
    readonly requestId: string,
  ) {
    super(message);
    this.name = "ContentActionError";
  }
}

/** 只依赖 CoreHandle.dispatch，便于测试注入与组合根装配。 */
export type ContentDispatcher = Pick<CoreHandle, "dispatch">;

let dispatcher: ContentDispatcher | null = null;

/**
 * 组合根（W1/shell）在 CoreHandle 就绪后注入 `setContentDispatcher(core)`。
 * 本代理无权改 shell/store.tsx，故在此暴露注入点并在 docs/plan/content.md 登记。
 * 未注入时所有 G05 调用如实报 NOT_IMPLEMENTED（桥未注册），绝不走旧 HTTP 出口伪造。
 */
export function setContentDispatcher(d: ContentDispatcher | null): void {
  dispatcher = d;
}

export function getContentDispatcher(): ContentDispatcher | null {
  return dispatcher;
}

/** 调 core_dispatch 并把失败信封转成 ContentActionError。 */
export async function contentCall<T>(
  action: ContentActionId,
  params: Record<string, unknown>,
  idempotencyKey?: string,
): Promise<T> {
  const d = dispatcher;
  if (!d) {
    throw new ContentActionError(
      "NOT_IMPLEMENTED",
      "G05 内容桥尚未注册（待 R1 注册 content/favorites 路由臂、W1 登记 ACTIONS 并注入 dispatcher），当前无法经 core_dispatch 调用内容动作面",
      false,
      "local",
    );
  }
  const response: ActionResponse<T> = await d.dispatch<T>(newRequest(action, params, idempotencyKey));
  if (!response.ok) {
    throw new ContentActionError(
      response.error.code,
      response.error.message,
      response.error.retryable,
      response.error.request_id,
    );
  }
  return response.data;
}

/** 把 ContentActionError / 普通异常转成用户可见中文原因（不泄露内部细节）。 */
export function contentErrorText(err: unknown): string {
  if (err instanceof ContentActionError) {
    if (err.code === "NOT_IMPLEMENTED") return err.message;
    if (err.code === "DEPENDENCY_UNAVAILABLE") return `依赖暂不可用：${err.message}`;
    return `${err.code}：${err.message}`;
  }
  return err instanceof Error ? err.message : String(err);
}

// ---- 页面共用的最小数据形状（服务端返回的宽松投影，页面只读取用到的字段） ----

export interface FeedItem {
  id: string;
  author_id?: string;
  text?: string;
  caption?: string;
  visibility?: string;
  audience_group?: string;
  media_ids?: string[];
  like_count?: number;
  comment_count?: number;
  created_at?: number;
  published_at?: number;
  [key: string]: unknown;
}

export interface StatusItem {
  id: string;
  owner_id?: string;
  kind?: string;
  text?: string;
  audience?: string;
  media_id?: string;
  background_media_id?: string;
  reaction_count?: number;
  my_reacted?: boolean;
  expires_at?: number;
  created_at?: number;
  [key: string]: unknown;
}

export interface NotificationItem {
  id: string;
  seq: number;
  kind: string;
  actor_id?: string;
  target_kind?: string;
  target_id?: string;
  text?: string;
  read_at?: number | null;
  created_at?: number;
}
