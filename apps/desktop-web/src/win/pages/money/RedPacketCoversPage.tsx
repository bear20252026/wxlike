/**
 * 我的红包封面（对齐截图 attachment_1797083497_4 / _5）。
 *
 * 后端事实（crates/features/commerce/src/config.rs 封面沙箱白名单仅 ["default"]）：
 * - 空 cover_id 允许（=默认封面）；非空未知 id 会被 redpacket.create 以 400 BAD_INPUT 拒绝；
 * - 服务端**没有**自定义封面上传/跨端保存接口。
 * 因此"制作我的封面"在当前版本只做**本地相册选择 + 本地预览**，并明确标注
 * "暂不支持跨端保存/上传"，绝不假装已保存到服务端或可在发红包时使用。
 *
 * 三态：默认封面（可使用）/ 领取空态（暂无更多封面）/ 已失效封面（灰显禁用）。
 */
import { useEffect, useRef, useState } from "react";
import { moneyColors, moneyStyles } from "./money-theme";

export interface CoverItem {
  id: string;
  name: string;
  status: "active" | "expired";
  previewUrl?: string;
}

export interface RedPacketCoversPageProps {
  /** 宿主注入已有封面；缺省仅内置 default 封面。 */
  covers?: CoverItem[];
  onBack?: () => void;
  /** 选择默认封面用于发红包（宿主把 id 回填到 RedPacketFlowPage）。 */
  onUseCover?: (coverId: string) => void;
}

const DEFAULT_COVER: CoverItem = { id: "default", name: "默认封面", status: "active" };

