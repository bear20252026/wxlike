import { useEffect, useState } from "react";
import { Icon } from "../icons";
import { Avatar, IconButton, Row, Search, useToast } from "../ui";
import { isDemoMode } from "../demo";
import { NotImplemented, SecondaryLoading } from "./discover/secondary-ui";
import "./discover/discover.css";

/* 演示种子数据仅在显式 demo 模式下动态加载（独立 chunk，不进生产静态依赖图）。 */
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
 * 内容号（原公众号）页组：
 * - ArticlesContent：/discover/articles 右侧文章流（常看的号 + 文章卡片：未读点/来源/时间/缩略图占位）。
 * - ArticlesListColumn：同一路由下壳的左侧列表列（搜索 + 内容号选中绿行 + 最近会话，基线 06）。
 * 深色保留「深色卡片 + 品牌绿强调」，不反色。
 */

export function ArticlesListColumn() {
  // 真实态：桥无 articles/publishers 分支，整列明确占位（保留 wx-list 骨架，不白屏）。
  if (!isDemoMode()) return <ArticlesListColumnReal />;
  return <ArticlesListColumnDemo />;
}

function ArticlesListColumnReal() {
  return (
    <section className="wx-list" aria-label="内容号列表">
      <div className="wx-list__head wx-ar-list-head">
        <Search placeholder="搜索" />
        <IconButton icon="plus" label="添加" lg disabled title="当前版本未实现" />
      </div>
      <div className="wx-list__body">
        <NotImplemented compact detail="公众号文章与内容号订阅在当前桌面版本尚未接入，列表暂不可用。" />
      </div>
    </section>
  );
}

function ArticlesListColumnDemo() {
  const toast = useToast();
  const fx = useDemoFixtures();
  if (!fx) {
    return (
      <section className="wx-list" aria-label="内容号列表">
        <div className="wx-list__body">
          <SecondaryLoading text="演示数据加载中…" />
        </div>
      </section>
    );
  }
  return (
    <section className="wx-list" aria-label="内容号列表">
      <div className="wx-list__head wx-ar-list-head">
        <Search placeholder="搜索" />
        <IconButton icon="plus" label="添加" lg onClick={() => toast("演示态：新建内容号会话")} />
      </div>
      <div className="wx-list__body">
        {fx.ARTICLE_LIST_ROWS.map((r) => (
          <Row
            key={r.id}
            brand={r.selected}
            selected={r.selected}
            avatar={<Avatar name={r.initial} size={40} radius={4} />}
            name={r.name}
            sub={r.sub}
            time={r.time}
            badge={r.badge}
            onClick={() => toast(`「${r.name}」会话由聊天页组承接（本地演示态）`)}
          />
        ))}
      </div>
    </section>
  );
}

function SourceRow({ sources }: { sources: DemoFixtures["ARTICLE_SOURCES"] }) {
  const toast = useToast();
  return (
    <div className="wx-ar-sources">
      <div className="wx-ar-sources__label">常看的号</div>
      <div className="wx-ar-sources__row">
        {sources.map((s) => (
          <button
            key={s.name}
            type="button"
            className="wx-ar-src"
            onClick={() => toast(`「${s.name}」主页由内容号详情承接（本地演示态）`)}
          >
            <span className="wx-ar-src__avatar">
              {s.initial}
              {s.dot && <span className="wx-ar-src__dot" />}
            </span>
            <span className="wx-ar-src__name">{s.name}</span>
          </button>
        ))}
      </div>
    </div>
  );
}

function ArticleCard({ a }: { a: DemoFixtures["ARTICLES"][number] }) {
  const toast = useToast();
  return (
    <article className="wx-ar-card">
      <div className="wx-ar-card__body">
        <div className="wx-ar-card__meta">
          <span className="wx-ar-card__src">
            <span className="wx-ar-card__src-avatar">
              {a.initial}
              {a.unread && <span className="wx-ar-unread" style={{ position: "absolute", top: -2, right: -2, border: "2px solid var(--wx-bg-card)" }} />}
            </span>
            <span className="wx-ar-card__src-name">{a.source}</span>
          </span>
          {a.time && <span className="wx-ar-card__time">{a.time}</span>}
          {a.ad && (
            <span className="wx-ar-card__ad">
              广告
              <Icon name="chevronRight" size={12} />
            </span>
          )}
        </div>
        <h3 className="wx-ar-card__title">{a.title}</h3>
        <div className="wx-ar-card__foot">
          {a.more && (
            <button type="button" className="wx-ar-card__more" onClick={() => toast("演示态：展开余下文章")}>
              {a.more}
              <Icon name="chevronRight" size={12} />
            </button>
          )}
        </div>
      </div>
      {a.thumb && (
        <div className="wx-ar-card__thumb" aria-hidden="true">
          <Icon name={a.thumb} size={30} strokeWidth={1.3} />
        </div>
      )}
    </article>
  );
}

export function ArticlesContent() {
  // 真实态：桥无 articles/publishers 分支，整页明确「当前版本未实现」占位（保留版式骨架）。
  if (!isDemoMode()) return <ArticlesContentReal />;
  return <ArticlesContentDemo />;
}

function ArticlesContentReal() {
  return (
    <div className="wx-content wx-ar-content">
      <div className="wx-header">
        <span className="wx-header__title">内容号</span>
        <div className="wx-header__spacer" />
        <div className="wx-header__actions">
          <IconButton icon="search" label="搜索内容" disabled title="当前版本未实现" />
          <IconButton icon="bell" label="通知" disabled title="当前版本未实现" />
          <IconButton icon="account" label="我的" disabled title="当前版本未实现" />
        </div>
      </div>
      <div className="wx-ar-scroll">
        <NotImplemented detail="公众号文章与内容号订阅在当前桌面版本尚未接入，暂无法浏览文章。" />
      </div>
    </div>
  );
}

function ArticlesContentDemo() {
  const toast = useToast();
  const fx = useDemoFixtures();
  if (!fx) {
    return (
      <div className="wx-content wx-ar-content">
        <div className="wx-ar-scroll">
          <SecondaryLoading text="演示数据加载中…" />
        </div>
      </div>
    );
  }
  return (
    <div className="wx-content wx-ar-content">
      <div className="wx-header">
        <span className="wx-header__title">内容号</span>
        <div className="wx-header__spacer" />
        <div className="wx-header__actions">
          <IconButton icon="search" label="搜索内容" onClick={() => toast("演示态：搜索内容号文章")} />
          <IconButton icon="bell" label="通知" onClick={() => toast("演示态：内容号通知")} />
          <IconButton icon="account" label="我的" onClick={() => toast("演示态：我的内容号")} />
        </div>
      </div>
      <div className="wx-ar-scroll">
        <SourceRow sources={fx.ARTICLE_SOURCES} />
        {fx.ARTICLES.map((a) => (
          <ArticleCard key={a.id} a={a} />
        ))}
      </div>
    </div>
  );
}
