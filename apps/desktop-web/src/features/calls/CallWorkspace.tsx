/**
 * G09 桌面通话工作区（calls-v1）。
 *
 * 覆盖：拨号表单（呼出）、呼入、呼出振铃、连接中、通话中、被拒、超时、结束、
 * 媒体/能力错误态。所有动作只经 `useCallsClient()` → core_dispatch 的 `call.*`；
 * 不直接 fetch、不写死成功。
 *
 * 诚实口径：
 * - 只有 `call.session.state` 回传 connected（服务端权威）才进入“通话中”；
 *   本地不提供“模拟接通”。
 * - 静音/摄像头状态只在对应 action 成功后翻转；失败时展示桥返回的真实原因
 *   （例如 NOT_IMPLEMENTED：本地媒体轨未接入）。
 * - 桥未注册/服务端未挂载时，error.message 原样显示，不折成空成功。
 */

import { useState } from "react";
import { Banner, GhostButton, PrimaryButton, Spinner } from "../content/ui";
import { CallsClient } from "./core-client";
import { useCallsClient } from "./use-calls-client";
import type { CallSessionStateData } from "./actions";

export type CallWorkspacePhase =
  | "form"
  | "incoming"
  | "outgoing"
  | "connecting"
  | "connected"
  | "rejected"
  | "timeout"
  | "ended"
  | "media_error";

export interface CallWorkspaceInitial {
  callId?: string;
  convId?: string;
  callee?: string;
  callerDevice?: string;
  video?: boolean;
  incoming?: boolean;
}

export interface CallWorkspaceProps {
  /** 测试/宿主可注入客户端；缺省走 useCallsClient（core_dispatch）。 */
  client?: CallsClient;
  initial?: CallWorkspaceInitial;
}

function phaseFromServer(data: CallSessionStateData): CallWorkspacePhase | null {
  const raw = String(data.phase ?? data.state ?? "").toLowerCase();
  switch (raw) {
    case "connected":
    case "active":
      return "connected";
    case "connecting":
    case "accepted":
      return "connecting";
    case "ringing":
      return "outgoing";
    case "ended":
      return "ended";
    case "rejected":
      return "rejected";
    case "timeout":
      return "timeout";
    default:
      return null;
  }
}

