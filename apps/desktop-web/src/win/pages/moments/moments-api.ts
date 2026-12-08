/**
 * 朋友圈（动态）域页面级数据访问（Wave 1 二级页 D 路）。
 *
 * 仅经 win/service barrel 的 CoreClient；参数以桥 content.inc 为准：
 * - moment.feed    { since?, limit? } → { moments, next_cursor, has_more }
 * - moment.publish  { text, media_ids, visibility } → { moment_id }
 * - moment.like    { moment_id } / moment.unlike { moment_id }
 * - moment.comment { moment_id, text, reply_to_comment_id? }
 * 桥无朋友圈删除/媒体上传之外的额外能力；本文件不臆造 id。
 */
import { getWinCoreClient, stableIdempotencyKey } from "../../service";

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
  time: string;
  likes: string[];
  liked: boolean;
  comments: MomentComment[];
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
  const author = asString(r.author, asString(r.nickname, asString(r.user_name, "未知用户")));
  const text = asString(r.text, asString(r.content));
  const media = Array.isArray(r.media_ids) ? r.media_ids : Array.isArray(r.images) ? r.images : [];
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

  return { id, author, avatarName: author.slice(0, 1), text, imageCount, time, likes, liked, comments };
}

export async function listMoments(limit = 20): Promise<MomentPost[]> {
  const data = await getWinCoreClient().call<{ moments?: unknown[]; items?: unknown[] }>("moment.feed", { limit });
  const rows = Array.isArray(data?.moments) ? data.moments : Array.isArray(data?.items) ? data.items : [];
  return rows.map(normalizeMoment).filter((m) => m.id);
}

export async function publishMoment(text: string): Promise<string> {
  const data = await getWinCoreClient().call<{ moment_id?: string; id?: string }>(
    "moment.publish",
    { text, media_ids: [], visibility: "public" },
    { idempotencyKey: stableIdempotencyKey("moment.publish", text) },
  );
  return asString(data?.moment_id, asString(data?.id));
}

export async function likeMoment(momentId: string): Promise<void> {
  await getWinCoreClient().call(
    "moment.like",
    { moment_id: momentId },
    { idempotencyKey: stableIdempotencyKey("moment.like", momentId) },
  );
}

export async function unlikeMoment(momentId: string): Promise<void> {
  await getWinCoreClient().call(
    "moment.unlike",
    { moment_id: momentId },
    { idempotencyKey: stableIdempotencyKey("moment.unlike", momentId) },
  );
}

export async function commentMoment(momentId: string, text: string): Promise<void> {
  await getWinCoreClient().call(
    "moment.comment",
    { moment_id: momentId, text },
    { idempotencyKey: stableIdempotencyKey("moment.comment", momentId, text) },
  );
}
