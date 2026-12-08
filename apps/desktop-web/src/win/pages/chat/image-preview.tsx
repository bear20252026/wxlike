import { useEffect, useState } from "react";
import { Btn, IconButton, Modal, useToast } from "../../ui";
import { isDemoMode } from "../../demo";
import { useChatRouteParam } from "./use-chat-route";
import { describeError, fetchMediaBlob } from "./media-api";

const THUMBS = [0, 1, 2, 3, 4, 5];

/* ========================================================================== */
/* 演示态：保留 Wave 1 基线 DOM/class（reference 33 待发图片预览）。            */
/* 发送按钮不再假装“已发送”，改为明确的演示态提示。                              */
/* ========================================================================== */

function DemoImagePreviewLayer({ open, onClose }: { open: boolean; onClose: () => void }) {
  const [active, setActive] = useState(0);
  const toast = useToast();

  return (
    <Modal open={open} onClose={onClose} width="100%" height="100%" className="wx-c2-preview-modal">
      <div className="wx-c2-preview-top">
        <span className="wx-c2-preview-top__name">preview-image.png</span>
        <IconButton icon="close" label="关闭预览" onClick={onClose} />
      </div>

      <div className="wx-c2-preview-stage">
        <div className="wx-c2-preview-img" role="img" aria-label="待发送图片预览占位" />
      </div>

      <div className="wx-c2-preview-strip" role="tablist" aria-label="图片缩略图">
        {THUMBS.map((i) => (
          <button
            key={i}
            type="button"
            role="tab"
            aria-selected={active === i}
            className={"wx-c2-preview-thumb" + (active === i ? " is-active" : "")}
            aria-label={`缩略图 ${i + 1}`}
            onClick={() => setActive(i)}
          />
        ))}
      </div>

      <div className="wx-c2-preview-actions">
        <Btn variant="default" onClick={onClose}>
          取消
        </Btn>
        <Btn
          variant="primary"
          onClick={() => {
            // 演示态无真实上传/发送链路：明确提示，不伪造“已发送”。
            toast("演示态不可发送");
          }}
        >
          发送
        </Btn>
      </div>
    </Modal>
  );
}

/* ========================================================================== */
/* 真实态：图片查看器。media 来自消息快照（messages.tsx 点击图片时经路由带入）， */
/* 经 media.blob.get 取真实字节；无 media 参数时给明确空态，不使用 fixture。     */
/* ========================================================================== */

function RealImagePreviewLayer({ open, onClose }: { open: boolean; onClose: () => void }) {
  const media = useChatRouteParam("media");
  const name = useChatRouteParam("name") || "图片";
  const [url, setUrl] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!open) return;
    if (!media) {
      setUrl(null);
      setError(null);
      return;
    }
    let revoked = false;
    let objectUrl: string | null = null;
    setUrl(null);
    setError(null);
    fetchMediaBlob(media)
      .then((blob) => {
        if (revoked) {
          URL.revokeObjectURL(blob.url);
          return;
        }
        objectUrl = blob.url;
        setUrl(blob.url);
      })
      .catch((e) => setError(describeError(e)));
    return () => {
      revoked = true;
      if (objectUrl) URL.revokeObjectURL(objectUrl);
    };
  }, [open, media]);

  return (
    <Modal open={open} onClose={onClose} width="100%" height="100%" className="wx-c2-preview-modal">
      <div className="wx-c2-preview-top">
        <span className="wx-c2-preview-top__name">{name}</span>
        <IconButton icon="close" label="关闭预览" onClick={onClose} />
      </div>

      <div className="wx-c2-preview-stage">
        {error ? (
          <div className="wx-c2-preview-fail" role="alert">
            图片加载失败：{error}
          </div>
        ) : url ? (
          <img className="wx-c2-preview-viewer" src={url} alt={name} />
        ) : (
          <div className="wx-c2-preview-fail">{media ? "图片加载中…" : "未选择要预览的图片消息"}</div>
        )}
      </div>

      <div className="wx-c2-preview-actions">
        {url && (
          <Btn
            variant="default"
            onClick={() => {
              const a = document.createElement("a");
              a.href = url;
              a.download = name;
              document.body.appendChild(a);
              a.click();
              a.remove();
            }}
          >
            下载
          </Btn>
        )}
        <Btn variant="primary" onClick={onClose}>
          关闭
        </Btn>
      </div>
    </Modal>
  );
}

/** Send-image preview overlay: large neutral placeholder + bottom thumbnail strip
 *  + cancel/send actions. Geometry/radius mirror the reference intent; blocks are
 *  neutral gradient placeholders (no real image assets). */
export function ImagePreviewLayer({ open, onClose }: { open: boolean; onClose: () => void }) {
  // Integration shim: suppress the overlays-group placeholder ImagePreview that
  // main.tsx mounts globally for ?preview=1 (see chat.css body[data-chat-preview]).
  useEffect(() => {
    if (!open) return;
    document.body.dataset.chatPreview = "1";
    return () => {
      delete document.body.dataset.chatPreview;
    };
  }, [open]);

  if (isDemoMode()) {
    return <DemoImagePreviewLayer open={open} onClose={onClose} />;
  }
  return <RealImagePreviewLayer open={open} onClose={onClose} />;
}
