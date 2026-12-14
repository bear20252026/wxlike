import { useEffect, useState, type ReactNode } from "react";
import { Icon } from "../icons";
import { Btn, IconButton, Modal, useToast } from "../ui";
import { ServiceError } from "../service";
import { isDemoMode } from "../demo";
import { listMiniApps, uninstallMiniApp, type MiniAppRecord } from "./discover/discover-api";
import { NotImplemented, SecondaryEmpty, SecondaryError, SecondaryLoading } from "./discover/secondary-ui";
import "./discover/discover.css";

/* 演示种子仅在显式 demo 模式下动态加载（独立 chunk，不进生产静态依赖图）。 */
type DemoFixtures = typeof import("../demo/discover-fixtures");

function useDemoFixtures(): DemoFixtures | null {
  const [fx, setFx] = useState<DemoFixtures | null>(null);
  useEffect(() => {
    let alive = true;
    void import("../demo/discover-fixtures").then((m) => {
      if (alive) setFx(m);
    });
    return () => {
      alive = false;
    };
  }, []);
  return fx;
}

/**
 * 小程序页（基线 13 深色宽 / 29 浅色窄）：
 * 最近使用网格 + 我的常用 + 小游戏分组（权益条 + 封面占位）+ 政务民生，
 * 卡片圆角/占位块 1:1 对齐；深色保留深色卡片 + 品牌绿强调，不反色。
 */

function MaCard({ title, more, onMore, children }: { title: string; more?: string; onMore?: () => void; children: ReactNode }) {
  return (
    <section className="wx-ma-card">
      <div className="wx-ma-card__head">
        <span className="wx-ma-card__title">{title}</span>
        {more && (
          <button type="button" className="wx-ma-card__more" onClick={onMore}>
            {more}
            <Icon name="chevronRight" size={13} />
          </button>
        )}
      </div>
      {children}
    </section>
  );
}

function MaApp({ item }: { item: DemoFixtures["MINI_RECENT"][number] }) {
  const toast = useToast();
  return (
    <button type="button" className="wx-ma-app" onClick={() => toast(`「${item.name}」小程序由容器组承接（本地演示态）`)}>
      <span className="wx-ma-app__icon">
        <Icon name={item.icon} size={24} className={"wx-dc-ic--" + item.tone} strokeWidth={1.7} />
      </span>
      <span className="wx-ma-app__label">{item.name}</span>
    </button>
  );
}

function MaGame({ game }: { game: DemoFixtures["MINI_GAMES"][number] }) {
  const toast = useToast();
  return (
    <button type="button" className="wx-ma-game" onClick={() => toast(`「${game.name}」小游戏由容器组承接（本地演示态）`)}>
      <span className="wx-ma-game__cover">
        <span className="wx-ma-game__tag">{game.tag}</span>
        <Icon name={game.icon} size={34} strokeWidth={1.3} />
      </span>
      <span className="wx-ma-game__title">{game.name}</span>
      <span className={"wx-ma-game__sub" + (game.rank ? " wx-ma-game__sub--rank" : "")}>{game.sub}</span>
    </button>
  );
}

export function MiniAppsContent() {
  // 演示态：原 fixture 小程序页（DOM/class 不变）；真实态：mini.list 投影，安装能力禁用。
  if (!isDemoMode()) return <MiniAppsReal />;
  return <MiniAppsContentDemo />;
}

function MiniAppsContentDemo() {
  const toast = useToast();
  const fx = useDemoFixtures();
  if (!fx) {
    return (
      <div className="wx-content wx-ma-content">
        <div className="wx-ma-scroll">
          <SecondaryLoading text="演示数据加载中…" />
        </div>
      </div>
    );
  }
  return (
    <div className="wx-content wx-ma-content">
      <div className="wx-header">
        <span className="wx-header__title">小程序</span>
        <div className="wx-header__spacer" />
        <div className="wx-header__actions">
          <IconButton icon="search" label="搜索小程序" onClick={() => toast("演示态：搜索小程序")} />
        </div>
      </div>
      <div className="wx-ma-scroll">
        <MaCard title="最近使用" more="更多" onMore={() => toast("演示态：全部最近使用")}>
          <div className="wx-ma-grid">
            {fx.MINI_RECENT.map((a) => (
              <MaApp key={a.name} item={a} />
            ))}
          </div>
        </MaCard>

        <MaCard title="我的常用" more="我的小程序" onMore={() => toast("演示态：我的小程序")}>
          <div className="wx-ma-grid">
            {fx.MINI_MINE.map((a) => (
              <MaApp key={a.name} item={a} />
            ))}
          </div>
        </MaCard>

        <MaCard title="小游戏" more="今日推荐好游" onMore={() => toast("演示态：今日推荐好游")}>
          <div className="wx-ma-benefit">
            <Icon name="box" size={16} strokeWidth={1.8} />
            游戏权益
          </div>
          <div className="wx-ma-games">
            {fx.MINI_GAMES.map((g) => (
              <MaGame key={g.name} game={g} />
            ))}
          </div>
        </MaCard>

        <MaCard title="政务民生" more="更多" onMore={() => toast("演示态：政务民生")}>
          <div className="wx-ma-grid">
            {fx.MINI_GOV.map((a) => (
              <MaApp key={a.name} item={a} />
            ))}
          </div>
        </MaCard>
      </div>
    </div>
  );
}

