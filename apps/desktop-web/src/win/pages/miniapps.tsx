import type { ReactNode } from "react";
import { Icon } from "../icons";
import { IconButton, useToast } from "../ui";
import { MINI_GAMES, MINI_GOV, MINI_MINE, MINI_RECENT, type MiniAppItem, type MiniGameItem } from "./discover/fixtures";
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
