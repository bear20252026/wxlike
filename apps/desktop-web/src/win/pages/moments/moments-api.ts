/**
 * 朋友圈（动态）域页面级数据访问（Wave 1 二级页 D 路 / R42-A4 补完）。
 *
 * 仅经 win/service barrel 的 CoreClient；参数以桥实际实现为准（开工前 Read 核实）：
 * - moment.feed    { since?, limit? } → { moments, items, next_cursor, has_more }
 *   （桥 content.rs::act_moment_feed 经 POST /api/v1/content/actions/moment.feed）
 * - moment.publish { text, media_ids, visibility } → { moment_id }
 * - moment.like / moment.unlike / moment.comment / moment.comment.remove
 * - media.upload.begin/part/complete 三步分片上传（media.inc），complete 回 media_id 别名
 * - notification.list { before_seq?, limit? } → { items, next_cursor, has_more, unread_count }
 *   （dispatch.inc 把 notification.* 路由到 g05_content_router →
 *    POST /api/v1/content/actions/notification.list，服务端 content_mount 已装配）
 * - notification.read { up_to_seq? } → { updated, unread_count }
 * - moment.media_url { media_id } → { url, expires_at }（朋友圈图片签名读链接）
 *
 * 桥无朋友圈删除之外的额外能力；本文件不臆造 id、不造假通知。
 */
import { getWinBridgeApi, stableIdempotencyKey } from "../../service";

export interface MomentComment {
  who: string;
  text: string;
}

export interface MomentPost {
  id: string;
  author: string;
  avatarName: string;
  text: string;
  imageCount: number;
  /** 服务端 media_ids（上传完成后由 moment.publish 关联）；用于真实图片渲染。 */
  mediaIds: string[];
  time: string;
  likes: string[];
  liked: boolean;
  comments: MomentComment[];
}

export interface MomentFeedPage {
  posts: MomentPost[];
  /** 下一页游标（服务端 seq）；hasMore=false 时为 null。 */
  nextCursor: number | null;
  hasMore: boolean;
}

export interface MomentNotification {
  id: string;
  seq: number;
  kind: string;
  actorId: string;
  targetKind: string;
  targetId: string;
  text: string;
  read: boolean;
  createdAt: number;
}

export interface NotificationPage {
  items: MomentNotification[];
  nextCursor: number | null;
  hasMore: boolean;
  unreadCount: number;
}

function asRecord(value: unknown): Record<string, unknown> {
  return value && typeof value === "object" ? (value as Record<string, unknown>) : {};
}

function asString(value: unknown, fallback = ""): string {
  return typeof value === "string" && value ? value : fallback;
}

function asNumber(value: unknown, fallback = 0): number {
  return typeof value === "number" && Number.isFinite(value) ? value : fallback;
}

