import { useEffect, useState } from "react";
import { Btn, Modal, useToast } from "../../ui";
import { getCallClient, useAuth, type CallRoomState } from "../../service";
import { subscribeCallSignal } from "../../service/call-events";
import { serviceErrorCode } from "../../shell/conversation-actions";
import { LiveKitStage } from "./livekit-stage";

interface LiveKitView {
  url: string;
  room: string;
  identity: string;
  device: string;
  expiresAtMs: number;
  engine: string;
  tokenLength: number;
}

function describeError(e: unknown): string {
  if (e && typeof e === "object" && "message" in e && typeof (e as { message?: unknown }).message === "string") {
    return (e as { message: string }).message;
  }
  return String(e);
}

/**
 * 真实态通话面板：房间状态/参与者/静音/手举/主持人锁定/录制/LiveKit 凭证全部
 * 经 `call.*` 桥；对面通话状态变更由实时 `call.signal` 事件触发刷新（无轮询）。
 * 媒体面经 livekit-client Web SDK 真实入房，凭证只在内存。
 */
export function CallPanelModal({
  open,
  onClose,
  chatId,
}: {
  open: boolean;
  onClose: () => void;
  chatId: string;
}) {
  const toast = useToast();
  const auth = useAuth();
  const me = auth.account?.user_id ?? "";
  const deviceId = auth.account?.device_id || "desktop-web";
  const [room, setRoom] = useState<CallRoomState | null>(null);
  const [loading, setLoading] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [livekit, setLivekit] = useState<LiveKitView | null>(null);
  const [mediaCreds, setMediaCreds] = useState<{ url: string; token: string } | null>(null);
  const [mediaOn, setMediaOn] = useState(false);
  const [reloadKey, setReloadKey] = useState(0);

  useEffect(() => {
    if (!open) {
      // 关闭面板即丢弃内存中的原始入房凭证并断开媒体舞台。
      setMediaOn(false);
      setMediaCreds(null);
      setLivekit(null);
    }
  }, [open]);

  useEffect(() => {
    if (!open) return;
    let cancelled = false;
    const load = async (initial: boolean) => {
      if (initial) setLoading(true);
      try {
        const state = await getCallClient().state(chatId);
        if (cancelled) return;
        setRoom(state);
        if (initial) setError(null);
      } catch (e) {
        if (!cancelled && initial) setError(describeError(e));
      } finally {
        if (!cancelled && initial) setLoading(false);
      }
    };
    void load(true);
    // 对面接听/拒绝/挂断由服务端经 MqHub 瞬态 call.signal 直投；只刷新当前会话。
    const unsubscribe = subscribeCallSignal((event) => {
      if (event.convId === chatId) void load(false);
    });
    return () => {
      cancelled = true;
      unsubscribe();
    };
  }, [open, chatId, reloadKey]);

  const run = async (label: string, fn: () => Promise<void>) => {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      await fn();
      setReloadKey((k) => k + 1);
    } catch (e) {
      setError(describeError(e));
      toast(`${label}失败（${serviceErrorCode(e)}）`);
    } finally {
      setBusy(false);
    }
  };

  const myPart = room?.participants.find((p) => p.user === me);
  const inCall = Boolean(myPart);
  const isHost = Boolean(room?.host) && room?.host === me;

  const toggleSelfMute = () => {
    if (!room) return;
    const next = !(myPart?.audioMuted ?? false);
    void run(next ? "静音" : "取消静音", () =>
      getCallClient().mute(chatId, "audio", next, me || undefined),
    );
  };

  const issueLiveKit = async () => {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      const info = await getCallClient().livekitToken(chatId, deviceId);
      // 原始 token 只保留在组件内存（连接 LiveKit SDK 用），不写 localStorage/日志。
      setMediaCreds({ url: info.url, token: info.token });
      setMediaOn(false);
      setLivekit({
        url: info.url,
        room: info.room,
        identity: info.identity,
        device: info.device,
        expiresAtMs: info.expiresAtMs,
        engine: info.engine,
        tokenLength: info.token.length,
      });
      toast("LiveKit 入房凭证已签发（不落盘）");
    } catch (e) {
      setError(describeError(e));
      toast(`签发失败（${serviceErrorCode(e)}）`);
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal open={open} onClose={onClose} title="语音 / 视频通话" width={460}>
      <div style={{ display: "flex", flexDirection: "column", gap: 12, fontSize: 13 }}>
        <div style={{ color: "var(--wx-text-secondary)" }}>
          房间：<strong>{room?.live ? "通话进行中" : loading ? "读取中…" : "未开始"}</strong>
          {room?.host ? ` · 主持人 ${room.host}` : ""}
          {room?.locked ? " · 已锁定" : ""}
          {room?.recording ? " · 录制中" : ""}
          {room ? ` · 参与者 ${room.participants.length} 人` : ""}
        </div>
        <div style={{ fontSize: 12, color: "var(--wx-text-tertiary)", lineHeight: 1.5 }}>
          控制面与 LiveKit 凭证已接通；媒体面经 livekit-client Web SDK 真实入房（自动重连/远端轨订阅），凭证只在内存。
          通话状态变更随实时 call.signal 事件刷新（无轮询）。
        </div>

        {error ? <div style={{ color: "var(--wx-danger)", fontSize: 12, wordBreak: "break-word" }}>{error}</div> : null}

        <div style={{ display: "flex", gap: 8, flexWrap: "wrap" }}>
          {!room?.live ? (
            <Btn variant="primary" disabled={busy || loading} onClick={() => void run("发起通话", () => getCallClient().start(chatId))}>
              发起通话
            </Btn>
          ) : !inCall ? (
            <Btn variant="primary" disabled={busy || loading} onClick={() => void run("加入通话", () => getCallClient().join(chatId))}>
              加入通话
            </Btn>
          ) : (
            <Btn
              variant="danger"
              disabled={busy || loading}
              onClick={() =>
                void run("离开通话", async () => {
                  setMediaOn(false);
                  setMediaCreds(null);
                  await getCallClient().leave(chatId);
                })
              }
            >
              离开通话
            </Btn>
          )}
          <Btn disabled={busy || loading || !room?.live} onClick={issueLiveKit}>
            {livekit ? "重新签发 LiveKit 凭证" : "签发 LiveKit 入房凭证"}
          </Btn>
          <Btn variant="ghost" disabled={busy} onClick={() => setReloadKey((k) => k + 1)}>
            刷新
          </Btn>
        </div>

        {livekit ? (
          <div style={{ fontSize: 12, lineHeight: 1.6, background: "var(--wx-bg-secondary)", padding: 8, borderRadius: 6 }}>
            <div>引擎：{livekit.engine || "unknown"} · 房间：{livekit.room || "—"}</div>
            <div>身份：{livekit.identity || "—"} · 设备：{livekit.device || "—"}</div>
            <div>地址：{livekit.url || "—"}</div>
            <div>
              过期时间：{livekit.expiresAtMs ? new Date(livekit.expiresAtMs).toLocaleString() : "—"} · 凭证长度 {livekit.tokenLength}
            </div>
            {mediaCreds ? (
              <div style={{ marginTop: 8 }}>
                <Btn size="sm" variant={mediaOn ? "danger" : "primary"} onClick={() => setMediaOn((v) => !v)}>
                  {mediaOn ? "关闭媒体舞台" : "连接 LiveKit 媒体房间"}
                </Btn>
              </div>
            ) : null}
          </div>
        ) : null}

        {mediaOn && mediaCreds ? (
          <LiveKitStage
            url={mediaCreds.url}
            token={mediaCreds.token}
            onDisconnected={() => setMediaOn(false)}
          />
        ) : null}

        {room && room.live ? (
          <div>
            <div style={{ fontWeight: 600, marginBottom: 6 }}>参与者</div>
            {room.participants.length === 0 ? (
              <div style={{ color: "var(--wx-text-tertiary)", fontSize: 12 }}>暂无参与者</div>
            ) : (
              <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
                {room.participants.map((p) => {
                  const self = p.user === me;
                  return (
                    <div
                      key={p.user}
                      style={{
                        display: "flex",
                        alignItems: "center",
                        gap: 8,
                        padding: "6px 8px",
                        border: "1px solid var(--wx-border-divider)",
                        borderRadius: 6,
                      }}
                    >
                      <span style={{ flex: 1, minWidth: 0, overflow: "hidden", textOverflow: "ellipsis" }}>
                        {p.user}
                        {self ? "（我）" : ""} · {p.role || "member"}
                        {p.audioMuted ? " · 已静音" : ""}
                        {p.videoMuted ? " · 摄像头关" : ""}
                        {p.handRaised ? " · 举手" : ""}
                      </span>
                      {self ? (
                        <Btn size="sm" disabled={busy} onClick={toggleSelfMute}>
                          {p.audioMuted ? "取消静音" : "静音"}
                        </Btn>
                      ) : (
                        <>
                          <Btn
                            size="sm"
                            disabled={busy}
                            onClick={() =>
                              void run("静音成员", () =>
                                getCallClient().mute(chatId, "audio", !p.audioMuted, p.user),
                              )
                            }
                          >
                            {p.audioMuted ? "解除静音" : "静音"}
                          </Btn>
                          {isHost ? (
                            <Btn size="sm" variant="danger" disabled={busy} onClick={() => void run("移出成员", () => getCallClient().kick(chatId, p.user))}>
                              移出
                            </Btn>
                          ) : null}
                        </>
                      )}
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        ) : null}

        {room?.live && inCall ? (
          <div style={{ display: "flex", gap: 8, flexWrap: "wrap" }}>
            <Btn size="sm" disabled={busy} onClick={() => void run("举手", () => getCallClient().hand(chatId, !(myPart?.handRaised ?? false)))}>
              {myPart?.handRaised ? "放下手" : "举手"}
            </Btn>
            {isHost ? (
              <>
                <Btn size="sm" disabled={busy} onClick={() => void run("锁定房间", () => getCallClient().lock(chatId, !room.locked))}>
                  {room.locked ? "解锁房间" : "锁定房间"}
                </Btn>
                <Btn size="sm" disabled={busy} onClick={() => void run("切换录制", () => getCallClient().record(chatId, !room.recording))}>
                  {room.recording ? "停止录制" : "开始录制"}
                </Btn>
                <Btn size="sm" disabled={busy} onClick={() => void run("全员静音", async () => { await getCallClient().muteAll(chatId, "audio", true); })}>
                  全员静音
                </Btn>
              </>
            ) : null}
          </div>
        ) : null}
      </div>
    </Modal>
  );
}
