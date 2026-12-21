/** 视频/直播域路由表（仅控制面）。B3 从 core-transport.ts 拆出（issue #527）。 */
import { ACTIONS } from "../../shell/core-contract";
import type { Json } from "../http";
import type { WalletRoute } from "./types";

/**
 * 视频/直播 action 别名（名单只留一处，同钱包/通话）。只覆盖控制面；
 * 播放面匿名、上传显式阻塞，都不在这张表里。
 */
const VIDEO_ACTIONS = {
  meta: ACTIONS.videoMeta,
  stats: ACTIONS.videoStats,
  view: ACTIONS.videoView,
  feed: ACTIONS.videoFeed,
  liveState: ACTIONS.liveState,
  liveStart: ACTIONS.liveStart,
  liveStop: ACTIONS.liveStop,
  liveJoin: ACTIONS.liveJoin,
  liveLeave: ACTIONS.liveLeave,
  liveDanmaku: ACTIONS.liveDanmaku,
} as const;

// ---------------------------------------------------------------------------
// 视频/直播路由表：只覆盖控制面。
//
// `features/video/api.ts` 的控制面调用经此映射到 video.*/live.* action；桥透传
// 服务端形状，feed 的行映射（mapFeedRow）仍留在 api.ts。其中视频信息流已迁到
// content 动作面 channel.feed（pattern 为 /api/v1/content/actions/channel.feed，
// action 字段仍是桥 id video.feed）；meta/stats/view 与 live.* 仍走留存的
// /api/video/*、/api/live/* 控制面（crates/video、crates/platform live，无 action 面）。
// 播放面（play.mp4/playlist.m3u8/thumb.png/分片）服务端按设计匿名，不在 CORE_ONLY
// 拒绝面里；上传（POST /api/video）无流式提供者，归入 BLOCKED_WALLET_PREFIXES 显式阻塞。
// ---------------------------------------------------------------------------


export const VIDEO_ROUTES: readonly WalletRoute[] = [
  {
    method: "GET",
    pattern: "/api/video/:id",
    action: VIDEO_ACTIONS.meta,
    toParams: (match) => ({ video_id: match.params.id }),
  },
  {
    method: "GET",
    pattern: "/api/video/:id/stats",
    action: VIDEO_ACTIONS.stats,
    toParams: (match) => ({ video_id: match.params.id }),
  },
  {
    method: "POST",
    pattern: "/api/video/:id/view",
    action: VIDEO_ACTIONS.view,
    toParams: (match, body) => ({ video_id: match.params.id, viewer: body.viewer, watched_ms: body.watched_ms }),
  },
  {
    // 旧 platform 视频信息流出口（/api/videos/feed，PR2.4 删除）迁到 content 动作面
    // channel.feed（POST，参数在 body）。桥 IPC action 仍为 video.feed（video_router 臂），
    // Rust 适配层 act_video_feed 把它映射到 POST /api/v1/content/actions/channel.feed。
    method: "POST",
    pattern: "/api/v1/content/actions/channel.feed",
    action: VIDEO_ACTIONS.feed,
    toParams: (_m, body) => {
      const params: Json = { mode: body.mode ?? "hot" };
      if (body.cursor !== undefined && body.cursor !== null) params.cursor = body.cursor;
      if (body.limit !== undefined && body.limit !== null) params.limit = Number(body.limit);
      return params;
    },
  },
  {
    method: "GET",
    pattern: "/api/live/:channel",
    action: VIDEO_ACTIONS.liveState,
    toParams: (match) => ({ channel: match.params.channel }),
  },
  {
    method: "POST",
    pattern: "/api/live/:channel/start",
    action: VIDEO_ACTIONS.liveStart,
    toParams: (match, body) => ({ channel: match.params.channel, recording: body.recording }),
  },
  {
    method: "POST",
    pattern: "/api/live/:channel/stop",
    action: VIDEO_ACTIONS.liveStop,
    toParams: (match) => ({ channel: match.params.channel }),
  },
  {
    method: "POST",
    pattern: "/api/live/:channel/join",
    action: VIDEO_ACTIONS.liveJoin,
    toParams: (match) => ({ channel: match.params.channel }),
  },
  {
    method: "POST",
    pattern: "/api/live/:channel/leave",
    action: VIDEO_ACTIONS.liveLeave,
    toParams: (match) => ({ channel: match.params.channel }),
  },
  {
    method: "POST",
    pattern: "/api/live/:channel/danmaku",
    action: VIDEO_ACTIONS.liveDanmaku,
    toParams: (match, body) => ({ channel: match.params.channel, text: body.text }),
  },
];

export function videoRouteCensus(): string[] {
  return VIDEO_ROUTES.map((route) => `${route.method} ${route.pattern} -> ${route.action}`);
}