/* ---------------- 真实态（mini.list；桥无 mini.install） ---------------- */

const KNOWN_MINI_ICONS = new Set([
  "grid", "plugin", "store", "scan", "qr", "send", "hand", "folder", "file", "image", "video", "music", "phone", "contacts", "compass", "bookmark", "star", "gift", "box",
]);

function MiniAppsReal() {
  const [apps, setApps] = useState<MiniAppRecord[] | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<unknown>(null);
  const [q, setQ] = useState("");
  const [showSearch, setShowSearch] = useState(false);
  const [blocked, setBlocked] = useState<string | null>(null);
  const [reloadKey, setReloadKey] = useState(0);
  // 详情弹窗 + 真实卸载（mini.uninstall）；安装在桥/服务端均缺失，只禁用说明。
  const [detail, setDetail] = useState<MiniAppRecord | null>(null);
  const [confirming, setConfirming] = useState(false);
  const [uninstalling, setUninstalling] = useState(false);
  const [uninstallError, setUninstallError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    setLoading(true);
    setError(null);
    listMiniApps()
      .then((rows) => alive && setApps(rows))
      .catch((e) => alive && setError(e))
      .finally(() => alive && setLoading(false));
    return () => {
      alive = false;
    };
  }, [reloadKey]);

  const filtered = (apps ?? []).filter((a) => !q.trim() || a.name.includes(q.trim()));

  const openDetail = (a: MiniAppRecord, confirm = false) => {
    setDetail(a);
    setConfirming(confirm);
    setUninstallError(null);
  };

  const closeDetail = () => {
    if (uninstalling) return;
    setDetail(null);
    setConfirming(false);
    setUninstallError(null);
  };

  const doUninstall = async () => {
    if (!detail) return;
    setUninstalling(true);
    setUninstallError(null);
    try {
      // 真实 mini.uninstall（桥 mini.inc → DELETE /api/mini-installs/{app_id}）。
      await uninstallMiniApp(detail.appId);
      const name = detail.name;
      setDetail(null);
      setConfirming(false);
      setNotice(`已卸载「${name}」`);
      // 以服务端列表为准重新拉取，不做本地假移除。
      setReloadKey((k) => k + 1);
    } catch (e) {
      setUninstallError(e instanceof ServiceError ? e.message : e instanceof Error ? e.message : "卸载失败，请稍后重试");
    } finally {
      setUninstalling(false);
    }
  };

  return (
    <div className="wx-content wx-ma-content">
      <div className="wx-header">
        <span className="wx-header__title">小程序</span>
        <div className="wx-header__spacer" />
        <div className="wx-header__actions">
          <IconButton icon="search" label="筛选小程序" onClick={() => setShowSearch((v) => !v)} />
        </div>
      </div>
      {showSearch && (
        <div style={{ padding: "8px 16px 0" }}>
          <input
            className="wx-input"
            placeholder="按名称筛选小程序"
            value={q}
            onChange={(e) => setQ(e.target.value)}
            aria-label="筛选小程序"
          />
        </div>
      )}
      <div className="wx-ma-scroll">
        {/* 桥无 mini.install（服务端 POST 诚实 501）：常驻说明，安装按钮禁用但点击给出明确反馈，绝不静默/假成功。
            已安装应用走真实 mini.uninstall，见卡片「卸载」与详情弹窗。 */}
        <NotImplemented compact detail="当前版本不支持安装：桥层未提供 mini.install 动作，服务端安装接口因安装包二进制下载与 sha256 校验通道缺失而返回 501；已安装应用可在卡片或详情中卸载。" />
        {notice && (
          <div className="wx-ma-notice" role="status">
            <Icon name="checkCircle" size={15} />
            <span>{notice}</span>
            <button type="button" className="wx-ma-notice__close" aria-label="关闭提示" onClick={() => setNotice(null)}>
              <Icon name="close" size={13} />
            </button>
          </div>
        )}
        {loading ? (
          <SecondaryLoading text="正在加载小程序…" />
        ) : error ? (
          <SecondaryError error={error} onRetry={() => setReloadKey((k) => k + 1)} />
        ) : filtered.length === 0 ? (
          <SecondaryEmpty text="暂无小程序" />
        ) : (
          <MaCard title="小程序列表">
            <div className="wx-ma-grid">
              {filtered.map((a) => (
                <div key={a.appId} className="wx-ma-app" style={{ cursor: "default" }}>
                  <span className="wx-ma-app__icon">
                    <Icon name={a.icon && KNOWN_MINI_ICONS.has(a.icon) ? a.icon : "grid"} size={24} strokeWidth={1.7} />
                  </span>
                  <span className="wx-ma-app__label">{a.name}</span>
                  <div className="wx-ma-app__actions">
                    <button type="button" className="wx-ma-detail-btn" data-testid="mini-detail" onClick={() => openDetail(a)}>
                      详情
                    </button>
                    {a.installedVersion ? (
                      <button
                        type="button"
                        className="wx-ma-install"
                        data-testid="mini-uninstall"
                        title="卸载该小程序"
                        onClick={() => openDetail(a, true)}
                        style={{
                          marginTop: 6,
                          border: "1px solid var(--wx-border-divider)",
                          background: "var(--wx-bg-card)",
                          color: "var(--wx-danger)",
                          borderRadius: 6,
                          fontSize: 12,
                          padding: "3px 10px",
                          cursor: "pointer",
                        }}
                      >
                        卸载
                      </button>
                    ) : (
                      <button
                        type="button"
                        className="wx-ma-install"
                        data-testid="mini-install"
                        aria-disabled="true"
                        title="当前版本不支持安装"
                        onClick={() => setBlocked(a.appId)}
                        style={{
                          marginTop: 6,
                          border: "1px solid var(--wx-border-divider)",
                          background: "var(--wx-bg-card)",
                          color: "var(--wx-text-tertiary)",
                          borderRadius: 6,
                          fontSize: 12,
                          padding: "3px 10px",
                          cursor: "not-allowed",
                          opacity: 0.7,
                        }}
                      >
                        安装
                      </button>
                    )}
                  </div>
                </div>
              ))}
            </div>
          </MaCard>
        )}
        {blocked && (
          <div style={{ padding: "0 16px 16px" }}>
            <NotImplemented detail="当前版本未实现小程序安装，点击不会发起任何安装请求。" compact />
          </div>
        )}
      </div>

      <Modal
        open={detail !== null}
        onClose={closeDetail}
        title={detail?.name}
        width={420}
        footer={
          detail?.installedVersion ? (
            confirming ? (
              <div style={{ display: "flex", justifyContent: "flex-end", gap: 8 }}>
                <Btn size="sm" onClick={() => setConfirming(false)} disabled={uninstalling}>
                  取消
                </Btn>
                <Btn size="sm" variant="danger" disabled={uninstalling} onClick={() => void doUninstall()}>
                  {uninstalling ? "卸载中…" : "确认卸载"}
                </Btn>
              </div>
            ) : (
              <Btn size="sm" variant="danger" onClick={() => setConfirming(true)}>
                卸载
              </Btn>
            )
          ) : (
            <Btn size="sm" disabled>
              安装（当前版本不支持）
            </Btn>
          )
        }
      >
        {detail && (
          <div className="wx-ma-detail">
            <div className="wx-ma-detail__head">
              <span className="wx-ma-app__icon">
                <Icon name={detail.icon && KNOWN_MINI_ICONS.has(detail.icon) ? detail.icon : "grid"} size={26} strokeWidth={1.7} />
              </span>
              <div className="wx-ma-detail__meta">
                <div className="wx-ma-detail__name">{detail.name}</div>
                {detail.installedVersion ? (
                  <div className="wx-ma-detail__ver">已安装版本 {detail.installedVersion}</div>
                ) : (
                  <div className="wx-ma-detail__ver">未安装</div>
                )}
              </div>
            </div>
            {detail.description && <p className="wx-ma-detail__desc">{detail.description}</p>}
            {!detail.installedVersion && (
              <div className="wx-ma-detail__reason" role="note">
                当前版本不支持安装：桥层未提供 mini.install 动作，服务端安装接口因安装包二进制下载与 sha256
                校验通道缺失而返回 501。已安装应用可在本详情或卡片中卸载。
              </div>
            )}
            {uninstallError && (
              <div className="wx-ma-detail__error" role="alert">
                {uninstallError}
              </div>
            )}
          </div>
        )}
      </Modal>
    </div>
  );
}
