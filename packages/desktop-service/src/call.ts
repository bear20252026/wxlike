/**
 * 通话房间控制面客户端（desktop-web）：只经 typed CoreClient 调 `call.*` 桥动作。
 *
 * 房间状态/参与者/开关以服务端 `/api/call/{conv}/*` 为唯一真相；本客户端不伪造
 * 参与者或静音结果。LiveKit 只负责签发短时入房凭证（token 不落盘），浏览器壳
 * 尚未内嵌媒体 SDK，因此 UI 只展示签发结果并明确说明。
 */
import type { CoreClient } from "../../../apps/desktop-web/src/win/service/core-client";

export interface CallParticipant {
  user: string;
  role: string;
  audioMuted: boolean;
  videoMuted: boolean;
  handRaised: boolean;
  joinedAt: number;
}

export interface CallRoomState {
  convId: string;
  live: boolean;
  host: string | null;
  locked: boolean;
  recording: boolean;
  participants: CallParticipant[];
}

export interface LiveKitTokenInfo {
  url: string;
  token: string;
  room: string;
  identity: string;
  device: string;
  expiresAtMs: number;
  engine: string;
}

export interface CallSignalPage {
  signals: Record<string, unknown>[];
  count: number;
}

export interface CallMuteAllResult {
  affected: number;
}

export interface CallClient {
  state(convId: string): Promise<CallRoomState>;
  start(convId: string, capacity?: number): Promise<void>;
  join(convId: string): Promise<void>;
  leave(convId: string): Promise<void>;
  mute(convId: string, track: "audio" | "video", muted: boolean, target?: string): Promise<void>;
  muteAll(convId: string, track: "audio" | "video", muted: boolean): Promise<CallMuteAllResult>;
  lock(convId: string, value: boolean): Promise<void>;
  record(convId: string, value: boolean): Promise<void>;
  hand(convId: string, value: boolean): Promise<void>;
  kick(convId: string, target: string): Promise<void>;
  livekitToken(convId: string, deviceId: string): Promise<LiveKitTokenInfo>;
  takeSignals(convId: string): Promise<CallSignalPage>;
}

function asRecord(v: unknown): Record<string, unknown> {
  return v && typeof v === "object" ? (v as Record<string, unknown>) : {};
}

function str(v: unknown, fallback = ""): string {
  return typeof v === "string" ? v : fallback;
}

function bool(v: unknown): boolean {
  return v === true;
}

function num(v: unknown): number {
  return typeof v === "number" && Number.isFinite(v) ? v : 0;
}

function normalizeParticipant(raw: unknown): CallParticipant {
  const p = asRecord(raw);
  return {
    user: str(p.user),
    role: str(p.role),
    audioMuted: bool(p.audio_muted),
    videoMuted: bool(p.video_muted),
    handRaised: bool(p.hand_raised),
    joinedAt: num(p.joined_at),
  };
}

function normalizeRoom(raw: unknown, convId: string): CallRoomState {
  const r = asRecord(raw);
  const participants = Array.isArray(r.participants)
    ? r.participants.map(normalizeParticipant).filter((p) => p.user.length > 0)
    : [];
  return {
    convId: str(r.conv_id, convId),
    live: bool(r.live),
    host: typeof r.host === "string" ? r.host : null,
    locked: bool(r.locked),
    recording: bool(r.recording),
    participants,
  };
}

function writeKey(action: string, convId: string): string {
  const uuid =
    globalThis.crypto && typeof globalThis.crypto.randomUUID === "function"
      ? globalThis.crypto.randomUUID()
      : `${Date.now()}-${Math.random().toString(36).slice(2)}`;
  return `${action}:${convId}:${uuid}`;
}

export function createCallClient(client: CoreClient): CallClient {
  const write = async (action: string, convId: string, params: Record<string, unknown>) => {
    await client.call<unknown>(
      action as Parameters<CoreClient["call"]>[0],
      { conv: convId, ...params },
      { idempotencyKey: writeKey(action, convId) },
    );
  };

  return {
    async state(convId) {
      const data = await client.call<unknown>("call.state", { conv: convId });
      return normalizeRoom(data, convId);
    },
    async start(convId, capacity) {
      const params: Record<string, unknown> = {};
      if (typeof capacity === "number" && capacity > 0) params.capacity = capacity;
      await write("call.start", convId, params);
    },
    async join(convId) {
      await write("call.join", convId, {});
    },
    async leave(convId) {
      await write("call.leave", convId, {});
    },
    async mute(convId, track, muted, target) {
      const params: Record<string, unknown> = { track, muted };
      if (target) params.target = target;
      await write("call.mute", convId, params);
    },
    async muteAll(convId, track, muted) {
      const data = asRecord(
        await client.call<unknown>(
          "call.mute_all",
          { conv: convId, track, muted },
          { idempotencyKey: writeKey("call.mute_all", convId) },
        ),
      );
      return { affected: num(data.affected) };
    },
    async lock(convId, value) {
      await write("call.lock", convId, { value });
    },
    async record(convId, value) {
      await write("call.record", convId, { value });
    },
    async hand(convId, value) {
      await write("call.hand", convId, { value });
    },
    async kick(convId, target) {
      await write("call.kick", convId, { target });
    },
    async livekitToken(convId, deviceId) {
      const r = asRecord(
        await client.call<unknown>("call.livekit_token", { conv: convId, device_id: deviceId }),
      );
      return {
        url: str(r.url),
        token: str(r.token),
        room: str(r.room),
        identity: str(r.identity),
        device: str(r.device),
        expiresAtMs: num(r.expires_at_ms),
        engine: str(r.engine),
      };
    },
    async takeSignals(convId) {
      const r = asRecord(await client.call<unknown>("call.signal.take", { conv: convId }));
      const signals = Array.isArray(r.signals)
        ? r.signals.map((item) => asRecord(item))
        : [];
      return { signals, count: signals.length };
    },
  };
}
