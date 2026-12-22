/** 内容域路由表：moments/favorites/report/stickers 控制面。B3 从 core-transport.ts 拆出（issue #527）。 */
import { ACTIONS } from "../../shell/core-contract";
import type { Json } from "../http";
import type { WalletRoute } from "./types";
import { asRecord, needArray, needNumber, needString, optionalNumberOrNull } from "./projection";

/**
 * 内容域 action 别名（名单只留一处）。moments/favorites/report/stickers 控制面；
 * G05 未对齐面（articles/publishers）显式阻塞，不在这张表里。
 *
 * 注意：`action` 字段是**桥 IPC action id**（与 core-contract ACTIONS、Rust
 * content_router 臂四源同源）；`pattern` 是该 action 在新动作面上的真实 HTTP 入口
 * （`POST /api/v1/content/actions/<server-action>` /
 * `POST /api/v1/favorites/actions/<server-action>`）。桥适配层负责把旧桥 id
 * （如 moment.remove→moment.delete、favorite.one→favorite.get）映射到服务端动作。
 */
const CONTENT_ACTIONS = {
  momentPublish: ACTIONS.momentPublish,
  momentFeed: ACTIONS.momentFeed,
  momentDetail: ACTIONS.momentDetail,
  momentRemove: ACTIONS.momentRemove,
  momentLike: ACTIONS.momentLike,
  momentUnlike: ACTIONS.momentUnlike,
  momentComment: ACTIONS.momentComment,
  momentCommentRemove: ACTIONS.momentCommentRemove,
  reportCreate: ACTIONS.reportCreate,
  favoriteList: ACTIONS.favoriteList,
  favoriteOne: ACTIONS.favoriteOne,
  favoriteRemove: ACTIONS.favoriteRemove,
  favoriteAdd: ACTIONS.favoriteAdd,
  favoriteUpdate: ACTIONS.favoriteUpdate,
  stickerPacks: ACTIONS.stickerPacks,
  momentMediaUrl: ACTIONS.momentMediaUrl,
} as const;

// ---------------------------------------------------------------------------
// 内容路由表：moments/favorites/report/stickers 控制面。
//
// PR2.3（#682 Stage 2 Walking Skeleton）：旧 REST 路径（/api/moments、
// /api/favorites、/api/stickers 等）统一迁到服务端动作面：
//   content   → POST /api/v1/content/actions/<action>
//   favorites → POST /api/v1/favorites/actions/<action>
// 动作面只读动作也统一 POST，id 放 body（matchRoute 按段精确匹配，:param 仅用于
// 留存的 /api/v1/objects/:id/access 签名读面）。投影在这里对齐服务端形状与消费侧期望：
// feed 信封 {moments}→{items}；favorite.list/sticker.pack.list 回 {items}→裸数组；
// detail 的评论 reply_to→reply_to_comment_id。
// 留存面（无 content/favorites action，不伪造平行协议）：
//   - report.create 仍走 G14 工单域 POST /api/reports（content moment.report 显式 NotImplemented）；
//   - moment.media_url 走 #683 统一媒体读面 POST /api/v1/objects/:id/access（签名 URL）。
// G05 未对齐面（articles/publishers）不在这张表里，归 BLOCKED 显式阻塞。
// ---------------------------------------------------------------------------

function momentCommentRow(row: unknown): Json {
  const r = asRecord(row, "comment");
  return {
    comment_id: needString(r, "comment_id"),
    author: needString(r, "author"),
    author_name: typeof r.author_name === "string" ? r.author_name : undefined,
    text: needString(r, "text"),
    reply_to_comment_id:
      typeof r.reply_to_comment_id === "string"
        ? r.reply_to_comment_id
        : typeof r.reply_to === "string" && r.reply_to !== ""
          ? r.reply_to
          : null,
    created_at: needNumber(r, "created_at"),
  };
}

