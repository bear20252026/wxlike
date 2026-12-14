import { useEffect, useState } from "react";
import { Icon } from "../../icons";
import { Avatar, Btn, Modal, useToast } from "../../ui";
import { useAuth, useDesktopAppService } from "../../service";
import { SETTINGS_NAV } from "./discover-config";

/* 发现页 ?modal=settings：基线 12 为内容区内的大设置浮层（左导航 + 账号/存储）。
   遮罩由 ui Modal 的 .wx-overlay 承担，absolute 锚定 .wx-content，只压暗内容区；
   Esc 与点击遮罩均关闭。
   P3-S2 Task4：账号区只展示真实 auth.account（不再硬编码 Bear/wxid）；
   存储/偏好等未在本浮层接入的能力一律显式说明并禁用，不放假控件/假路径/假 toast。 */
export function DiscoverSettingsModal({ open, onClose }: { open: boolean; onClose: () => void }) {
  const [nav, setNav] = useState("account");
  const svc = useDesktopAppService();
  const auth = useAuth();
  const toast = useToast();
  const [signingOut, setSigningOut] = useState(false);

  // 退出登录：走真实 identity.session.logout（service 内部完成本地会话边界，
  // 宿主闸门观察到 signed_out 后回登录页）；失败如实 toast，不做假成功。
  const signOut = async () => {
    if (signingOut) return;
    setSigningOut(true);
    try {
      await svc.auth.logout();
      toast("已退出登录");
    } catch (e) {
      toast(`退出登录失败：${e instanceof Error ? e.message : String(e)}`);
    } finally {
      setSigningOut(false);
    }
  };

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

  const accountName = auth.account?.name ?? "未登录";
  const accountId = auth.account?.user_id ?? "—";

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
                  <Avatar name={accountName} size={40} radius={6} />
                  <div className="wx-dc-setaccount__main">
                    <span className="wx-dc-setaccount__name">{accountName}</span>
                    <span className="wx-dc-setaccount__id">{accountId}</span>
                  </div>
                  <Btn
                    size="sm"
                    disabled={signingOut || !auth.account}
                    onClick={() => void signOut()}
                  >
                    {signingOut ? "退出中…" : "退出登录"}
                  </Btn>
                </div>
              </div>

              <div className="wx-dc-setgroup">
                <div className="wx-dc-setgroup__label">存储与偏好</div>
                <div className="wx-dc-setrow" style={{ alignItems: "flex-start" }}>
                  <span className="wx-dc-setrow__label">
                    存储空间、存储位置与自动下载偏好
                    <span className="wx-dc-setrow__desc">
                      请前往「设置 → 存储 / 通用」查看与管理；本发现浮层暂未接入这些读写通道。
                    </span>
                  </span>
                </div>
                <div className="wx-dc-setrow">
                  <Btn size="sm" disabled>
                    管理存储
                  </Btn>
                  <Btn size="sm" disabled>
                    更改位置
                  </Btn>
                </div>
              </div>
            </>
          ) : (
            <div
              style={{
                padding: "24px 8px",
                color: "var(--wx-text-secondary)",
                fontSize: "var(--wx-fs-13)",
                lineHeight: "20px",
              }}
            >
              「{SETTINGS_NAV.find((n) => n.id === nav)?.name}」请在主「设置」页查看与配置；
              本发现浮层当前仅提供账号退出。
            </div>
          )}
        </div>
      </div>
    </Modal>
  );
}
