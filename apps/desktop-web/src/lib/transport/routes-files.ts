/** 文件域路由表：文件中心控制面（列表/改名/分享/删除）。B3 从 core-transport.ts 拆出（issue #527）。 */
import { ACTIONS } from "../../shell/core-contract";
import type { Json } from "../http";
import type { WalletRoute } from "./types";
import { asRecord, needArray, needNumber, needString } from "./projection";

/**
 * 文件域 action 别名（名单只留一处）。文件中心控制面（列表/改名/分享/删除）；
 * 二进制上传/下载与备份清理计划显式阻塞，不在这张表里。
 */
const FILES_ACTIONS = {
  list: ACTIONS.fileList,
  rename: ACTIONS.fileRename,
  share: ACTIONS.fileShare,
  remove: ACTIONS.fileRemove,
} as const;

// ---------------------------------------------------------------------------
// 文件路由表：文件中心控制面（列表/改名/分享/删除）。
//
// 前端旧路径 `/api/files*` 经此映射到 file.* action，桥打到 G04 `/api/v1/files*`。
// 服务端形状与 api.ts 期望形状有几处出入，投影在这里对齐（同钱包/内容口径）：
// 列表 FilePage 信封 {items}→裸数组，FileItem→FileRecord（file_id→media_id、
// object_id→digest 的内容地址、mime→content_type、created_at→uploaded_at）；
// 分享 ShareGrant→{url, expires_at}。二进制会话上传/签名下载（/api/v1/uploads、
// /api/v1/objects）与备份清理计划（/api/backups）无 JSON 流式提供者，归 BLOCKED
// 显式阻塞，不在这张表里。
// ---------------------------------------------------------------------------


/** G04 FileItem → api.ts 的 FileRecord。内容地址即 digest（media_id 是 sha256）。 */
function fileRecord(row: unknown): Json {
  const r = asRecord(row, "file");
  return {
    media_id: needString(r, "file_id"),
    name: needString(r, "name"),
    size: needNumber(r, "size"),
    content_type: needString(r, "mime"),
    digest: needString(r, "digest"),
    uploaded_at: needNumber(r, "created_at"),
    visibility: "private",
  };
}

export const FILES_ROUTES: readonly WalletRoute[] = [
  {
    method: "GET",
    pattern: "/api/files",
    action: FILES_ACTIONS.list,
    toParams: ({ query }) => {
      const params: Json = {};
      const category = query.get("category");
      const sort = query.get("sort");
      const cursor = query.get("cursor");
      const limit = query.get("limit");
      if (category !== null) params.category = category;
      if (sort !== null) params.sort = sort;
      if (cursor !== null) params.cursor = cursor;
      if (limit !== null) params.limit = Number(limit);
      return params;
    },
    // 桥透传 G04 FilePage {items, next_cursor, has_more}；api.ts 读裸数组。
    project: (data) => needArray(asRecord(data, "files"), "items").map(fileRecord),
  },
  {
    method: "PATCH",
    pattern: "/api/files/:id",
    action: FILES_ACTIONS.rename,
    toParams: (m, body) => ({ file_id: m.params.id, name: body.name }),
    project: (data) => fileRecord(data),
  },
  {
    method: "POST",
    pattern: "/api/files/:id/share",
    action: FILES_ACTIONS.share,
    toParams: (m) => ({ file_id: m.params.id }),
    // 桥透传 ShareGrant {share_id, token, url, expires_at}；api.ts 读 {url, expires_at}。
    project: (data) => {
      const r = asRecord(data, "share");
      return { url: needString(r, "url"), expires_at: needNumber(r, "expires_at") };
    },
  },
  {
    method: "DELETE",
    pattern: "/api/files/:id",
    action: FILES_ACTIONS.remove,
    toParams: (m) => ({ file_id: m.params.id }),
    // 服务端 204 → 桥 {}；api.ts remove 不读返回体。
  },
];

export function filesRouteCensus(): string[] {
  return FILES_ROUTES.map((route) => `${route.method} ${route.pattern} -> ${route.action}`);
}
