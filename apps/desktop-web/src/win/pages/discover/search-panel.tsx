/**
 * 发现页搜索面板（R42-A4）。
 *
 * 真实接 search.query：
 * - 输入防抖 300ms；
 * - 竞态保护：每次查询递增 seq，后发先至的旧响应不得覆盖新结果；
 * - 结果按 联系人 / 群聊 / 聊天记录 分组（tab 可按 category 过滤）；
 * - 空态（未输入 / 无结果）、加载态、错误态（可重试）齐全；
 * - 消息结果可跳转对应会话，联系人跳转通讯录；群无稳定会话 id 时不做假跳转。
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { Icon } from "../../icons";
import { go } from "../../router";
import { ServiceError } from "../../service";
import { searchQuery, type SearchHit, type SearchResultGroups } from "./search-api";
import { SecondaryEmpty, SecondaryError, SecondaryLoading } from "./secondary-ui";
import "./discover.css";

const DEBOUNCE_MS = 300;

type TabKey = "all" | "contacts" | "groups" | "messages";

const TABS: Array<{ key: TabKey; label: string; category: string }> = [
  { key: "all", label: "全部", category: "all" },
  { key: "contacts", label: "联系人", category: "contacts" },
  { key: "groups", label: "群聊", category: "groups" },
  { key: "messages", label: "聊天记录", category: "content" },
];

function toServiceError(error: unknown): ServiceError {
  if (error instanceof ServiceError) return error;
  return new ServiceError({
    code: "UNKNOWN",
    message: error instanceof Error ? error.message : "搜索失败",
    actionId: "search.query",
    requestId: "local",
  });
}

function SearchResultRow({ hit }: { hit: SearchHit }) {
  const clickable = Boolean(hit.convId || hit.userId);
  const iconName = hit.kind === "contact" ? "contacts" : hit.kind === "group" ? "box" : "chat";
  const content = (
    <>
      <span className="wx-search-row__icon">
        <Icon name={iconName} size={16} />
      </span>
      <span className="wx-search-row__body">
        <span className="wx-search-row__title">{hit.title}</span>
        {hit.subtitle && <span className="wx-search-row__subtitle">{hit.subtitle}</span>}
        {hit.snippet && <span className="wx-search-row__snippet">{hit.snippet}</span>}
      </span>
      {clickable && <Icon name="chevronRight" size={14} className="wx-search-row__arrow" />}
    </>
  );

  if (hit.convId) {
    return (
      <button
        type="button"
        className="wx-search-row"
        data-testid="search-result-message"
        onClick={() => go(`/chats/${encodeURIComponent(hit.convId as string)}`)}
      >
        {content}
      </button>
    );
  }
  if (hit.userId) {
    return (
      <button type="button" className="wx-search-row" data-testid="search-result-contact" onClick={() => go("/contacts")}>
        {content}
      </button>
    );
  }
  // 群结果在当前桥形状下没有可直接打开的会话 id，如实渲染为不可点击行，不伪造跳转。
  return <div className="wx-search-row is-static" data-testid="search-result-group">{content}</div>;
}

function ResultSection({ title, count, hits }: { title: string; count: number; hits: SearchHit[] }) {
  if (hits.length === 0) return null;
  return (
    <section className="wx-search-section" role="group" aria-label={title}>
      <header className="wx-search-section__head">
        <span>{title}</span>
        <span className="wx-search-section__count">{count}</span>
      </header>
      <div className="wx-search-section__list">
        {hits.map((h) => (
          <SearchResultRow key={`${h.kind}-${h.id}`} hit={h} />
        ))}
      </div>
    </section>
  );
}

export function DiscoverSearchPanel() {
  const [input, setInput] = useState("");
  const [debouncedQuery, setDebouncedQuery] = useState("");
  const [tab, setTab] = useState<TabKey>("all");
  const [phase, setPhase] = useState<"idle" | "loading" | "success" | "error">("idle");
  const [groups, setGroups] = useState<SearchResultGroups>({ contacts: [], groups: [], messages: [] });
  const [error, setError] = useState<ServiceError | null>(null);
  const [retryKey, setRetryKey] = useState(0);
  const seqRef = useRef(0);
  const timerRef = useRef<number | null>(null);

  // 输入防抖：停止输入 DEBOUNCE_MS 后才发起查询。
  useEffect(() => {
    if (timerRef.current) window.clearTimeout(timerRef.current);
    const value = input.trim();
    timerRef.current = window.setTimeout(() => setDebouncedQuery(value), DEBOUNCE_MS);
    return () => {
      if (timerRef.current) window.clearTimeout(timerRef.current);
    };
  }, [input]);

  // 竞态保护 + 真实查询：seq 递增，过期响应（后发先至）一律丢弃。
  useEffect(() => {
    const query = debouncedQuery;
    if (!query) {
      seqRef.current += 1;
      setPhase("idle");
      setGroups({ contacts: [], groups: [], messages: [] });
      setError(null);
      return;
    }
    const seq = ++seqRef.current;
    const category = TABS.find((t) => t.key === tab)?.category ?? "all";
    setPhase("loading");
    setError(null);
    searchQuery(query, category)
      .then((result) => {
        if (seq !== seqRef.current) return; // 已有更新的查询，丢弃旧结果
        setGroups(result);
        setPhase("success");
      })
      .catch((e) => {
        if (seq !== seqRef.current) return;
        setError(toServiceError(e));
        setPhase("error");
      });
    return () => {
      // 卸载时让在途响应失效。
      if (seq === seqRef.current) seqRef.current += 1;
    };
  }, [debouncedQuery, tab, retryKey]);

  const retry = useCallback(() => setRetryKey((k) => k + 1), []);

  const total = groups.contacts.length + groups.groups.length + groups.messages.length;
  const showContacts = tab === "all" || tab === "contacts";
  const showGroups = tab === "all" || tab === "groups";
  const showMessages = tab === "all" || tab === "messages";

  return (
    <div className="wx-search-panel" data-testid="discover-search-panel">
      <div className="wx-search-panel__bar">
        <span className="wx-search-panel__icon">
          <Icon name="search" size={17} />
        </span>
        <input
          className="wx-search-panel__input"
          type="search"
          placeholder="搜索联系人、群聊、聊天记录"
          aria-label="搜索"
          value={input}
          onChange={(e) => setInput(e.target.value)}
          autoFocus
        />
        {input && (
          <button type="button" className="wx-search-panel__clear" aria-label="清空搜索" onClick={() => setInput("")}>
            <Icon name="close" size={14} />
          </button>
        )}
      </div>

      <div className="wx-search-panel__tabs" role="tablist" aria-label="搜索分类">
        {TABS.map((t) => (
          <button
            key={t.key}
            type="button"
            role="tab"
            aria-selected={tab === t.key}
            className={"wx-search-tab" + (tab === t.key ? " is-active" : "")}
            onClick={() => setTab(t.key)}
          >
            {t.label}
          </button>
        ))}
      </div>

      <div className="wx-search-panel__body">
        {phase === "idle" && <SecondaryEmpty text="输入关键词，搜索联系人、群聊与聊天记录" />}
        {phase === "loading" && <SecondaryLoading text="正在搜索…" />}
        {phase === "error" && <SecondaryError error={error} onRetry={retry} />}
        {phase === "success" && total === 0 && <SecondaryEmpty text="未找到相关结果" />}
        {phase === "success" && total > 0 && (
          <>
            {showContacts && <ResultSection title="联系人" count={groups.contacts.length} hits={groups.contacts} />}
            {showGroups && <ResultSection title="群聊" count={groups.groups.length} hits={groups.groups} />}
            {showMessages && <ResultSection title="聊天记录" count={groups.messages.length} hits={groups.messages} />}
          </>
        )}
      </div>
    </div>
  );
}
