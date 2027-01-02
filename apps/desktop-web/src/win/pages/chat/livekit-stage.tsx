import { useEffect, useRef, useState } from "react";
import type { Room as LkRoom, Track as LkTrack } from "livekit-client";
import { Btn } from "../../ui";

export type LiveKitPhase = "connecting" | "connected" | "reconnecting" | "disconnected" | "error";

/**
 * LiveKit Web SDK 媒体舞台：真实 `Room.connect(url, token)` 入房，订阅远端音视频轨
 * 并展示本地轨；SDK 内置信令/媒体重连（Reconnecting/Reconnected 状态实时显示）。
 * token 仅保存在组件内存，不写 localStorage/日志；卸载即 disconnect 并释放媒体元素。
 */
export function LiveKitStage({
  url,
  token,
  onDisconnected,
}: {
  url: string;
  token: string;
  onDisconnected: () => void;
}) {
  const stageRef = useRef<HTMLDivElement>(null);
  const roomRef = useRef<LkRoom | null>(null);
  const onDisconnectedRef = useRef(onDisconnected);
  onDisconnectedRef.current = onDisconnected;
  const [phase, setPhase] = useState<LiveKitPhase>("connecting");
  const [detail, setDetail] = useState<string>("");
  const [participants, setParticipants] = useState(0);
  const [micOn, setMicOn] = useState(false);
  const [camOn, setCamOn] = useState(false);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    let cancelled = false;
    let room: LkRoom | null = null;

    const removeTrack = (track: LkTrack) => {
      for (const el of track.detach()) el.remove();
    };
    const attachTrack = (track: LkTrack) => {
      const el = track.attach();
      el.style.width = "100%";
      el.style.maxHeight = "220px";
      el.style.borderRadius = "8px";
      el.style.background = "#000";
      if (track.kind === "audio") el.style.display = "none";
      stageRef.current?.appendChild(el);
    };

    void (async () => {
      try {
        const lk = await import("livekit-client");
        if (cancelled) return;
        room = new lk.Room({
          adaptiveStream: true,
          dynacast: true,
          audioCaptureDefaults: { echoCancellation: true, noiseSuppression: true },
          videoCaptureDefaults: { resolution: lk.VideoPresets.h720.resolution },
        });
        roomRef.current = room;
        room
          .on(lk.RoomEvent.TrackSubscribed, (track) => attachTrack(track))
          .on(lk.RoomEvent.TrackUnsubscribed, (track) => removeTrack(track))
          .on(lk.RoomEvent.LocalTrackPublished, (publication) => {
            if (publication.track) attachTrack(publication.track);
          })
          .on(lk.RoomEvent.LocalTrackUnpublished, (publication) => {
            if (publication.track) removeTrack(publication.track);
          })
          .on(lk.RoomEvent.Reconnecting, () => {
            if (!cancelled) {
              setPhase("reconnecting");
              setDetail("网络抖动，LiveKit 正在自动重连…");
            }
          })
          .on(lk.RoomEvent.Reconnected, () => {
            if (!cancelled) {
              setPhase("connected");
              setDetail("已重新连接媒体房间");
            }
          })
          .on(lk.RoomEvent.ParticipantConnected, () => {
            if (!cancelled && room) setParticipants(room.numParticipants);
          })
          .on(lk.RoomEvent.ParticipantDisconnected, () => {
            if (!cancelled && room) setParticipants(room.numParticipants);
          })
          .on(lk.RoomEvent.Disconnected, (reason) => {
            if (cancelled) return;
            setPhase("disconnected");
            setDetail(reason ? `已断开：${String(reason)}` : "已断开");
            onDisconnectedRef.current();
          });

        await room.connect(url, token, { autoSubscribe: true });
        if (cancelled) return;
        setPhase("connected");
        setParticipants(room.numParticipants);
        setDetail(`已连接 ${url}`);
        try {
          await room.localParticipant.setMicrophoneEnabled(true);
          if (!cancelled) setMicOn(true);
        } catch (e) {
          if (!cancelled) setDetail(`已入房，但麦克风不可用：${e instanceof Error ? e.message : String(e)}`);
        }
      } catch (e) {
        if (cancelled) return;
        setPhase("error");
        setDetail(e instanceof Error ? e.message : String(e));
      }
    })();

    return () => {
      cancelled = true;
      roomRef.current = null;
      if (room) void room.disconnect();
    };
  }, [url, token]);

  const toggleMic = async () => {
    const room = roomRef.current;
    if (!room || busy) return;
    setBusy(true);
    try {
      const next = !micOn;
      await room.localParticipant.setMicrophoneEnabled(next);
      setMicOn(next);
    } catch (e) {
      setDetail(`麦克风切换失败：${e instanceof Error ? e.message : String(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const toggleCam = async () => {
    const room = roomRef.current;
    if (!room || busy) return;
    setBusy(true);
    try {
      const next = !camOn;
      await room.localParticipant.setCameraEnabled(next);
      setCamOn(next);
    } catch (e) {
      setDetail(`摄像头切换失败：${e instanceof Error ? e.message : String(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const disconnect = () => {
    roomRef.current?.disconnect();
  };

  const phaseLabel: Record<LiveKitPhase, string> = {
    connecting: "连接中…",
    connected: "已连接",
    reconnecting: "自动重连中…",
    disconnected: "已断开",
    error: "连接失败",
  };

  return (
    <div style={{ border: "1px solid var(--wx-border-divider)", borderRadius: 8, padding: 10, display: "flex", flexDirection: "column", gap: 8 }}>
      <div style={{ fontSize: 12, color: phase === "error" ? "var(--wx-danger)" : "var(--wx-text-secondary)" }}>
        LiveKit 媒体：<strong>{phaseLabel[phase]}</strong> · 参与者 {participants} 人
        {detail ? ` · ${detail}` : ""}
      </div>
      <div ref={stageRef} style={{ display: "flex", flexDirection: "column", gap: 6 }} />
      <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
        <Btn size="sm" disabled={busy || phase !== "connected"} onClick={() => void toggleMic()}>
          {micOn ? "关闭麦克风" : "打开麦克风"}
        </Btn>
        <Btn size="sm" disabled={busy || phase !== "connected"} onClick={() => void toggleCam()}>
          {camOn ? "关闭摄像头" : "打开摄像头"}
        </Btn>
        <Btn size="sm" variant="danger" disabled={phase === "disconnected"} onClick={disconnect}>
          断开媒体
        </Btn>
      </div>
      <div style={{ fontSize: 11, color: "var(--wx-text-tertiary)" }}>
        凭证仅保存在内存，不落盘；断网/抖动由 LiveKit SDK 自动重连并上报状态。
      </div>
    </div>
  );
}