export const CONTENT_ROUTES: readonly WalletRoute[] = [
  {
    method: "POST",
    pattern: "/api/v1/content/actions/moment.publish",
    action: CONTENT_ACTIONS.momentPublish,
    toParams: (_m, body) => ({ text: body.text, media_ids: body.media_ids, visibility: body.visibility }),
    // 服务端只回 {moment_id}；api.ts 回读 detail 补全 head。
  },
  {
    method: "POST",
    pattern: "/api/v1/content/actions/moment.feed",
    action: CONTENT_ACTIONS.momentFeed,
    toParams: (_m, body) => {
      const params: Json = {};
      if (body.since !== undefined && body.since !== null) params.since = Number(body.since);
      if (body.limit !== undefined && body.limit !== null) params.limit = Number(body.limit);
      return params;
    },
    project: (data) => {
      const row = asRecord(data, "feed");
      return { items: needArray(row, "moments"), next_cursor: optionalNumberOrNull(row, "next_cursor") };
    },
  },
  {
    method: "POST",
    pattern: "/api/v1/content/actions/moment.detail",
    action: CONTENT_ACTIONS.momentDetail,
    toParams: (_m, body) => ({ moment_id: body.moment_id }),
    project: (data) => {
      const row = asRecord(data, "detail");
      return { ...row, comments: needArray(row, "comments").map(momentCommentRow) };
    },
  },
  {
    method: "POST",
    pattern: "/api/v1/content/actions/moment.delete",
    action: CONTENT_ACTIONS.momentRemove,
    toParams: (_m, body) => ({ moment_id: body.moment_id }),
    // 桥 action 仍为 moment.remove；服务端规范动作是 moment.delete（Rust 适配层映射）。
  },
  {
    method: "POST",
    pattern: "/api/v1/content/actions/moment.like",
    action: CONTENT_ACTIONS.momentLike,
    toParams: (_m, body) => ({ moment_id: body.moment_id }),
    // 服务端回 {liked,like_count}；api.ts 保留乐观计数。
  },
  {
    method: "POST",
    pattern: "/api/v1/content/actions/moment.unlike",
    action: CONTENT_ACTIONS.momentUnlike,
    toParams: (_m, body) => ({ moment_id: body.moment_id }),
  },
  {
    method: "POST",
    pattern: "/api/v1/content/actions/moment.comment",
    action: CONTENT_ACTIONS.momentComment,
    toParams: (_m, body) => ({ moment_id: body.moment_id, text: body.text, reply_to_comment_id: body.reply_to_comment_id }),
    // 服务端只回 {comment_id}；api.ts 回读 detail 补全评论。
  },
  {
    method: "POST",
    pattern: "/api/v1/content/actions/moment.comment.delete",
    action: CONTENT_ACTIONS.momentCommentRemove,
    toParams: (_m, body) => ({ moment_id: body.moment_id, comment_id: body.comment_id }),
    // 桥 action 仍为 moment.comment.remove；服务端规范动作是 moment.comment.delete。
  },
  {
    // 留存 G14 工单域：content 动作面 moment.report 显式 NotImplemented，仍走 /api/reports。
    method: "POST",
    pattern: "/api/reports",
    action: CONTENT_ACTIONS.reportCreate,
    toParams: (_m, body) => ({ target_kind: body.target_kind, target_id: body.target_id, reason: body.reason, detail: body.detail }),
  },
  {
    method: "POST",
    pattern: "/api/v1/favorites/actions/favorite.list",
    action: CONTENT_ACTIONS.favoriteList,
    toParams: () => ({}),
    project: (data) => needArray(asRecord(data, "items"), "items"),
  },
  {
    // 桥 action favorite.add 由 Rust 适配层按快照形态分流到 favorite.message.add /
    // favorite.object.add / note.create；这里登记主快照动作（消息收藏）的线上入口作契约锚点。
    method: "POST",
    pattern: "/api/v1/favorites/actions/favorite.message.add",
    action: CONTENT_ACTIONS.favoriteAdd,
    toParams: (_m, body) => ({ body }),
  },
  {
    method: "POST",
    pattern: "/api/v1/favorites/actions/favorite.get",
    action: CONTENT_ACTIONS.favoriteOne,
    toParams: (_m, body) => ({ id: body.id }),
    // 桥 action 仍为 favorite.one；服务端规范动作是 favorite.get。
  },
  {
    method: "POST",
    pattern: "/api/v1/favorites/actions/favorite.delete",
    action: CONTENT_ACTIONS.favoriteRemove,
    toParams: (_m, body) => ({ id: body.id }),
    // 桥 action 仍为 favorite.remove；服务端规范动作是 favorite.delete。
  },
  {
    method: "POST",
    pattern: "/api/v1/favorites/actions/favorite.update",
    action: CONTENT_ACTIONS.favoriteUpdate,
    toParams: (_m, body) => ({ id: body.id, snapshot_label: body.snapshot_label }),
  },
  {
    method: "POST",
    pattern: "/api/v1/favorites/actions/sticker.pack.list",
    action: CONTENT_ACTIONS.stickerPacks,
    toParams: () => ({}),
    project: (data) => needArray(asRecord(data, "items"), "items"),
  },
  {
    // #683 媒体签名读面统一到 v1 capability：POST /api/v1/objects/:id/access
    // （旧 GET /api/media/:id/url 已删除）。桥 action momentMediaUrl 内部调 v1 access。
    method: "POST",
    pattern: "/api/v1/objects/:id/access",
    action: CONTENT_ACTIONS.momentMediaUrl,
    toParams: (m) => ({ media_id: m.params.id }),
    // 服务端回 {object_id, url, expires_at, epoch}；MomentImage 读 reply.url，原样透传。
  },
];

export function contentRouteCensus(): string[] {
  return CONTENT_ROUTES.map((route) => `${route.method} ${route.pattern} -> ${route.action}`);
}
