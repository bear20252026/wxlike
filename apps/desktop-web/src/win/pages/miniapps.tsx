import { useEffect, useState, type ReactNode } from "react";
import { Icon } from "../icons";
import { IconButton, useToast } from "../ui";
import { isDemoMode } from "../demo";
import { MINI_GAMES, MINI_GOV, MINI_MINE, MINI_RECENT, type MiniAppItem, type MiniGameItem } from "./discover/fixtures";
import { listMiniApps, type MiniAppRecord } from "./discover/discover-api";
import { NotImplemented, SecondaryEmpty, SecondaryError, SecondaryLoading } from "./discover/secondary-ui";
import "./discover/discover.css";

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

function MaApp({ item }: { item: MiniAppItem }) {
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

function MaGame({ game }: { game: MiniGameItem }) {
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
            {MINI_RECENT.map((a) => (
              <MaApp key={a.name} item={a} />
            ))}
          </div>
        </MaCard>

        <MaCard title="我的常用" more="我的小程序" onMore={() => toast("演示态：我的小程序")}>
          <div className="wx-ma-grid">
            {MINI_MINE.map((a) => (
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
            {MINI_GAMES.map((g) => (
              <MaGame key={g.name} game={g} />
            ))}
          </div>
        </MaCard>

        <MaCard title="政务民生" more="更多" onMore={() => toast("演示态：政务民生")}>
          <div className="wx-ma-grid">
            {MINI_GOV.map((a) => (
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
        {/* 桥无 mini.install：常驻说明，安装按钮禁用但点击给出明确反馈，绝不静默/假成功 */}
        <NotImplemented compact detail="当前版本未实现小程序安装：安装包下载与校验通道尚未接入，暂不能安装。" />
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
                  <button
                    type="button"
                    className="wx-ma-install"
                    data-testid="mini-install"
                    aria-disabled="true"
                    title="当前版本未实现小程序安装"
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
                    {a.installedVersion ? "已安装" : "安装"}
                  </button>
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
    </div>
  );
}