export function RedPacketCoversPage({ covers, onBack, onUseCover }: RedPacketCoversPageProps) {
  const list = covers && covers.length > 0 ? covers : [DEFAULT_COVER];
  const [sheetOpen, setSheetOpen] = useState(false);
  const [localPreview, setLocalPreview] = useState<{ url: string; name: string } | null>(null);
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const objectUrlRef = useRef<string | null>(null);

  useEffect(() => {
    return () => {
      if (objectUrlRef.current) URL.revokeObjectURL(objectUrlRef.current);
    };
  }, []);

  function openAlbum() {
    setSheetOpen(true);
  }

  function pickFromAlbum() {
    setSheetOpen(false);
    fileInputRef.current?.click();
  }

  function onFileChange(e: React.ChangeEvent<HTMLInputElement>) {
    const file = e.target.files?.[0];
    e.target.value = "";
    if (!file) return;
    if (objectUrlRef.current) URL.revokeObjectURL(objectUrlRef.current);
    const url = URL.createObjectURL(file);
    objectUrlRef.current = url;
    setLocalPreview({ url, name: file.name });
  }

  return (
    <div style={moneyStyles.page} data-testid="covers-page">
      <div style={moneyStyles.navBar}>
        <button type="button" style={moneyStyles.navBtn} onClick={onBack}>‹ 返回</button>
        <span style={moneyStyles.navTitle}>我的红包封面</span>
        <span style={{ width: 48 }} />
      </div>

      <div style={moneyStyles.body}>
        {/* 制作我的封面 */}
        <div style={moneyStyles.card}>
          <button
            type="button"
            onClick={openAlbum}
            data-testid="covers-make"
            style={{
              width: "100%",
              border: "none",
              background: "transparent",
              display: "flex",
              alignItems: "center",
              gap: 12,
              cursor: "pointer",
              padding: "4px 0",
            }}
          >
            <span
              style={{
                width: 40,
                height: 40,
                borderRadius: 8,
                background: moneyColors.red,
                color: "#fff",
                fontSize: 22,
                lineHeight: "40px",
                textAlign: "center",
              }}
            >
              +
            </span>
            <span style={{ fontSize: 16, fontWeight: 600, color: moneyColors.ink }}>制作我的封面</span>
            <span style={{ marginLeft: "auto", color: moneyColors.chevron }}>›</span>
          </button>
          <div style={{ ...moneyStyles.caption, marginTop: 8 }}>
            从相册选择图片仅在本机预览；当前封面白名单仅支持默认封面，暂不支持跨端保存与上传。
          </div>
        </div>

        {/* 本地预览（仅本机，明确 BLOCKED） */}
        {localPreview && (
          <div style={moneyStyles.card} data-testid="covers-local-preview">
            <div style={{ fontWeight: 600, marginBottom: 8 }}>本地预览（未上传）</div>
            <img
              src={localPreview.url}
              alt="红包封面本地预览"
              style={{ width: "100%", maxHeight: 220, objectFit: "cover", borderRadius: 8, display: "block" }}
            />
            <div style={{ ...moneyStyles.bannerWarn, marginTop: 10 }}>
              仅本地预览：服务端封面白名单仅 <code>default</code>，自定义封面上传/跨端保存暂不支持（BLOCKED）。
            </div>
            <div style={{ display: "flex", gap: 10, marginTop: 10 }}>
              <button type="button" style={moneyStyles.ghostBtn} onClick={() => setLocalPreview(null)}>
                取消
              </button>
              <button
                type="button"
                style={{ ...moneyStyles.primaryBtn, background: moneyColors.switchOff, cursor: "not-allowed" }}
                disabled
                title="自定义封面上传未接入"
              >
                暂不支持保存
              </button>
            </div>
          </div>
        )}

        {/* 领封面：空态 */}
        <div style={moneyStyles.card}>
          <div style={{ fontWeight: 600, marginBottom: 6 }}>领封面</div>
          <div style={moneyStyles.muted} data-testid="covers-empty">
            暂无更多封面
          </div>
        </div>

        {/* 我的封面 */}
        <div style={moneyStyles.card}>
          <div style={{ fontWeight: 600, marginBottom: 6 }}>我的封面</div>
          {list.map((c) => {
            const expired = c.status === "expired";
            return (
              <div
                key={c.id}
                data-testid={`cover-${c.id}`}
                style={{
                  display: "flex",
                  alignItems: "center",
                  gap: 12,
                  padding: "12px 0",
                  borderBottom: `1px solid ${moneyColors.hair}`,
                  opacity: expired ? 0.45 : 1,
                }}
              >
                <div
                  style={{
                    width: 52,
                    height: 72,
                    borderRadius: 8,
                    background: expired ? moneyColors.switchOff : `linear-gradient(160deg, ${moneyColors.red}, ${moneyColors.gold})`,
                    color: "#fff",
                    display: "flex",
                    alignItems: "center",
                    justifyContent: "center",
                    fontSize: 12,
                    flex: "0 0 auto",
                  }}
                >
                  {c.previewUrl ? (
                    <img src={c.previewUrl} alt={c.name} style={{ width: "100%", height: "100%", objectFit: "cover", borderRadius: 8 }} />
                  ) : (
                    "封面"
                  )}
                </div>
                <div style={{ flex: 1 }}>
                  <div style={{ fontSize: 15, color: moneyColors.ink }}>{c.name}</div>
                  <div style={moneyStyles.caption}>{expired ? "已失效" : "可用"}</div>
                </div>
                {expired ? (
                  <button type="button" disabled style={{ ...moneyStyles.ghostBtn, width: 84, height: 34, cursor: "not-allowed" }}>
                    已失效
                  </button>
                ) : (
                  <button
                    type="button"
                    style={{ ...moneyStyles.primaryBtn, width: 84, height: 34, fontSize: 14 }}
                    onClick={() => onUseCover?.(c.id)}
                    data-testid={`cover-use-${c.id}`}
                  >
                    使用
                  </button>
                )}
              </div>
            );
          })}
        </div>
      </div>

      {/* 相册选择 action sheet（截图 5） */}
      {sheetOpen && (
        <div style={moneyStyles.sheetMask} onClick={() => setSheetOpen(false)} data-testid="covers-sheet">
          <div style={moneyStyles.sheet} onClick={(e) => e.stopPropagation()}>
            <button type="button" style={moneyStyles.sheetAction} onClick={pickFromAlbum} data-testid="covers-pick-album">
              从相册中选择
            </button>
            <button type="button" style={{ ...moneyStyles.sheetAction, borderBottom: "none", marginTop: 8, borderRadius: 8 }} onClick={() => setSheetOpen(false)}>
              取消
            </button>
          </div>
        </div>
      )}

      <input
        ref={fileInputRef}
        type="file"
        accept="image/*"
        style={{ display: "none" }}
        onChange={onFileChange}
        data-testid="covers-file-input"
      />
    </div>
  );
}
