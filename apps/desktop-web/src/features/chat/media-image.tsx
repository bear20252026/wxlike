import { useEffect, useState, type JSX } from "react";
import { createPortal } from "react-dom";
import { ImageOff, Loader2, X } from "lucide-react";
import { useCoreAction } from "../../shell/store";
import { getMediaBlob, mediaUnavailableReason } from "./media-blob";
import { formatBytes } from "./upload";

interface MediaImageProps {
  mediaId: string;
  name?: string;
  size?: number;
  /** 缩略图按钮的 testid；加载/失败态会在其后缀追加 -loading / -error。 */
  testId?: string;
}

type LoadState =
  | { status: "loading" }
  | { status: "ready"; url: string }
  | { status: "error"; reason: string };

/**
 * 聊天图片消息：按 media_id 经 media.blob.get 拉字节（分片拼装与缓存见 media-blob.ts），
 * base64→Blob→objectURL 显示缩略图，点击看大图；卸载/切换 media_id 时 revoke。
 * 失败（NOT_IMPLEMENTED / 未登录 / 媒体不存在等）显式渲染“图片不可用：原因”，
 * 绝不把失败画成空白或成功。
 */
export function MediaImage({ mediaId, name, size, testId }: MediaImageProps): JSX.Element {
  const dispatch = useCoreAction();
  const [load, setLoad] = useState<LoadState>({ status: "loading" });
  const [lightboxOpen, setLightboxOpen] = useState(false);

  useEffect(() => {
    let cancelled = false;
    let objectUrl: string | null = null;
    setLoad({ status: "loading" });
    getMediaBlob(dispatch, mediaId)
      .then((blob) => {
        if (cancelled) return;
        objectUrl = URL.createObjectURL(new Blob([blob.bytes as BlobPart], { type: blob.mime }));
        setLoad({ status: "ready", url: objectUrl });
      })
      .catch((error: unknown) => {
        if (!cancelled) setLoad({ status: "error", reason: mediaUnavailableReason(error) });
      });
    return () => {
      cancelled = true;
      if (objectUrl) URL.revokeObjectURL(objectUrl);
    };
  }, [dispatch, mediaId]);

  useEffect(() => {
    if (!lightboxOpen) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") setLightboxOpen(false);
    };
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, [lightboxOpen]);

  const baseTestId = testId ?? "msg-image";

  if (load.status === "loading") {
    return (
      <span
        className="flex w-[220px] flex-col items-center gap-1.5 rounded-md bg-black/5 p-2 dark:bg-white/10"
        data-testid={`${baseTestId}-loading`}
      >
        <span className="flex h-[92px] w-full items-center justify-center rounded bg-black/5 dark:bg-white/5">
          <Loader2 size={20} className="spin text-[var(--muted)]" aria-label="图片加载中" />
        </span>
        <span className="text-[9.5px] text-[var(--muted)]">图片加载中…</span>
      </span>
    );
  }

  if (load.status === "error") {
    return (
      <span
        role="alert"
        className="flex w-[220px] flex-col items-start gap-1 rounded-md bg-black/5 p-2 text-left dark:bg-white/10"
        data-testid={`${baseTestId}-error`}
      >
        <span className="flex items-center gap-1.5 text-[10px] font-medium text-[var(--danger)]">
          <ImageOff size={14} aria-hidden /> 图片不可用
        </span>
        <span className="text-[9.5px] leading-4 text-[var(--ink-2)]">{load.reason}</span>
        {name ? (
          <span className="max-w-full truncate text-[9px] text-[var(--muted)]">
            {name}
            {typeof size === "number" ? ` · ${formatBytes(size)}` : ""}
          </span>
        ) : null}
      </span>
    );
  }

  return (
    <>
      <button
        type="button"
        onClick={() => setLightboxOpen(true)}
        className="flex w-[220px] flex-col items-start gap-1.5 rounded-md bg-black/5 p-2 text-left dark:bg-white/10"
        data-testid={baseTestId}
        aria-label={`查看大图：${name ?? "图片"}`}
      >
        <span className="flex h-[120px] w-full items-center justify-center overflow-hidden rounded bg-black/5 dark:bg-white/5">
          <img src={load.url} alt={name ?? "聊天图片"} className="max-h-[120px] max-w-full object-contain" />
        </span>
        <span className="flex w-full items-center gap-1 text-[10px] opacity-80">
          <span className="truncate">{name ?? "图片"}</span>
          {typeof size === "number" ? <span className="shrink-0 opacity-70">· {formatBytes(size)}</span> : null}
        </span>
      </button>
      {lightboxOpen
        ? createPortal(
            <div
              className="fixed inset-0 z-50 flex items-center justify-center bg-black/80 p-6"
              data-testid="image-lightbox"
              onClick={() => setLightboxOpen(false)}
            >
              <button
                type="button"
                aria-label="关闭大图"
                className="absolute right-4 top-4 grid h-9 w-9 place-items-center rounded-full bg-white/10 text-white hover:bg-white/20"
                onClick={() => setLightboxOpen(false)}
                data-testid="image-lightbox-close"
              >
                <X size={18} />
              </button>
              <img
                src={load.url}
                alt={name ?? "聊天图片大图"}
                className="max-h-[88vh] max-w-[92vw] rounded object-contain shadow-2xl"
                onClick={(event) => event.stopPropagation()}
              />
            </div>,
            document.body,
          )
        : null}
    </>
  );
}
