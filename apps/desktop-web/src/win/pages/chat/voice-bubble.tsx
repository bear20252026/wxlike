/**
 * 桌面端语音消息气泡（**仅接收/播放**，不做录音与发送）。
 *
 * 数据链路：服务端 history 把 msg.voice 平铺为顶层
 * `{ kind:"voice", media_id, duration_ms, waveform }`；桌面 service 的
 * normalizeMessage 整体透传 body，故这里从 `msg.body` 读取，并防御性兼容
 * 字段落在消息顶层的桥接形状。
 *
 * 播放：经 media.blob.get 取音频字节 → Blob ObjectURL → HTMLAudioElement，
 * 支持播放/暂停、进度点击跳转、时长展示、40 格波形高亮、加载失败重试。
 * 组件卸载时暂停并释放 ObjectURL，不泄漏媒体资源。
 *
 * 桌面端**不提供录音入口**：发送侧 message-kind.ts 仍把 voice 列为 BLOCKED，
 * 录音→上传→发送只在 Android 端实现；报告不得声称桌面可录音。
 */
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { ChatMessage } from "../../service";
import { describeError, fetchMediaBlob } from "./media-api";

type LoadStatus = "loading" | "ready" | "error";

const WAVEFORM_BARS = 40;

/** 把任意波形输入归一化为恰好 40 格、每格 0..100；非法/缺失返回空数组（渲染降级条）。 */
export function normalizeWaveform(raw: unknown): number[] {
  if (!Array.isArray(raw)) return [];
  const nums = raw
    .map((v) => (typeof v === "number" && Number.isFinite(v) ? v : Number.NaN))
    .filter((v) => Number.isFinite(v));
  if (nums.length === 0) return [];
  const clipped = nums.slice(0, WAVEFORM_BARS).map((v) => Math.max(0, Math.min(100, Math.round(v))));
  while (clipped.length < WAVEFORM_BARS) clipped.push(0);
  return clipped;
}

export function formatDuration(ms: number): string {
  const totalSec = Math.max(0, Math.round(ms / 1000));
  const m = Math.floor(totalSec / 60);
  const s = totalSec % 60;
  return `${m}:${String(s).padStart(2, "0")}`;
}

function readTopLevelNumber(msg: ChatMessage, key: string): number | undefined {
  const raw = msg as unknown as Record<string, unknown>;
  const v = raw[key];
  return typeof v === "number" && Number.isFinite(v) ? v : undefined;
}

function readTopLevelValue(msg: ChatMessage, key: string): unknown {
  return (msg as unknown as Record<string, unknown>)[key];
}

