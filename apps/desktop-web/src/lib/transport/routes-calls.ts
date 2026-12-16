/** 通话域路由表：URL → action →（响应投影）。B3 从 core-transport.ts 拆出（issue #527）。 */
import { ACTIONS } from "../../shell/core-contract";
import type { WalletRoute } from "./types";
import { asRecord, needArray, needString } from "./projection";

/**
 * 通话 action 的名字同样只在 `shell/core-contract.ts` 的 `ACTIONS` 里有一份；
 * 这里只是给路由表起短别名（#296 的"名单只留一处"）。
 */
const CALL_ACTIONS = {
  state: ACTIONS.callState,
  start: ACTIONS.callStart,
  join: ACTIONS.callJoin,
  leave: ACTIONS.callLeave,
  mute: ACTIONS.callMute,
  muteAll: ACTIONS.callMuteAll,
  lock: ACTIONS.callLock,
  record: ACTIONS.callRecord,
  hand: ACTIONS.callHand,
  kick: ACTIONS.callKick,
  signalPost: ACTIONS.callSignalPost,
  signalTake: ACTIONS.callSignalTake,
} as const;

// ---------------------------------------------------------------------------
// 通话路由表：URL → action →（响应投影）
//
// 与钱包同机制：`features/calls/api.ts` 仍调 `request("POST", "/api/call/…")`，
// 装好核心会话后这句话变成 `core.dispatch({ action_id: "call.…", … })`。控制类
// 端点服务端回 204，桥读成 {}，这里无需投影；call.state 把服务端的
// {conv_id,live,locked,…} 投影成 api.ts 本来就在解析的 CallState 形状。
// ---------------------------------------------------------------------------

export const CALL_ROUTES: readonly WalletRoute[] = [
  {
    method: "GET",
    pattern: "/api/call/:conv",
    action: CALL_ACTIONS.state,
    toParams: (match) => ({ conv: match.params.conv }),
    // 桥透传服务端 {conv_id, live, locked, recording, participants}；
    // api.ts 的 CallState 读 {conv, state, participants, recording}。
    project: (data) => {
      const row = asRecord(data, "call.state");
      const live = row.live === true;
      const locked = row.locked === true;
      return {
        conv: needString(row, "conv_id"),
        state: live ? (locked ? "locked" : "active") : "idle",
        participants: needArray(row, "participants"),
        ...(typeof row.recording === "boolean" ? { recording: row.recording } : {}),
      };
    },
  },
  {
    method: "POST",
    pattern: "/api/call/:conv/start",
    action: CALL_ACTIONS.start,
    toParams: (match, body) => ({
      conv: match.params.conv,
      ...(body.capacity !== undefined ? { capacity: body.capacity } : {}),
    }),
  },
  {
    method: "POST",
    pattern: "/api/call/:conv/join",
    action: CALL_ACTIONS.join,
    toParams: (match) => ({ conv: match.params.conv }),
  },
  {
    method: "POST",
    pattern: "/api/call/:conv/leave",
    action: CALL_ACTIONS.leave,
    toParams: (match) => ({ conv: match.params.conv }),
  },
  {
    method: "POST",
    pattern: "/api/call/:conv/mute",
    action: CALL_ACTIONS.mute,
    // target 可选：旧前端单人静音不传 target，服务端按 422 拒绝——保持透传，不兜默认。
    toParams: (match, body) => ({
      conv: match.params.conv,
      track: body.track,
      muted: body.muted,
      ...(body.target !== undefined ? { target: body.target } : {}),
    }),
  },
  {
    method: "POST",
    pattern: "/api/call/:conv/mute-all",
    action: CALL_ACTIONS.muteAll,
    toParams: (match, body) => ({ conv: match.params.conv, track: body.track, muted: body.muted }),
  },
  {
    method: "POST",
    pattern: "/api/call/:conv/lock",
    action: CALL_ACTIONS.lock,
    toParams: (match, body) => ({ conv: match.params.conv, value: body.value }),
  },
  {
    method: "POST",
    pattern: "/api/call/:conv/record",
    action: CALL_ACTIONS.record,
    toParams: (match, body) => ({ conv: match.params.conv, value: body.value }),
  },
  {
    method: "POST",
    pattern: "/api/call/:conv/hand",
    action: CALL_ACTIONS.hand,
    toParams: (match, body) => ({ conv: match.params.conv, value: body.value }),
  },
  {
    method: "POST",
    pattern: "/api/call/:conv/kick",
    action: CALL_ACTIONS.kick,
    toParams: (match, body) => ({ conv: match.params.conv, target: body.target }),
  },
  {
    method: "POST",
    pattern: "/api/call/:conv/signal",
    action: CALL_ACTIONS.signalPost,
    // 信令信封不透明：整个 body 作为 signal 透传，桥不改写内容。
    toParams: (match, body) => ({ conv: match.params.conv, signal: body }),
  },
  {
    method: "GET",
    pattern: "/api/call/:conv/signal",
    action: CALL_ACTIONS.signalTake,
    toParams: (match) => ({ conv: match.params.conv }),
    // 桥回 {signals}；api.ts 读 reply.signals ?? []，原样透传。
  },
];

export function callRouteCensus(): string[] {
  return CALL_ROUTES.map((route) => `${route.method} ${route.pattern} -> ${route.action}`);
}