function formatTime(value: unknown): string {
  if (typeof value === "number" && Number.isFinite(value) && value > 0) {
    const ms = value > 1e12 ? value : value * 1000;
    const d = new Date(ms);
    if (!Number.isNaN(d.getTime())) {
      return `${d.getMonth() + 1}月${d.getDate()}日 ${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
    }
  }
  return asString(value);
}

function normalizeComment(raw: unknown): MomentComment {
  const r = asRecord(raw);
  const who = asString(r.who, asString(r.author, asString(r.user_name, "我")));
  const text = asString(r.text, asString(r.content));
  return { who, text };
}

/** 防御性投影：服务端字段名可能为 snake_case / 扁平 detail。 */
export function normalizeMoment(raw: unknown): MomentPost {
  const r = asRecord(raw);
  const id = asString(r.moment_id, asString(r.id));
  const author = asString(
    r.author_name,
    asString(r.author, asString(r.nickname, asString(r.user_name, "未知用户"))),
  );
  const text = asString(r.text, asString(r.content));
  const media = Array.isArray(r.media_ids)
    ? r.media_ids.map((m) => (typeof m === "string" ? m : asString(asRecord(m).media_id))).filter(Boolean)
    : Array.isArray(r.images)
      ? r.images.map((m) => (typeof m === "string" ? m : asString(asRecord(m).media_id))).filter(Boolean)
      : [];
  const imageCount = asNumber(r.image_count, media.length);
  const time = formatTime(r.created_at_ms ?? r.created_at ?? r.time);

  const rawLikes = Array.isArray(r.likes) ? r.likes : [];
  const likes = rawLikes
    .map((l) => {
      if (typeof l === "string") return l;
      const lr = asRecord(l);
      return asString(lr.name, asString(lr.user_name));
    })
    .filter(Boolean);
  const liked = Boolean(r.liked ?? r.is_liked ?? likes.includes("我"));

  const rawComments = Array.isArray(r.comments) ? r.comments : [];
  const comments = rawComments.map(normalizeComment).filter((c) => c.text);

  return { id, author, avatarName: author.slice(0, 1), text, imageCount, mediaIds: media, time, likes, liked, comments };
}

function normalizeNotification(raw: unknown): MomentNotification {
  const r = asRecord(raw);
  return {
    id: asString(r.id),
    seq: asNumber(r.seq),
    kind: asString(r.kind, "notification"),
    actorId: asString(r.actor_id),
    targetKind: asString(r.target_kind),
    targetId: asString(r.target_id),
    text: asString(r.text),
    read: Boolean(r.read_at),
    createdAt: asNumber(r.created_at),
  };
}

/** 时间线第一页/下一页：cursor 为上一页 next_cursor（服务端 seq），首页传 null。 */
export async function listMomentsPage(cursor?: number | null, limit = 20): Promise<MomentFeedPage> {
  const params: Record<string, unknown> = { limit };
  if (typeof cursor === "number" && Number.isFinite(cursor) && cursor > 0) {
    params.since = cursor;
  }
  const data = await getWinBridgeApi().callAction<{
    moments?: unknown[];
    items?: unknown[];
    next_cursor?: unknown;
    has_more?: unknown;
  }>("moment.feed", params);
  const rows = Array.isArray(data?.moments) ? data.moments : Array.isArray(data?.items) ? data.items : [];
  const posts = rows.map(normalizeMoment).filter((m) => m.id);
  const nextCursor = typeof data?.next_cursor === "number" && Number.isFinite(data.next_cursor) ? data.next_cursor : null;
  // has_more 是权威信号：服务端在末页也可能回 last.seq 作为 next_cursor，不能只看游标非空。
  const hasMore = Boolean(data?.has_more) && nextCursor !== null;
  return { posts, nextCursor: hasMore ? nextCursor : null, hasMore };
}

/** 兼容旧调用：只取第一页。 */
export async function listMoments(limit = 20): Promise<MomentPost[]> {
  return (await listMomentsPage(null, limit)).posts;
}

export async function publishMoment(text: string, mediaIds: string[] = []): Promise<string> {
  const data = await getWinBridgeApi().callAction<{ moment_id?: string; id?: string }>(
    "moment.publish",
    { text, media_ids: mediaIds, visibility: "public" },
    { idempotencyKey: stableIdempotencyKey("moment.publish", text, mediaIds.join(",")) },
  );
  return asString(data?.moment_id, asString(data?.id));
}

/* ---------------- 图片上传（media.upload 三步分片，镜像聊天域已验证闭环） ---------------- */

const UPLOAD_CHUNK_SIZE = 512 * 1024;

function bytesToBase64(bytes: Uint8Array): string {
  // 分块拼接，避免 String.fromCharCode(...大数组) 触发参数上限。
  let binary = "";
  const block = 0x8000;
  for (let i = 0; i < bytes.length; i += block) {
    binary += String.fromCharCode(...bytes.subarray(i, i + block));
  }
  return btoa(binary);
}

/**
 * 上传单张朋友圈图片，返回可传给 moment.publish 的 media_id。
 * 任一步失败都抛错（ServiceError/Error），调用方不得在上传失败时发布或乐观插帖。
 */
export async function uploadMomentImage(
  file: File,
  onProgress?: (loaded: number, total: number) => void,
): Promise<string> {
  const client = getWinBridgeApi();
  const begin = await client.callAction<{ upload_id?: string; chunk_size?: number }>(
    "media.upload.begin",
    {
      name: file.name,
      mime: file.type || "application/octet-stream",
      size: file.size,
      purpose: "attachment",
    },
  );
  const uploadId = begin.upload_id;
  if (!uploadId) {
    throw new Error("上传初始化失败：桥未返回 upload_id");
  }

  const chunkSize = begin.chunk_size && begin.chunk_size > 0 ? begin.chunk_size : UPLOAD_CHUNK_SIZE;
  const buffer = new Uint8Array(await file.arrayBuffer());

  let offset = 0;
  while (offset < buffer.length) {
    const end = Math.min(offset + chunkSize, buffer.length);
    const part = buffer.subarray(offset, end);
    await client.callAction("media.upload.part", {
      upload_id: uploadId,
      offset,
      data_base64: bytesToBase64(part),
      length: part.length,
    });
    offset = end;
    onProgress?.(offset, file.size);
  }

  const done = await client.callAction<{ media_id?: string; object_id?: string }>("media.upload.complete", {
    upload_id: uploadId,
  });
  const mediaId = done.media_id || done.object_id;
  if (!mediaId) {
    throw new Error("上传完成但桥未返回 media_id");
  }
  return mediaId;
}

/** 朋友圈图片签名读链接（<img src> 依赖）；失败由调用方回退占位。 */
export async function resolveMomentImageUrl(mediaId: string): Promise<string> {
  const data = await getWinBridgeApi().callAction<{ url?: string }>("moment.media_url", { media_id: mediaId });
  return asString(data?.url);
}

export async function likeMoment(momentId: string): Promise<void> {
  await getWinBridgeApi().callAction(
    "moment.like",
    { moment_id: momentId },
    { idempotencyKey: stableIdempotencyKey("moment.like", momentId) },
  );
}

export async function unlikeMoment(momentId: string): Promise<void> {
  await getWinBridgeApi().callAction(
    "moment.unlike",
    { moment_id: momentId },
    { idempotencyKey: stableIdempotencyKey("moment.unlike", momentId) },
  );
}

export async function commentMoment(momentId: string, text: string): Promise<void> {
  await getWinBridgeApi().callAction(
    "moment.comment",
    { moment_id: momentId, text },
    { idempotencyKey: stableIdempotencyKey("moment.comment", momentId, text) },
  );
}

/* ---------------- 通知中心（notification.list/read，G05 动作面） ---------------- */

export async function listNotifications(beforeSeq?: number | null, limit = 30): Promise<NotificationPage> {
  const params: Record<string, unknown> = { limit };
  if (typeof beforeSeq === "number" && Number.isFinite(beforeSeq) && beforeSeq > 0) {
    params.before_seq = beforeSeq;
  }
  const data = await getWinBridgeApi().callAction<{
    items?: unknown[];
    next_cursor?: unknown;
    has_more?: unknown;
    unread_count?: unknown;
  }>("notification.list", params);
  const items = Array.isArray(data?.items) ? data.items.map(normalizeNotification).filter((n) => n.id) : [];
  const nextCursor = typeof data?.next_cursor === "number" && Number.isFinite(data.next_cursor) ? data.next_cursor : null;
  const hasMore = Boolean(data?.has_more) && nextCursor !== null;
  const unreadCount =
    typeof data?.unread_count === "number"
      ? data.unread_count
      : items.filter((n) => !n.read).length;
  return { items, nextCursor: hasMore ? nextCursor : null, hasMore, unreadCount };
}

/** 全部已读：up_to_seq 含该序号及之前的通知；无序号时桥会 400，故调用方必须给最新 seq。 */
export async function markNotificationsRead(upToSeq: number): Promise<number> {
  const data = await getWinBridgeApi().callAction<{ updated?: number }>(
    "notification.read",
    { up_to_seq: upToSeq },
    { idempotencyKey: stableIdempotencyKey("notification.read", String(upToSeq)) },
  );
  return asNumber(data?.updated, 0);
}
