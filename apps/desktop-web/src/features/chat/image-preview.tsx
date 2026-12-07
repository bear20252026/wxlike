import type { JSX } from "react";
import { ImageIcon, X } from "lucide-react";
import { Button } from "../../shell/ui";
import { formatBytes } from "./upload";

export interface ImagePreviewProps {
  name: string;
  size: number;
  mime?: string;
  /** 本地 objectURL 缩略图；读不到字节时为 null，退化为图标占位。 */
  thumbnailUrl: string | null;
  /** 确认后上传+发送进行中：禁用取消与发送，避免重复提交。 */
  sending: boolean;
  onCancel: () => void;
  onConfirm: () => void;
}

/**
 * 选图后的发送前预览态：缩略图 + 文件名/大小 + 取消/发送。
 * 仅在用户点“发送”后才允许 composer 调 media.upload.begin/part/complete。
 */
export function ImagePreview({ name, size, mime, thumbnailUrl, sending, onCancel, onConfirm }: ImagePreviewProps): JSX.Element {
  return (
    <div
      className="mb-1.5 flex items-center gap-2.5 rounded border border-[var(--line-strong)] bg-[var(--surface)] p-2"
      data-testid="image-preview"
    >
      <span className="grid h-12 w-12 shrink-0 place-items-center overflow-hidden rounded bg-black/5 dark:bg-white/10">
        {thumbnailUrl ? (
          <img src={thumbnailUrl} alt="" className="h-full w-full object-cover" data-testid="image-preview-thumb" />
        ) : (
          <ImageIcon size={18} className="opacity-50" aria-hidden />
        )}
      </span>
      <div className="min-w-0 flex-1">
        <p className="truncate text-[10.5px] font-medium text-[var(--ink)]" title={name}>
          {name}
        </p>
        <p className="mt-0.5 truncate text-[9px] text-[var(--muted)]">
          {formatBytes(size)}
          {mime ? ` · ${mime}` : ""}
        </p>
      </div>
      <Button size="sm" variant="ghost" onClick={onCancel} disabled={sending} data-testid="image-preview-cancel">
        <X size={11} /> 取消
      </Button>
      <Button size="sm" variant="primary" onClick={onConfirm} pending={sending} data-testid="image-preview-send">
        发送
      </Button>
    </div>
  );
}