export function VoiceMessageBubble({ msg }: { msg: ChatMessage }) {
  const mediaId = typeof msg.body.media_id === "string" ? msg.body.media_id : "";
  const durationMs =
    typeof msg.body.duration_ms === "number" && Number.isFinite(msg.body.duration_ms)
      ? msg.body.duration_ms
      : readTopLevelNumber(msg, "duration_ms") ?? 0;
  // msg 已在依赖数组中，msg.body.waveform 是其嵌套属性，被 eslint 判为冗余依赖；
  // 工厂内对 msg.body.waveform 与顶层 waveform 的读取都由 msg 覆盖，故只保留 [msg]。
  const waveform = useMemo(
    () => normalizeWaveform(msg.body.waveform ?? readTopLevelValue(msg, "waveform")),
    [msg],
  );

  const audioRef = useRef<HTMLAudioElement | null>(null);
  const objectUrlRef = useRef<string | null>(null);
  const [status, setStatus] = useState<LoadStatus>(mediaId ? "loading" : "error");
  const [error, setError] = useState("");
  const [playing, setPlaying] = useState(false);
  const [currentSec, setCurrentSec] = useState(0);
  const [audioDuration, setAudioDuration] = useState(0);
  const [retryKey, setRetryKey] = useState(0);

  useEffect(() => {
    let cancelled = false;
    let audio: HTMLAudioElement | null = null;
    setStatus(mediaId ? "loading" : "error");
    setError("");
    setPlaying(false);
    setCurrentSec(0);
    setAudioDuration(0);

    if (!mediaId) {
      setStatus("error");
      setError("语音尚未上传完成");
      return;
    }

    fetchMediaBlob(mediaId)
      .then((blob) => {
        if (cancelled) {
          URL.revokeObjectURL(blob.url);
          return;
        }
        objectUrlRef.current = blob.url;
        audio = new Audio(blob.url);
        audio.preload = "metadata";
        audio.onloadedmetadata = () => {
          if (cancelled || !audio) return;
          setAudioDuration(Number.isFinite(audio.duration) ? audio.duration : 0);
          setStatus("ready");
        };
        audio.onplay = () => setPlaying(true);
        audio.onpause = () => setPlaying(false);
        audio.onended = () => {
          setPlaying(false);
          if (audio) setCurrentSec(audio.duration || 0);
        };
        audio.ontimeupdate = () => {
          if (audio) setCurrentSec(audio.currentTime);
        };
        audio.onerror = () => {
          if (!cancelled) {
            setStatus("error");
            setError("语音播放失败（媒体格式不受支持或已损坏）");
          }
        };
        audioRef.current = audio;
      })
      .catch((e) => {
        if (!cancelled) {
          setStatus("error");
          setError(describeError(e));
        }
      });

    return () => {
      cancelled = true;
      if (audio) {
        audio.pause();
        audio.removeAttribute("src");
        audio.load();
      }
      audioRef.current = null;
      if (objectUrlRef.current) {
        URL.revokeObjectURL(objectUrlRef.current);
        objectUrlRef.current = null;
      }
    };
  }, [mediaId, retryKey]);

  const togglePlay = useCallback(() => {
    const audio = audioRef.current;
    if (status === "error") {
      setRetryKey((k) => k + 1);
      return;
    }
    if (!audio || status !== "ready") return;
    if (audio.paused) {
      void audio.play().catch(() => {
        setStatus("error");
        setError("播放被浏览器阻止，请再次点击播放");
      });
    } else {
      audio.pause();
    }
  }, [status]);

  const seekTo = useCallback(
    (e: React.MouseEvent<HTMLDivElement>) => {
      const audio = audioRef.current;
      if (!audio || !audio.duration || status !== "ready") return;
      const rect = e.currentTarget.getBoundingClientRect();
      const ratio = Math.min(1, Math.max(0, (e.clientX - rect.left) / rect.width));
      audio.currentTime = ratio * audio.duration;
      setCurrentSec(audio.currentTime);
    },
    [status],
  );

  const totalSec = audioDuration > 0 ? audioDuration : durationMs / 1000;
  const progress =
    audioDuration > 0 ? currentSec / audioDuration : totalSec > 0 ? currentSec / totalSec : 0;

  return (
    <div className="wx-c2-voice" data-voice-media={mediaId}>
      <button
        type="button"
        className="wx-c2-voice__play"
        onClick={togglePlay}
        aria-label={playing ? "暂停语音" : "播放语音"}
        title={playing ? "暂停" : "播放"}
      >
        {status === "loading" ? (
          <span className="wx-c2-voice__spinner" aria-hidden="true" />
        ) : status === "error" ? (
          <svg width="18" height="18" viewBox="0 0 24 24" fill="none" aria-hidden="true">
            <path
              d="M12 8v5M12 16.5v.5"
              stroke="currentColor"
              strokeWidth="2"
              strokeLinecap="round"
            />
            <circle cx="12" cy="12" r="9" stroke="currentColor" strokeWidth="1.8" />
          </svg>
        ) : playing ? (
          <svg width="18" height="18" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
            <rect x="6" y="5" width="4" height="14" rx="1" />
            <rect x="14" y="5" width="4" height="14" rx="1" />
          </svg>
        ) : (
          <svg width="18" height="18" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
            <path d="M8 5.5v13a1 1 0 0 0 1.54.84l10-6.5a1 1 0 0 0 0-1.68l-10-6.5A1 1 0 0 0 8 5.5Z" />
          </svg>
        )}
      </button>

      <div className="wx-c2-voice__main">
        <div
          className={"wx-c2-voice__wave" + (status === "ready" ? " is-clickable" : "")}
          onClick={seekTo}
          role="slider"
          aria-label="语音进度"
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={Math.round(progress * 100)}
        >
          {status === "error" ? (
            <span className="wx-c2-voice__fallback" role="alert">
              {error || "语音加载失败"}
            </span>
          ) : waveform.length === WAVEFORM_BARS ? (
            waveform.map((v, i) => {
              const played = i / WAVEFORM_BARS <= progress;
              const h = 4 + (v / 100) * 14;
              return (
                <span
                  key={i}
                  className={"wx-c2-voice__bar" + (played ? " is-played" : "")}
                  style={{ height: `${h}px` }}
                />
              );
            })
          ) : (
            <span className="wx-c2-voice__fallback">
              {status === "loading" ? "语音加载中…" : "语音消息"}
            </span>
          )}
        </div>
        <div className="wx-c2-voice__meta">
          <span className="wx-c2-voice__time">{formatDuration(totalSec * 1000)}</span>
          {status === "error" && (
            <button type="button" className="wx-c2-voice__retry" onClick={() => setRetryKey((k) => k + 1)}>
              重试
            </button>
          )}
        </div>
      </div>
    </div>
  );
}