export function CallWorkspace({ client: injected, initial }: CallWorkspaceProps) {
  const hookClient = useCallsClient();
  const client = injected ?? hookClient;

  const [phase, setPhase] = useState<CallWorkspacePhase>(() => {
    if (initial?.callId) return initial.incoming ? "incoming" : "outgoing";
    return "form";
  });
  const [callId, setCallId] = useState<string>(initial?.callId ?? "");
  const [convId, setConvId] = useState<string>(initial?.convId ?? "");
  const [callee, setCallee] = useState<string>(initial?.callee ?? "");
  const [callerDevice, setCallerDevice] = useState<string>(initial?.callerDevice ?? "desktop");
  const [video, setVideo] = useState<boolean>(initial?.video ?? false);
  const [muted, setMuted] = useState(false);
  const [cameraOn, setCameraOn] = useState(false);
  const [busy, setBusy] = useState<string>("");
  const [error, setError] = useState<string>("");
  const [notice, setNotice] = useState<string>("");
  const [endReason, setEndReason] = useState<string>("");

  const reset = () => {
    setPhase("form");
    setCallId("");
    setConvId("");
    setCallee("");
    setMuted(false);
    setCameraOn(false);
    setError("");
    setNotice("");
    setEndReason("");
  };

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

  const startOutgoing = () =>
    run("invite", async () => {
      if (!callee.trim() || !convId.trim() || !callerDevice.trim()) {
        setError("请填写会话 ID、被叫用户与本机设备标识");
        return;
      }
      const generated = `ui-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`;
      const resp = await client.invite({
        call_id: generated,
        conv_id: convId.trim(),
        callee: callee.trim(),
        caller_device: callerDevice.trim(),
        callee_devices: [],
        video,
      });
      if (!resp.ok) {
        setError(resp.error.message);
        return;
      }
      const data = resp.data as { call_id?: string } | undefined;
      setCallId(data?.call_id ?? generated);
      setPhase("outgoing");
      setNotice("已发起呼叫，等待对方接听（信令经 core_dispatch 发送）");
    });

  const accept = () =>
    run("accept", async () => {
      const resp = await client.accept(callId, callerDevice);
      if (!resp.ok) {
        setError(resp.error.message);
        setPhase("media_error");
        return;
      }
      setPhase("connecting");
      setNotice("已接听，等待媒体建连；未收到服务端 connected 前不显示通话中");
    });

  const reject = () =>
    run("reject", async () => {
      const resp = await client.reject(callId, callerDevice);
      if (!resp.ok) {
        setError(resp.error.message);
        return;
      }
      setPhase("rejected");
      setEndReason("已拒接");
    });

  const cancel = () =>
    run("cancel", async () => {
      const resp = await client.cancel(callId);
      if (!resp.ok) {
        setError(resp.error.message);
        return;
      }
      setPhase("ended");
      setEndReason("主叫已撤回");
    });

  const endCall = () =>
    run("end", async () => {
      const resp = await client.end(callId);
      if (!resp.ok) {
        setError(resp.error.message);
        return;
      }
      setPhase("ended");
      setEndReason("通话已结束");
    });

  const refreshState = () =>
    run("state", async () => {
      const resp = await client.sessionState(callId);
      if (!resp.ok) {
        setError(resp.error.message);
        return;
      }
      const next = phaseFromServer(resp.data);
      if (next) {
        setPhase(next);
        if (next === "ended") setEndReason(String(resp.data.reason ?? resp.data.end_reason ?? "通话已结束"));
        if (next === "rejected") setEndReason("对方已拒接");
        if (next === "timeout") setEndReason("振铃超时，无人接听");
      } else {
        setNotice("服务端尚未返回可识别的通话阶段，保持当前状态");
      }
    });

  const toggleMute = () =>
    run("mute", async () => {
      const resp = await client.trackMute({ call_id: callId, kind: "audio", muted: !muted });
      if (!resp.ok) {
        setError(resp.error.message);
        return;
      }
      setMuted(!muted);
    });

  const toggleCamera = () =>
    run("camera", async () => {
      const resp = await client.camera({ call_id: callId, enabled: !cameraOn });
      if (!resp.ok) {
        setError(resp.error.message);
        return;
      }
      setCameraOn(!cameraOn);
    });

  const listTracks = () =>
    run("tracks", async () => {
      const resp = await client.trackList(callId);
      if (!resp.ok) {
        setError(resp.error.message);
        return;
      }
      setNotice("轨道列表已返回（见控制台/桥响应）");
    });

  const busyBtn = (key: string) => busy === key;

  return (
    <section className="space-y-4 rounded-xl border border-zinc-200 bg-white p-5">
      <header className="flex items-center justify-between">
        <h2 className="text-base font-semibold text-zinc-800">通话</h2>
        <span className="rounded-full bg-zinc-100 px-2.5 py-0.5 text-xs text-zinc-600">
          {phaseLabel(phase)}
        </span>
      </header>

      {error ? <Banner tone="error" text={error} /> : null}
      {notice ? <Banner tone="info" text={notice} /> : null}

      {phase === "form" ? (
        <div className="space-y-3">
          <p className="text-sm text-zinc-500">
            发起一通 calls-v1 通话。动作经 core_dispatch 的 call.invite 发送；若桥尚未注册或服务端未挂载，会显示真实错误。
          </p>
          <label className="block text-sm">
            <span className="text-zinc-600">会话 ID（conv_id）</span>
            <input
              className="mt-1 w-full rounded-lg border border-zinc-300 px-3 py-1.5"
              value={convId}
              onChange={(e) => setConvId(e.target.value)}
              placeholder="conv_..."
            />
          </label>
          <label className="block text-sm">
            <span className="text-zinc-600">被叫用户 ID</span>
            <input
              className="mt-1 w-full rounded-lg border border-zinc-300 px-3 py-1.5"
              value={callee}
              onChange={(e) => setCallee(e.target.value)}
              placeholder="user_..."
            />
          </label>
          <label className="block text-sm">
            <span className="text-zinc-600">本机设备标识（device）</span>
            <input
              className="mt-1 w-full rounded-lg border border-zinc-300 px-3 py-1.5"
              value={callerDevice}
              onChange={(e) => setCallerDevice(e.target.value)}
              placeholder="desktop"
            />
          </label>
          <label className="flex items-center gap-2 text-sm text-zinc-700">
            <input type="checkbox" checked={video} onChange={(e) => setVideo(e.target.checked)} />
            视频通话
          </label>
          <PrimaryButton onClick={startOutgoing} busy={busyBtn("invite")}>
            发起呼叫
          </PrimaryButton>
        </div>
      ) : null}

      {phase === "incoming" ? (
        <div className="space-y-3">
          <p className="text-sm text-zinc-700">
            呼入：{callee || "未知主叫"}（call_id: {callId || "—"}）
          </p>
          <div className="flex gap-2">
            <PrimaryButton onClick={accept} busy={busyBtn("accept")}>
              接听
            </PrimaryButton>
            <GhostButton tone="danger" onClick={reject} disabled={busyBtn("reject")}>
              拒接
            </GhostButton>
          </div>
        </div>
      ) : null}

      {phase === "outgoing" ? (
        <div className="space-y-3">
          <p className="text-sm text-zinc-700">正在呼叫 {callee || "对方"} …</p>
          <p className="text-xs text-zinc-500">call_id: {callId}</p>
          <div className="flex gap-2">
            <GhostButton onClick={refreshState} disabled={busyBtn("state")}>
              刷新状态
            </GhostButton>
            <GhostButton tone="danger" onClick={cancel} disabled={busyBtn("cancel")}>
              取消呼叫
            </GhostButton>
          </div>
        </div>
      ) : null}

      {phase === "connecting" ? (
        <div className="space-y-3">
          <p className="flex items-center gap-2 text-sm text-zinc-700">
            <Spinner /> 已接听，正在建立媒体连接…
          </p>
          <p className="text-xs text-zinc-500">
            媒体连通需由真实 RTC 引擎/服务端状态确认；当前不会显示“通话中”。
          </p>
          <div className="flex gap-2">
            <GhostButton onClick={refreshState} disabled={busyBtn("state")}>
              刷新状态
            </GhostButton>
            <GhostButton tone="danger" onClick={endCall} disabled={busyBtn("end")}>
              挂断
            </GhostButton>
          </div>
        </div>
      ) : null}

      {phase === "connected" ? (
        <div className="space-y-3">
          <p className="text-sm font-medium text-emerald-700">通话中：{callee || "对方"}</p>
          <p className="text-xs text-zinc-500">call_id: {callId}</p>
          <div className="flex flex-wrap gap-2">
            <GhostButton onClick={toggleMute} disabled={busyBtn("mute")}>
              {muted ? "取消静音" : "静音"}
            </GhostButton>
            <GhostButton onClick={toggleCamera} disabled={busyBtn("camera")}>
              {cameraOn ? "关闭摄像头" : "开启摄像头"}
            </GhostButton>
            <GhostButton onClick={listTracks} disabled={busyBtn("tracks")}>
              列出轨道
            </GhostButton>
            <GhostButton tone="danger" onClick={endCall} disabled={busyBtn("end")}>
              挂断
            </GhostButton>
          </div>
        </div>
      ) : null}

      {phase === "rejected" || phase === "timeout" || phase === "ended" || phase === "media_error" ? (
        <div className="space-y-3">
          <p className="text-sm text-zinc-700">
            {phase === "rejected"
              ? "对方已拒接"
              : phase === "timeout"
                ? "振铃超时，无人接听"
                : phase === "media_error"
                  ? "媒体/能力不可用"
                  : "通话已结束"}
          </p>
          {endReason ? <p className="text-xs text-zinc-500">原因：{endReason}</p> : null}
          <GhostButton onClick={reset}>返回拨号</GhostButton>
        </div>
      ) : null}
    </section>
  );
}

function phaseLabel(phase: CallWorkspacePhase): string {
  switch (phase) {
    case "form":
      return "待发起";
    case "incoming":
      return "呼入";
    case "outgoing":
      return "呼出中";
    case "connecting":
      return "连接中";
    case "connected":
      return "通话中";
    case "rejected":
      return "已拒接";
    case "timeout":
      return "超时";
    case "ended":
      return "已结束";
    case "media_error":
      return "媒体错误";
  }
}
