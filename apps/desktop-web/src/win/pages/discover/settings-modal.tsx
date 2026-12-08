import { useEffect, useState } from "react";
import { Icon } from "../../icons";
import { Avatar, Btn, Modal, Switch } from "../../ui";
import { SETTINGS_NAV } from "./fixtures";

/* 发现页 ?modal=settings：基线 12 为内容区内的大设置浮层（左导航 + 账号/存储）。
   遮罩由 ui Modal 的 .wx-overlay 承担，absolute 锚定 .wx-content，只压暗内容区；
   Esc 与点击遮罩均关闭。 */
export function DiscoverSettingsModal({ open, onClose }: { open: boolean; onClose: () => void }) {
  const [nav, setNav] = useState("account");
  const [keepHistory, setKeepHistory] = useState(true);
  const [autoDownload, setAutoDownload] = useState(true);
  const [autoOther, setAutoOther] = useState(true);
  const [sizeLimit, setSizeLimit] = useState("20");

  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        onClose();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open, onClose]);

  return (
    <Modal
      open={open}
      onClose={onClose}
      title={<span />}
      width={656}
      height={560}
      className="wx-dc-setmodal"
    >
      <div className="wx-dc-setmodal__body">
        <nav className="wx-dc-setnav" aria-label="设置分类">
          {SETTINGS_NAV.map((n) => (
            <button
              key={n.id}
              type="button"
              className="wx-dc-setnav__item"
              aria-selected={nav === n.id}
              onClick={() => setNav(n.id)}
            >
              <Icon name={n.icon} size={17} strokeWidth={1.7} />
              {n.name}
            </button>
          ))}
        </nav>

        <div className="wx-dc-setpane">
          {nav === "account" ? (
            <>
              <div className="wx-dc-setgroup">
                <div className="wx-dc-setgroup__label">账号</div>
                <div className="wx-dc-setaccount">
                  <Avatar name="Bear" size={40} radius={6} />
                  <div className="wx-dc-setaccount__main">
                    <span className="wx-dc-setaccount__name">Bear</span>
                    <span className="wx-dc-setaccount__id">wxid_o71a1p5tx4hf12</span>
                  </div>
                  <Btn size="sm" onClick={() => undefined}>退出登录</Btn>
                </div>
                <div className="wx-dc-setrow">
                  <span className="wx-dc-setrow__label">保留聊天记录</span>
                  <Switch checked={keepHistory} onChange={setKeepHistory} label="保留聊天记录" />
                </div>
              </div>

              <div className="wx-dc-setgroup">
                <div className="wx-dc-setgroup__label">存储</div>
                <div className="wx-dc-setrow">
                  <span className="wx-dc-setrow__label">存储空间</span>
                  <Btn size="sm" onClick={() => undefined}>管理</Btn>
                </div>
                <div className="wx-dc-setrow" style={{ alignItems: "flex-start" }}>
                  <span className="wx-dc-setrow__label">
                    存储位置
                    <span className="wx-dc-setpath">D:\software\weixin\xwechat_files</span>
                  </span>
                  <Btn size="sm" onClick={() => undefined}>更改</Btn>
                </div>
                <div className="wx-dc-setrow">
                  <span className="wx-dc-setrow__label">
                    <span className="wx-dc-setrow__inline">
                      自动下载小于
                      <input
                        className="wx-dc-setnum"
                        value={sizeLimit}
                        onChange={(e) => setSizeLimit(e.target.value.replace(/[^\d]/g, ""))}
                        inputMode="numeric"
                        aria-label="自动下载大小上限（MB）"
                      />
                      MB 的文件
                    </span>
                  </span>
                  <Switch checked={autoDownload} onChange={setAutoDownload} label="自动下载小于指定大小的文件" />
                </div>
                <div className="wx-dc-setrow" style={{ alignItems: "flex-start" }}>
                  <span className="wx-dc-setrow__label">
                    自动下载在其他设备查看过的内容
                    <span className="wx-dc-setrow__desc">内容包括「图片、视频和文件」</span>
                  </span>
                  <Switch checked={autoOther} onChange={setAutoOther} label="自动下载在其他设备查看过的内容" />
                </div>
                <div className="wx-dc-setfooter">
                  <Btn onClick={() => undefined}>清空全部聊天记录</Btn>
                </div>
              </div>
            </>
          ) : (
            <div style={{ padding: "24px 8px", color: "var(--wx-text-secondary)", fontSize: "var(--wx-fs-13)" }}>
              「{SETTINGS_NAV.find((n) => n.id === nav)?.name}」由设置页组实现（本地演示态）。
            </div>
          )}
        </div>
      </div>
    </Modal>
  );
}
