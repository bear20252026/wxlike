/**
 * G09-05 直播观看页（call.live.watch / call.live.leave / call.live.stop）。
 *
 * 观众端观看/恢复状态机的 UI 投影：idle → connecting → buffering → playing，
 * 断流时 reconnecting（指数退避、最大次数、宽限超时），自动播放策略要求手势时
 * awaiting_gesture，主动离开/停播 → ended。
 *
 * 诚实口径：
 * - 桌面端真实媒体平面（WebRTC/LiveKit 观众订阅）未接入前，不会进入“播放中”；
 *   桥/服务端返回 NOT_IMPLEMENTED/错误时原样展示原因。
 * - 重连策略（500ms 起指数退避、封顶 8s、最多 5 次、宽限 30s）与
 *   wxlike-rtc::live_viewer::WatchConfig 对齐，仅作策略说明，不伪造重连成功。
 */

import { useState } from "react";
import { Banner, GhostButton, PrimaryButton, Spinner } from "../content/ui";
import { CallsClient } from "./core-client";
import { useCallsClient } from "./use-calls-client";
import type { LiveWatchData } from "./actions";

export type LiveWatchPhase =
  | "idle"
  | "connecting"
  | "buffering"
  | "playing"
  | "stalled"
  | "reconnecting"
  | "awaiting_gesture"
  | "ended";

export interface LiveWatchPageProps {
  client?: CallsClient;
  defaultDevice?: string;
}

const PHASE_LABEL: Record<LiveWatchPhase, string> = {
  idle: "未观看",
  connecting: "连接中",
  buffering: "缓冲中",
  playing: "播放中",
  stalled: "卡顿",
  reconnecting: "重连中",
  awaiting_gesture: "等待用户手势",
  ended: "已结束",
};

function mapPhase(raw: unknown): LiveWatchPhase | null {
  switch (String(raw ?? "").toLowerCase()) {
    case "connecting":
      return "connecting";
    case "buffering":
      return "buffering";
    case "playing":
    case "active":
      return "playing";
    case "stalled":
      return "stalled";
    case "reconnecting":
      return "reconnecting";
    case "awaiting_gesture":
      return "awaiting_gesture";
    case "ended":
    case "stopped":
      return "ended";
    default:
      return null;
  }
}

export function LiveWatchPage({ client: injected, defaultDevice = "desktop" }: LiveWatchPageProps) {
  const hookClient = useCallsClient();
  const client = injected ?? hookClient;

  const [streamId, setStreamId] = useState("");
  const [device, setDevice] = useState(defaultDevice);
  const [requireGesture, setRequireGesture] = useState(true);
  const [phase, setPhase] = useState<LiveWatchPhase>("idle");
  const [busy, setBusy] = useState("");
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [watch, setWatch] = useState<LiveWatchData | null>(null);

  const run = async (key: string, fn: () => Promise<unknown>) => {
    setBusy(key);
    setError("");
    try {
      await fn();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy("");
    }
  };

  const startWatch = (gesture: boolean) =>
    run("watch", async () => {
      if (!streamId.trim() || !device.trim()) {
        setError("请填写直播 stream_id 与本机设备标识");
        return;
      }
      const resp = await client.liveWatch({
        stream_id: streamId.trim(),
        device: device.trim(),
        require_gesture: gesture,
      });
      if (!resp.ok) {
        setError(resp.error.message);
        setPhase("idle");
        return;
      }
      setWatch(resp.data);
      const mapped = mapPhase(resp.data.phase);
      setPhase(mapped ?? (gesture ? "awaiting_gesture" : "connecting"));
      setNotice("观看请求已受理；真实出画需媒体平面报告 playing，当前不伪造播放。");
    });

  const leave = () =>
    run("leave", async () => {
      const resp = await client.liveLeave({ stream_id: streamId.trim(), device: device.trim() });
      if (!resp.ok) {
        setError(resp.error.message);
        return;
      }
      setPhase("ended");
      setNotice("已离开直播");
    });

  const stop = () =>
    run("stop", async () => {
      const resp = await client.liveStop(streamId.trim());
      if (!resp.ok) {
        setError(resp.error.message);
        return;
      }
      setPhase("ended");
      setNotice("已请求停播");
    });

  const active = phase !== "idle" && phase !== "ended";

  return (
    <section className="space-y-4 rounded-xl border border-zinc-200 bg-white p-5">
      <header className="flex items-center justify-between">
        <h2 className="text-base font-semibold text-zinc-800">直播观看</h2>
        <span className="rounded-full bg-zinc-100 px-2.5 py-0.5 text-xs text-zinc-600">
          {PHASE_LABEL[phase]}
        </span>
      </header>

      {error ? <Banner tone="error" text={error} /> : null}
      {notice ? <Banner tone="info" text={notice} /> : null}

      <div className="grid gap-3 sm:grid-cols-2">
        <label className="block text-sm">
          <span className="text-zinc-600">直播 stream_id</span>
          <input
            className="mt-1 w-full rounded-lg border border-zinc-300 px-3 py-1.5"
            value={streamId}
            onChange={(e) => setStreamId(e.target.value)}
            placeholder="live_..."
          />
        </label>
        <label className="block text-sm">
          <span className="text-zinc-600">本机设备标识</span>
          <input
            className="mt-1 w-full rounded-lg border border-zinc-300 px-3 py-1.5"
            value={device}
            onChange={(e) => setDevice(e.target.value)}
          />
        </label>
      </div>

      <label className="flex items-center gap-2 text-sm text-zinc-700">
        <input
          type="checkbox"
          checked={requireGesture}
          onChange={(e) => setRequireGesture(e.target.checked)}
        />
        要求用户手势后起播（自动播放策略）
      </label>

      <div className="flex flex-wrap gap-2">
        {phase === "idle" || phase === "ended" ? (
          <PrimaryButton onClick={() => startWatch(requireGesture)} busy={busy === "watch"}>
            开始观看
          </PrimaryButton>
        ) : null}
        {phase === "awaiting_gesture" ? (
          <PrimaryButton onClick={() => startWatch(false)} busy={busy === "watch"}>
            我已点击播放
          </PrimaryButton>
        ) : null}
        {active ? (
          <>
            <GhostButton onClick={leave} disabled={busy === "leave"}>
              {busy === "leave" ? <Spinner /> : null}
              离开
            </GhostButton>
            <GhostButton tone="danger" onClick={stop} disabled={busy === "stop"}>
              停播
            </GhostButton>
          </>
        ) : null}
      </div>

      {watch?.reconnect ? (
        <p className="text-xs text-zinc-500">
          最近重连：第 {watch.reconnect.attempt ?? 0} 次，退避 {watch.reconnect.delay_ms ?? 0} ms
          {watch.reconnect.exhausted ? "（已耗尽）" : ""}
        </p>
      ) : null}

      <div className="rounded-lg border border-zinc-200 bg-zinc-50 p-3 text-xs leading-5 text-zinc-600">
        <p className="font-medium text-zinc-700">断流重连策略（与 wxlike-rtc::live_viewer 对齐）</p>
        <p>指数退避 500ms 起、封顶 8s；最多 5 次；重连宽限 30s，超时进入 ended。</p>
        <p>重连成功后必须重新缓冲（buffering），不会直接跳到播放中；媒体平面未报告 playing 前不显示播放。</p>
      </div>
    </section>
  );
}
