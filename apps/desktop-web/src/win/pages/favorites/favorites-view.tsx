import { Icon } from "../../icons";
import { EmptyState, Search, useToast } from "../../ui";
import { go, useRoute, segments } from "../../router";
import { useBreakpoint } from "../../theme";
import { isDemoMode } from "../../demo";
import { FAV_NAV, FAV_CATEGORY_TITLE, favItemsFor, type FavCardItem, type FavKind } from "./favorites-data";
import { FavIcon } from "./favorites-icons";
import { FavoritesNavHeadReal, FavoritesStorageReal, RealFavoritesCategory } from "./favorites-real";
import "./favorites.css";

/* ---------------- 二级导航 ---------------- */
export function FavoritesNavBody({ active, onPick }: { active: string; onPick?: (id: string) => void }) {
  const pick = (id: string) => {
    if (onPick) onPick(id);
    else go(id === "all" ? "/favorites" : `/favorites/${id}`);
  };
  return (
    <nav className="fav-nav" aria-label="收藏分类">
      {FAV_NAV.map((n) => {
        const isActive = active === n.id;
        return (
          <button
            key={n.id}
            type="button"
            className={"fav-nav__item" + (isActive ? " is-active" : "")}
            aria-selected={isActive}
            onClick={() => pick(n.id)}
          >
            <span className="fav-nav__ico">
              <FavIcon name={n.icon} size={18} />
            </span>
            <span className="fav-nav__label">{n.label}</span>
            {n.chevron && (
              <span className="fav-nav__chev">
                <Icon name="chevronRight" size={15} />
              </span>
            )}
          </button>
        );
      })}
    </nav>
  );
}

export function FavoritesNavHead() {
  // 演示态：原 fixture 头部（DOM/class 不变）；真实态：写笔记走 favorite.add。
  if (!isDemoMode()) return <FavoritesNavHeadReal />;
  return <FavoritesNavHeadDemo />;
}

function FavoritesNavHeadDemo() {
  const toast = useToast();
  return (
    <div className="fav-head">
      <Search placeholder="搜索收藏" />
      <button type="button" className="wx-btn fav-write" onClick={() => toast("写笔记（演示态）")}>
        <FavIcon name="note" size={16} />
        写笔记
      </button>
    </div>
  );
}

export function FavoritesStorage() {
  if (!isDemoMode()) return <FavoritesStorageReal />;
  return <FavoritesStorageDemo />;
}

function FavoritesStorageDemo() {
  return <div className="fav-storage">已使用 72.0M 还剩 1.9G</div>;
}

/** Compact 档：内容区单列铺满导航（27 用例）。 */
export function FavoritesCompactNav({ active }: { active: string }) {
  return (
    <div className="wx-content fav-compact">
      <div className="fav-compact__head">
        <FavoritesNavHead />
      </div>
      <div className="fav-compact__body">
        <FavoritesNavBody active={active} />
      </div>
      <FavoritesStorage />
    </div>
  );
}

/* ---------------- 收藏卡片 ---------------- */
function kindIcon(kind: FavKind): string {
  switch (kind) {
    case "video":
      return "video";
    case "file":
      return "file";
    case "image":
      return "image";
    case "chat":
      return "chat";
    case "voice":
      return "mic";
    case "channels":
      return "video";
    case "mini":
      return "grid";
    default:
      return "link";
  }
}

function FavCard({ item }: { item: FavCardItem }) {
  const toast = useToast();
  return (
    <article className="fav-card" role="button" tabIndex={0} onClick={() => toast("打开收藏（演示态）")}>
      <div className="fav-card__main">
        <div className="fav-card__title">{item.title}</div>
        {item.desc && <div className="fav-card__desc">{item.desc}</div>}
        <div className="fav-card__meta">
          {item.source && (
            <span className="fav-card__source">
              <Icon name="article" size={14} />
              <span className="fav-card__source-name">{item.source}</span>
            </span>
          )}
          {item.source && item.author && <span className="fav-card__sep">|</span>}
          {item.author && <span className="fav-card__author">{item.author}</span>}
        </div>
      </div>
      <div className="fav-card__side">
        <div className="fav-card__thumb">
          <Icon name={kindIcon(item.kind)} size={26} />
          {item.kind === "video" && (
            <span className="fav-card__thumb-play">
              <Icon name="play" size={20} />
            </span>
          )}
        </div>
        <span className="fav-card__date">{item.time}</span>
      </div>
    </article>
  );
}

function MediaGrid() {
  const tiles = [0, 1, 2, 3, 4, 5, 6, 7];
  return (
    <div className="fav-media-grid">
      {tiles.map((i) => (
        <div key={i} className="fav-media-tile">
          <Icon name={i % 3 === 0 ? "video" : "image"} size={30} />
          {i % 3 === 0 && (
            <span className="fav-media-tile__play">
              <Icon name="play" size={22} />
            </span>
          )}
        </div>
      ))}
    </div>
  );
}

function FileList() {
  const files = [
    { name: "base.apk", meta: "APK 36.3MB · 2024年8月12日" },
    { name: "设计规范-v5.pdf", meta: "PDF 2.4MB · 2024年2月8日" },
    { name: "会议纪要.docx", meta: "DOCX 186KB · 2024年1月22日" },
  ];
  return (
    <div className="fav-file-list">
      {files.map((f) => (
        <div key={f.name} className="fav-file-row">
          <span className="fav-file-row__ico">
            <Icon name="file" size={20} />
          </span>
          <div style={{ minWidth: 0 }}>
            <div className="fav-file-row__name">{f.name}</div>
            <div className="fav-file-row__meta">{f.meta}</div>
          </div>
        </div>
      ))}
    </div>
  );
}

/* ---------------- 右侧内容区 ---------------- */
export function FavoritesCategory({ id }: { id?: string }) {
  // 演示态：原 fixture 分类内容（DOM/class 不变）；真实态：favorite.list 投影。
  if (!isDemoMode()) return <RealFavoritesCategory id={id} />;
  return <FavoritesCategoryDemo id={id} />;
}

function FavoritesCategoryDemo({ id }: { id?: string }) {
  const { bp } = useBreakpoint();
  const compact = bp === "compact" || bp === "mini";
  const active = id ?? "all";
  const title = FAV_CATEGORY_TITLE[active] ?? "收藏";
  const items = favItemsFor(active);

  const body = () => {
    if (active === "media") return <MediaGrid />;
    if (active === "file") return <FileList />;
    if (active === "chat" || active === "voice" || active === "channels" || active === "mini" || active === "tags") {
      return <EmptyState icon="box" text={`${title}内容（演示态）`} />;
    }
    if (items.length === 0) return <EmptyState icon="box" text="暂无收藏" />;
    return (
      <div className="fav-cards">
        {items.map((it) => (
          <FavCard key={it.id} item={it} />
        ))}
      </div>
    );
  };

  return (
    <div className="wx-content fav-content">
      <div className="wx-header">
        {compact && (
          <button type="button" className="wx-iconbtn" aria-label="返回收藏导航" onClick={() => go("/favorites")}>
            <Icon name="arrowLeft" size={18} />
          </button>
        )}
        <span className="wx-header__title">{title}</span>
        <div className="wx-header__spacer" />
      </div>
      <div className="fav-scroll">{body()}</div>
    </div>
  );
}

/** 供 shell 列表列推导当前选中分类。 */
export function useFavoritesActive(): string {
  const route = useRoute();
  const seg = segments(route.path);
  return seg[1] ?? "all";
}
