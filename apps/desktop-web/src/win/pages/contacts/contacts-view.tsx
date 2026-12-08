import { useMemo } from "react";
import { Icon } from "../../icons";
import { Avatar, Btn, IconButton, Search, useToast } from "../../ui";
import { go } from "../../router";
import { useBreakpoint } from "../../theme";
import {
  CONTACT_ENTRIES,
  CONTACT_GROUPS_LOCAL,
  CONTACT_INDEX_LETTERS,
  findContact,
  type ContactPerson,
} from "./contacts-data";
import "./contacts.css";

/* 局部星标图标（icons.tsx 暂无 star，列入建议上收） */
function StarIcon({ size = 17 }: { size?: number }) {
  return (
    <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={1.6} strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d="M12 3.5l2.6 5.3 5.9.9-4.3 4.1 1 5.8L12 16.9l-5.2 2.7 1-5.8-4.3-4.1 5.9-.9L12 3.5Z" />
    </svg>
  );
}

/* ---------------- A–Z 索引条 ---------------- */
export function ContactsIndexBar() {
  const jump = (letter: string) => {
    const el = document.getElementById(`contacts-group-${letter}`);
    el?.scrollIntoView({ block: "start" });
  };
  return (
    <div className="contacts-index" role="navigation" aria-label="字母索引">
      {CONTACT_INDEX_LETTERS.map((l) => (
        <button key={l} type="button" className="contacts-index__letter" onClick={() => jump(l)} aria-label={`跳到 ${l}`}>
          {l}
        </button>
      ))}
    </div>
  );
}

/* ---------------- 列表主体（shell 列与 Compact 单列共用） ---------------- */
export function ContactsListBody({ onPick, selectedId }: { onPick?: (id: string) => void; selectedId?: string }) {
  const toast = useToast();
  const pick = (p: ContactPerson) => {
    if (onPick) onPick(p.id);
    else go(`/contacts/${p.id}`);
  };

  return (
    <>
      <button
        type="button"
        className="wx-btn contacts-manage"
        onClick={() => toast("演示态不可保存：通讯录管理仅在连接真实服务后生效")}
      >
        <Icon name="contacts" size={17} />
        通讯录管理
      </button>

      {CONTACT_ENTRIES.map((e) => (
        <button
          key={e.id}
          type="button"
          className="contacts-entry"
          onClick={() => toast(`演示态不可保存：${e.label}仅在连接真实服务后生效`)}
        >
          <span className="contacts-entry__chev">
            <Icon name="chevronRight" size={15} />
          </span>
          <span className="contacts-entry__label">{e.label}</span>
          {e.badge != null && e.badge > 0 ? (
            <span className="wx-badge">{e.badge}</span>
          ) : e.count != null && e.count > 0 ? (
            <span className="contacts-entry__count">{e.count}</span>
          ) : null}
        </button>
      ))}

      <button type="button" className="contacts-section-head" aria-expanded="true">
        <span className="contacts-section-head__chev">
          <Icon name="chevronDown" size={15} />
        </span>
        <span className="contacts-section-head__label">联系人</span>
        <span className="contacts-section-head__count">56</span>
      </button>

      <button
        type="button"
        className="contacts-star"
        onClick={() => toast("演示态不可保存：星标朋友仅在连接真实服务后生效")}
      >
        <span className="contacts-star__ico">
          <StarIcon size={17} />
        </span>
        星标朋友
      </button>

      {CONTACT_GROUPS_LOCAL.map((g) => (
        <section key={g.letter} id={`contacts-group-${g.letter}`}>
          <div className="contacts-group-label">{g.letter}</div>
          {g.people.map((p) => (
            <div
              key={p.id}
              className="wx-row contacts-person"
              role="button"
              tabIndex={0}
              aria-selected={selectedId === p.id}
              onClick={() => pick(p)}
              onKeyDown={(e) => {
                if (e.key === "Enter" || e.key === " ") {
                  e.preventDefault();
                  pick(p);
                }
              }}
            >
              <Avatar name={p.name} size={38} radius={4} />
              <div className="wx-row__main">
                <div className="wx-row__top">
                  <span className="wx-row__name">{p.name}</span>
                </div>
                {p.sub ? <div className="wx-row__sub">{p.sub}</div> : null}
              </div>
            </div>
          ))}
        </section>
      ))}
    </>
  );
}

/* ---------------- Compact 档：内容区单列铺满（25 用例） ---------------- */
export function ContactsCompactList() {
  return (
    <div className="wx-content contacts-compact">
      <div className="contacts-compact__head">
        <Search placeholder="搜索" />
      </div>
      <div className="contacts-compact__body">
        <ContactsListBody selectedId="p-helen" />
      </div>
      <ContactsIndexBar />
    </div>
  );
}

/* ---------------- 内容区空态水印 ---------------- */
export function ContactsWatermark() {
  return (
    <div className="contacts-watermark" aria-hidden="true">
      <svg width="128" height="104" viewBox="0 0 128 104" fill="none">
        <ellipse cx="52" cy="52" rx="34" ry="28" stroke="currentColor" strokeWidth="4" />
        <ellipse cx="76" cy="62" rx="34" ry="28" stroke="currentColor" strokeWidth="4" />
        <circle cx="42" cy="48" r="3.4" fill="currentColor" />
        <circle cx="60" cy="48" r="3.4" fill="currentColor" />
        <circle cx="66" cy="58" r="3.4" fill="currentColor" />
        <circle cx="84" cy="58" r="3.4" fill="currentColor" />
      </svg>
    </div>
  );
}

/* ---------------- 联系人资料卡（宽版选中后） ---------------- */
export function ContactsDetail({ id }: { id?: string }) {
  const toast = useToast();
  const { bp } = useBreakpoint();
  const compact = bp === "compact" || bp === "mini";
  const person = useMemo(() => findContact(id), [id]);

  if (!id) return <ContactsWatermark />;

  const name = person?.name ?? "联系人";
  const sub = person?.sub ?? "WxLike 联系人";

  return (
    <div className="contacts-detail">
      {compact && (
        <div className="contacts-detail__back">
          <IconButton icon="arrowLeft" label="返回通讯录" onClick={() => go("/contacts")} />
        </div>
      )}
      <div className="contacts-profile">
        <div className="contacts-profile__head">
          <Avatar name={name} size={56} radius={6} />
          <div style={{ minWidth: 0 }}>
            <div className="contacts-profile__name">{name}</div>
            <div className="contacts-profile__sub">{sub}</div>
          </div>
        </div>
        <div className="contacts-profile__actions">
          <Btn variant="primary" onClick={() => toast("演示态不可保存：发消息仅在连接真实服务后生效")}>
            发消息
          </Btn>
          <Btn onClick={() => toast("演示态不可保存：音视频通话仅在连接真实服务后生效")}>音视频通话</Btn>
        </div>
        <div className="contacts-profile__info">
          <div className="contacts-profile__row">
            <span className="contacts-profile__k">备注</span>
            <span className="contacts-profile__v">{person?.sub ?? "未设置备注"}</span>
          </div>
          <div className="contacts-profile__row">
            <span className="contacts-profile__k">地区</span>
            <span className="contacts-profile__v">中国 · 十堰</span>
          </div>
          <div className="contacts-profile__row">
            <span className="contacts-profile__k">标签</span>
            <span className="contacts-profile__v">朋友</span>
          </div>
          <div className="contacts-profile__row">
            <span className="contacts-profile__k">来源</span>
            <span className="contacts-profile__v">通讯录演示数据</span>
          </div>
        </div>
      </div>
    </div>
  );
}
