/**
 * 视频号（channel.*）客户端：feed / 详情 / 点赞 / 关注 / 评论，全部经 typed CoreClient。
 *
 * 播放器（channel.play）在服务端两后端都明确返回 NOT_IMPLEMENTED（播放权已裁决但
 * 转码流/播放器未接入），本客户端不调用它、不伪造播放地址；UI 只如实标注。
 */
import type { CoreClient } from "../../../apps/desktop-web/src/win/service/core-client";

export type ChannelFeedMode = "hot" | "recommend" | "follow";

export interface ChannelVideo {
  id: string;
  authorId: string;
  mediaId: string;
  caption: string;
  durationMs: number;
  likeCount: number;
  commentCount: number;
  publishedAt: number;
  myLiked?: boolean;
  myFollowingCreator?: boolean;
}

export interface ChannelFeedPage {
  mode: string;
  items: ChannelVideo[];
  nextCursor: string | null;
  hasMore: boolean;
  ranking: string;
}

export interface ChannelComment {
  id: string;
  videoId: string;
  authorId: string;
  authorName: string;
  parentId: string | null;
  depth: number;
  text: string;
  createdAt: number;
}

export interface ChannelCommentsPage {
  items: ChannelComment[];
  nextCursor: string | null;
  hasMore: boolean;
}

export interface ChannelClient {
  feed(mode: ChannelFeedMode, cursor?: string | null, limit?: number): Promise<ChannelFeedPage>;
  detail(videoId: string): Promise<ChannelVideo>;
  like(videoId: string): Promise<{ liked: boolean; likeCount: number }>;
  unlike(videoId: string): Promise<{ liked: boolean; likeCount: number }>;
  follow(creatorId: string): Promise<{ following: boolean }>;
  unfollow(creatorId: string): Promise<{ following: boolean }>;
  comments(videoId: string, cursor?: string | null, limit?: number): Promise<ChannelCommentsPage>;
  comment(videoId: string, text: string, replyTo?: string): Promise<ChannelComment>;
}

function asRecord(v: unknown): Record<string, unknown> {
  return v && typeof v === "object" ? (v as Record<string, unknown>) : {};
}
function str(v: unknown): string {
  return typeof v === "string" ? v : "";
}
function num(v: unknown): number {
  return typeof v === "number" && Number.isFinite(v) ? v : 0;
}
function nstr(v: unknown): string | null {
  return typeof v === "string" && v ? v : null;
}
function bool(v: unknown): boolean {
  return v === true;
}

function parseVideo(raw: unknown): ChannelVideo {
  const r = asRecord(raw);
  const out: ChannelVideo = {
    id: str(r.id) || str(r.video_id),
    authorId: str(r.author_id),
    mediaId: str(r.media_id),
    caption: str(r.caption) || str(r.title),
    durationMs: num(r.duration_ms),
    likeCount: num(r.like_count),
    commentCount: num(r.comment_count),
    publishedAt: num(r.published_at),
  };
  if (typeof r.my_liked === "boolean") out.myLiked = r.my_liked;
  if (typeof r.my_following_creator === "boolean") out.myFollowingCreator = r.my_following_creator;
  return out;
}

function parseComment(raw: unknown): ChannelComment {
  const r = asRecord(raw);
  return {
    id: str(r.id),
    videoId: str(r.video_id),
    authorId: str(r.author_id),
    authorName: str(r.author_name) || str(r.author_id),
    parentId: nstr(r.parent_id),
    depth: num(r.depth),
    text: str(r.text),
    createdAt: num(r.created_at),
  };
}

export function createChannelClient(client: CoreClient): ChannelClient {
  return {
    async feed(mode, cursor, limit = 20) {
      const params: Record<string, unknown> = { mode, limit };
      if (cursor) params.cursor = cursor;
      const r = asRecord(await client.call<unknown>("channel.feed", params));
      const items = Array.isArray(r.items) ? r.items.map(parseVideo).filter((v) => v.id) : [];
      const nextCursor = nstr(r.next_cursor);
      const hasMore = typeof r.has_more === "boolean" ? r.has_more : nextCursor != null;
      return {
        mode: str(r.mode) || mode,
        items,
        nextCursor,
        hasMore,
        ranking: str(r.ranking) || str(r.mode) || mode,
      };
    },
    async detail(videoId) {
      const r = asRecord(await client.call<unknown>("channel.detail", { video_id: videoId }));
      return parseVideo(r);
    },
    async like(videoId) {
      const r = asRecord(
        await client.call<unknown>(
          "channel.like",
          { video_id: videoId },
          { idempotencyKey: `channel.like:${videoId}` },
        ),
      );
      return { liked: bool(r.liked), likeCount: num(r.like_count) };
    },
    async unlike(videoId) {
      const r = asRecord(
        await client.call<unknown>(
          "channel.unlike",
          { video_id: videoId },
          { idempotencyKey: `channel.unlike:${videoId}` },
        ),
      );
      return { liked: bool(r.liked), likeCount: num(r.like_count) };
    },
    async follow(creatorId) {
      const r = asRecord(
        await client.call<unknown>(
          "channel.follow",
          { creator_id: creatorId },
          { idempotencyKey: `channel.follow:${creatorId}` },
        ),
      );
      return { following: r.following !== false };
    },
    async unfollow(creatorId) {
      const r = asRecord(
        await client.call<unknown>(
          "channel.unfollow",
          { creator_id: creatorId },
          { idempotencyKey: `channel.unfollow:${creatorId}` },
        ),
      );
      return { following: r.following === true };
    },
    async comments(videoId, cursor, limit = 20) {
      const params: Record<string, unknown> = { video_id: videoId, limit };
      if (cursor) params.cursor = cursor;
      const r = asRecord(await client.call<unknown>("channel.comments", params));
      const items = Array.isArray(r.items) ? r.items.map(parseComment) : [];
      const nextCursor = nstr(r.next_cursor);
      return {
        items,
        nextCursor,
        hasMore: typeof r.has_more === "boolean" ? r.has_more : nextCursor != null,
      };
    },
    async comment(videoId, text, replyTo) {
      const params: Record<string, unknown> = { video_id: videoId, text };
      if (replyTo) params.reply_to = replyTo;
      const key = `channel.comment:${videoId}:${text}:${replyTo ?? ""}`;
      const r = asRecord(
        await client.call<unknown>("channel.comment", params, { idempotencyKey: key }),
      );
      return parseComment(r);
    },
  };
}
