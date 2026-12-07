/**
 * 视频「播放信息」面板（第八轮）。
 *
 * 最小真实入口：feed 条目上的「播放信息」按钮打开本弹窗，按该条目的真实
 * video_id（feed 行 id 映射而来，不造假 id）调 video.meta（ports.meta），
 * 只展示 VideoMeta 实际返回的字段：时长、分辨率、源大小、编码、转码清晰度。
 * 服务端 meta 不返回作者/播放数（那些在 feed/stats），这里不占位编造。
 *
 * 弹窗打开且有 video_id 时注册 "video-meta" resume，重连后复用同一个 loadMeta；
 * 关闭即卸载注销。失败在弹窗内 Banner 可见，成功才替换旧数据。
 */

import { useCallback, useEffect, useState } from "react";
import { errorText } from "../../lib/http";
import type { VideoFeedItem, VideoMeta, VideoPorts } from "./model";
import { Banner, GhostButton, Modal } from "../content/ui";
import { useResumeOnReconnect } from "../../shell/resume-registry";

function formatDuration(ms: number): string {
  if (!Number.isFinite(ms) || ms < 0) return String(ms);
  const totalSeconds = Math.round(ms / 1000);
  const minutes = Math.floor(totalSeconds / 60);
  const seconds = totalSeconds % 60;
  return `${minutes}:${String(seconds).padStart(2, "0")}`;
}

function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return String(bytes);
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KB", "MB", "GB"];
  let value = bytes / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value.toFixed(1)} ${units[unit]}`;
}

export function VideoMetaDialog({
  ports,
  video,
  onClose,
}: {
  ports: VideoPorts;
  video: VideoFeedItem;
  onClose: () => void;
}) {
  const [meta, setMeta] = useState<VideoMeta | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState("");

  const loadMeta = useCallback(async () => {
    setLoading(true);
    setError("");
    try {
      const row = await ports.meta(video.video_id);
      // 先成功再替换；失败保留上一次 meta（首次为 null，不冒充“无信息”）。
      setMeta(row);
    } catch (err) {
      setMeta(null);
      setError(errorText(err));
    } finally {
      setLoading(false);
    }
  }, [ports, video.video_id]);

  useEffect(() => {
    void loadMeta();
  }, [loadMeta]);

  // 组件仅在详情弹窗打开时挂载，注册天然按“当前有 video 上下文”条件进行。
  useResumeOnReconnect("video-meta", loadMeta);

  return (
    <Modal title={`播放信息 · ${video.title}`} onClose={onClose}>
      <div className="space-y-2 text-sm" data-testid="video-meta-dialog">
        <p className="font-mono text-xs text-zinc-400">{video.video_id}</p>

        {loading ? (
          <p className="text-xs text-zinc-400" data-testid="video-meta-loading">
            加载中…
          </p>
        ) : null}

        {error ? <Banner tone="error" text={error} /> : null}

        {meta ? (
          <dl className="space-y-1.5" data-testid="video-meta-body">
            {typeof meta.duration_ms === "number" ? (
              <MetaRow label="时长" value={formatDuration(meta.duration_ms)} />
            ) : null}
            {meta.width && meta.height ? (
              <MetaRow label="分辨率" value={`${meta.width}×${meta.height}`} />
            ) : null}
            {typeof meta.source_size === "number" ? (
              <MetaRow label="源文件大小" value={formatBytes(meta.source_size)} />
            ) : null}
            {meta.video_codec ? <MetaRow label="视频编码" value={meta.video_codec} /> : null}
            {meta.audio_codec ? <MetaRow label="音频编码" value={meta.audio_codec} /> : null}
            {meta.renditions && meta.renditions.length > 0 ? (
              <div>
                <dt className="text-xs text-zinc-400">转码清晰度</dt>
                <dd className="mt-1 flex flex-wrap gap-1">
                  {meta.renditions.map((rendition, index) => (
                    <span
                      key={`${rendition.height}-${rendition.width}-${index}`}
                      className="rounded bg-zinc-100 px-1.5 py-0.5 font-mono text-[11px] text-zinc-700"
                      data-testid="video-meta-rendition"
                    >
                      {rendition.height}p
                      {typeof rendition.bandwidth === "number"
                        ? ` · ${Math.round(rendition.bandwidth / 1000)}kbps`
                        : ""}
                    </span>
                  ))}
                </dd>
              </div>
            ) : null}
          </dl>
        ) : null}

        {!loading && !error && meta === null ? (
          <p className="text-xs text-zinc-400">未返回播放信息。</p>
        ) : null}

        <div className="flex justify-end">
          <GhostButton onClick={onClose}>关闭</GhostButton>
        </div>
      </div>
    </Modal>
  );
}

function MetaRow({ label, value }: { label: string; value: string }) {
  return (
    <div className="flex items-center justify-between gap-3">
      <dt className="text-xs text-zinc-400">{label}</dt>
      <dd className="font-mono text-xs text-zinc-700">{value}</dd>
    </div>
  );
}
