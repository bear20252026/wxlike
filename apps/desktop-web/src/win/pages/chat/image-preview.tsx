import { useEffect, useState } from "react";
import { Btn, IconButton, Modal, useToast } from "../../ui";

const THUMBS = [0, 1, 2, 3, 4, 5];

/** Send-image preview overlay: large neutral placeholder + bottom thumbnail strip
 *  + cancel/send actions. Geometry/radius mirror the reference intent; blocks are
 *  neutral gradient placeholders (no real image assets). */
export function ImagePreviewLayer({ open, onClose }: { open: boolean; onClose: () => void }) {
  const [active, setActive] = useState(0);
  const toast = useToast();

  // Integration shim: suppress the overlays-group placeholder ImagePreview that
  // main.tsx mounts globally for ?preview=1 (see chat.css body[data-chat-preview]).
  useEffect(() => {
    if (!open) return;
    document.body.dataset.chatPreview = "1";
    return () => {
      delete document.body.dataset.chatPreview;
    };
  }, [open]);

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
            toast("已发送（本地演示态）");
            onClose();
          }}
        >
          发送
        </Btn>
      </div>
    </Modal>
  );
}
