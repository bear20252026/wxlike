/**
 * G09 通话/直播桌面端 action 目录（features/calls 自有，不修改 shell ACTIONS）。
 *
 * 注册协议（desktop-bridge-contract.md 第七节）：
 * - 这些 id 由 `ui/src-tauri/src/core_bridge/domains/calls.inc` 的 `g09_calls_router`
 *   提供处理器；R1 负责把它们加进 dispatch 路由臂与 IMPLEMENTED_ACTIONS。
 * - 前端**只**通过 `core_dispatch`（`useCoreAction`）走这些 `call.*`/`rtc.*`，
 *   不新增 raw IPC、不直接 fetch。
 * - 能力缺失时桥返回 `NOT_IMPLEMENTED`/`DEPENDENCY_UNAVAILABLE`，UI 原样展示
 *   `error.message`（例如“无可用麦克风：<原因>”），绝不写死成功。
 *
 * 注意：`call.start`/`call.state`/`call.mute`/`live.stop` 已被旧 D6 桥臂占用，
 * 这里使用无冲突的 calls-v1 命名（call.invite / call.session.state /
 * call.track.mute / call.live.stop），避免重复 action 臂。
 */

import type { ActionResponse } from "../../shell/core-contract";

/** 与 useCoreAction 返回值同形的 dispatch 函数（参数必填，客户端方法统一传对象）。 */
export type CallsDispatch = <T = unknown>(
  actionId: string,
  params: unknown,
  options?: { idempotencyKey?: string; silent?: boolean },
) => Promise<ActionResponse<T>>;

export const CALL_ACTIONS = {
  // G09-02 呼叫信令与成员状态机
  invite: "call.invite",
  accept: "call.accept",
  reject: "call.reject",
  cancel: "call.cancel",
  end: "call.end",
  sessionState: "call.session.state",
  recordsList: "call.records.list",
  // G09-03 媒体轨 / 设备 / TURN
  trackMute: "call.track.mute",
  trackSwitch: "call.track.switch",
  camera: "call.camera",
  trackList: "call.track.list",
  deviceList: "rtc.device.list",
  deviceSelect: "rtc.device.select",
  turnCredentials: "rtc.turn.credentials",
  // G09-04 E2EE / 录制权限门
  e2eeStatus: "rtc.e2ee.status",
  e2eeKeyRotate: "rtc.e2ee.key.rotate",
  recordingRequest: "rtc.recording.request",
  recordingConsent: "rtc.recording.consent",
  recordingStop: "rtc.recording.stop",
  // G09-05 直播观看 / 恢复
  liveWatch: "call.live.watch",
  liveLeave: "call.live.leave",
  liveStop: "call.live.stop",
} as const;

export type CallActionId = (typeof CALL_ACTIONS)[keyof typeof CALL_ACTIONS];

// ---- params / data 形状（与 calls.inc 处理器、contracts/domains/calls 对齐） ----

export interface InviteParams {
  call_id: string;
  conv_id: string;
  callee: string;
  caller_device: string;
  callee_devices: string[];
  video?: boolean;
}

export interface CallIdParams {
  call_id: string;
}

export interface AcceptParams {
  call_id: string;
  device: string;
}

export interface TrackMuteParams {
  call_id: string;
  kind: "audio" | "video";
  muted: boolean;
}

export interface TrackSwitchParams {
  call_id: string;
  source_id: string;
  kind?: "audio" | "video";
}

export interface CameraParams {
  call_id: string;
  enabled: boolean;
  source_id?: string;
}

export interface DeviceSelectParams {
  kind: "microphone" | "speaker" | "camera" | "screen";
  device_id: string;
}

export interface TurnCredentialsParams {
  call_id: string;
  ttl_secs?: number;
}

export interface RecordingRequestParams {
  call_id: string;
  participants: string[];
  e2ee?: boolean;
}

export interface RecordingConsentParams {
  recording_id: string;
  granted: boolean;
}

export interface LiveWatchParams {
  stream_id: string;
  device: string;
  require_gesture?: boolean;
}

export interface LiveLeaveParams {
  stream_id: string;
  device: string;
}

// ---- 响应 data 的宽松类型（服务端形状以契约为准，UI 只取用到的字段） ----

export type CallPhase =
  | "idle"
  | "ringing"
  | "connecting"
  | "connected"
  | "ended"
  | "unknown";

export interface CallSessionStateData {
  call_id?: string;
  conv_id?: string;
  phase?: CallPhase | string;
  state?: string;
  reason?: string;
  end_reason?: string;
  caller?: string;
  callee?: string;
  video?: boolean;
  generation?: number;
  [key: string]: unknown;
}

export interface CallRecordData {
  call_id: string;
  conv_id?: string;
  caller?: string;
  callee?: string;
  caller_device?: string;
  answer_device?: string | null;
  video?: boolean;
  started_at_ms?: number;
  answered_at_ms?: number | null;
  ended_at_ms?: number;
  reason?: string;
}

export interface CallRecordsData {
  records?: CallRecordData[];
  items?: CallRecordData[];
  [key: string]: unknown;
}

export interface MediaDeviceData {
  id: string;
  kind?: string;
  label?: string;
  available?: boolean;
}

export interface DeviceListData {
  devices?: MediaDeviceData[];
  bridge?: string;
  reason?: string;
  [key: string]: unknown;
}

export interface TurnCredentialsData {
  username?: string;
  credential?: string;
  ttl_secs?: number;
  expires_at_unix?: number;
  urls?: string[];
  [key: string]: unknown;
}

export interface E2eeStatusData {
  status?: "disabled" | "negotiating" | "active" | "unavailable" | string;
  reason?: string;
  epoch?: number;
  fingerprint?: string;
  [key: string]: unknown;
}

export interface LiveWatchData {
  stream_id?: string;
  phase?: string;
  generation?: number;
  reconnect?: { attempt?: number; delay_ms?: number; exhausted?: boolean };
  [key: string]: unknown;
}

/** 从 ActionResponse 取错误文案；成功返回 null。 */
export function responseError<T>(resp: ActionResponse<T>): string | null {
  return resp.ok ? null : resp.error.message;
}
