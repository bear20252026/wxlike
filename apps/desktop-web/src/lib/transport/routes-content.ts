/** 内容域路由表：moments/favorites/report/stickers 控制面。B3 从 core-transport.ts 拆出（issue #527）。 */
import { ACTIONS } from "../../shell/core-contract";
import type { Json } from "../http";
import type { WalletRoute } from "./types";
import { asRecord, needArray, needNumber, needString, optionalNumberOrNull } from "./projection";

/**
 * 内容域 action 别名（名单只留一处）。moments/favorites/report/stickers 控制面；
 * G05 未对齐面（articles/publishers）显式阻塞，不在这张表里。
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
// 服务端形状与 api.ts 期望形状有几处出入，投影在这里对齐（同钱包口径）：
// feed 信封 {moments}→{items}；favorites 信封 {favorites}→裸数组；packs 信封
// {packs}→裸数组；detail 的评论 reply_to→reply_to_comment_id。publish/comment
// 服务端只回 id，由 api.ts 回读补全（见 features/content/api.ts）。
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
    pattern: "/api/moments",
    action: CONTENT_ACTIONS.momentPublish,
    toParams: (_m, body) => ({ text: body.text, media_ids: body.media_ids, visibility: body.visibility }),
    // 服务端只回 {moment_id}；api.ts 回读 detail 补全 head。
  },
  {
    method: "GET",
    pattern: "/api/moments/feed",
    action: CONTENT_ACTIONS.momentFeed,
    toParams: ({ query }) => {
      const params: Json = {};
      const since = query.get("since");
      const limit = query.get("limit");
      if (since !== null) params.since = Number(since);
      if (limit !== null) params.limit = Number(limit);
      return params;
    },
    project: (data) => {
      const row = asRecord(data, "feed");
      return { items: needArray(row, "moments"), next_cursor: optionalNumberOrNull(row, "next_cursor") };
    },
  },
  {
    method: "GET",
    pattern: "/api/moments/:id",
    action: CONTENT_ACTIONS.momentDetail,
    toParams: (m) => ({ moment_id: m.params.id }),
    project: (data) => {
      const row = asRecord(data, "detail");
      return { ...row, comments: needArray(row, "comments").map(momentCommentRow) };
    },
  },
  {
    method: "DELETE",
    pattern: "/api/moments/:id",
    action: CONTENT_ACTIONS.momentRemove,
    toParams: (m) => ({ moment_id: m.params.id }),
  },
  {
    method: "POST",
    pattern: "/api/moments/:id/likes",
    action: CONTENT_ACTIONS.momentLike,
    toParams: (m) => ({ moment_id: m.params.id }),
    // 服务端回 {liked,added}，无 like_count；api.ts 保留乐观计数。
  },
  {
    method: "DELETE",
    pattern: "/api/moments/:id/likes",
    action: CONTENT_ACTIONS.momentUnlike,
    toParams: (m) => ({ moment_id: m.params.id }),
  },
  {
    method: "POST",
    pattern: "/api/moments/:id/comments",
    action: CONTENT_ACTIONS.momentComment,
    toParams: (m, body) => ({ moment_id: m.params.id, text: body.text, reply_to_comment_id: body.reply_to_comment_id }),
    // 服务端只回 {comment_id}；api.ts 回读 detail 补全评论。
  },
  {
    method: "DELETE",
    pattern: "/api/moments/:id/comments/:cid",
    action: CONTENT_ACTIONS.momentCommentRemove,
    toParams: (m) => ({ moment_id: m.params.id, comment_id: m.params.cid }),
  },
  {
    method: "POST",
    pattern: "/api/reports",
    action: CONTENT_ACTIONS.reportCreate,
    toParams: (_m, body) => ({ target_kind: body.target_kind, target_id: body.target_id, reason: body.reason, detail: body.detail }),
  },
  {
    method: "GET",
    pattern: "/api/favorites",
    action: CONTENT_ACTIONS.favoriteList,
    toParams: () => ({}),
    project: (data) => needArray(asRecord(data, "favorites"), "favorites"),
  },
  {
    method: "POST",
    pattern: "/api/favorites",
    action: CONTENT_ACTIONS.favoriteAdd,
    toParams: (_m, body) => ({ body }),
  },
  {
    method: "GET",
    pattern: "/api/favorites/:id",
    action: CONTENT_ACTIONS.favoriteOne,
    toParams: (m) => ({ id: m.params.id }),
  },
  {
    method: "DELETE",
    pattern: "/api/favorites/:id",
    action: CONTENT_ACTIONS.favoriteRemove,
    toParams: (m) => ({ id: m.params.id }),
  },
  {
    method: "PUT",
    pattern: "/api/favorites/:id",
    action: CONTENT_ACTIONS.favoriteUpdate,
    toParams: (m, body) => ({ id: m.params.id, snapshot_label: body.snapshot_label }),
  },
  {
    method: "GET",
    pattern: "/api/stickers/packs",
    action: CONTENT_ACTIONS.stickerPacks,
    toParams: () => ({}),
    project: (data) => needArray(asRecord(data, "packs"), "packs"),
  },
  {
    method: "GET",
    pattern: "/api/media/:id/url",
    action: CONTENT_ACTIONS.momentMediaUrl,
    toParams: (m) => ({ media_id: m.params.id }),
    // 服务端回 {url, expires_at}；MomentImage 读 reply.url，原样透传。
  },
];

export function contentRouteCensus(): string[] {
  return CONTENT_ROUTES.map((route) => `${route.method} ${route.pattern} -> ${route.action}`);
}
