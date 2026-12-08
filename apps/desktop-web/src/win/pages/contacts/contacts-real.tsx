/**
 * 通讯录「真实态」组件（isDemoMode() === false 时渲染）。
 *
 * 数据唯一来源：win/service barrel 的 useContact() / useDesktopAppService()。
 * - 分组（标签）来自 contact.tags，不写死；星标/标签/搜索均走 contact.list(query, star, tag)。
 * - 详情字段全部来自联系人快照；发消息走 conversation.ensure(peerUserId) 再跳会话。
 * - 好友请求 incomingRequests()；accept/decline 由 service 带稳定幂等键，失败快照不变（回滚）并提示。
 * - sendRequest 表单内联校验（VALIDATION）；block 走确认弹窗，成功后列表派生过滤掉 blocked，失败不动列表。
 * - 桥里没有的能力（群聊/内容号/音视频通话）点击给明确「当前版本未实现」提示，不造假数据/假成功。
 *
 * 视觉骨架复用 contacts.css 既有 class；仅在真实态追加请求面板/表单/状态样式。
 */
import { useEffect, useMemo, useState } from "react";
import { Icon } from "../../icons";
import { Avatar, Btn, EmptyState, Modal, Search, useToast } from "../../ui";
import { go } from "../../router";
import { useContact, useDesktopAppService, type Contact, type FriendRequest } from "../../service";
import { ContactsIndexBar } from "./contacts-view";
import { errMessage } from "../settings/settings-shared";

/* ---------------- 工具 ---------------- */

function formatTime(raw: string): string {
  if (!raw) return "";
  const n = Number(raw);
  if (!Number.isFinite(n) || n <= 0) return raw;
  const d = new Date(n);
  if (Number.isNaN(d.getTime())) return raw;
  const pad = (x: number) => String(x).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

function groupByLetter(items: Contact[]): { letter: string; rows: Contact[] }[] {
  const map = new Map<string, Contact[]>();
  for (const c of items) {
    const ch = (c.name || c.user_id || "?").trim().charAt(0).toUpperCase();
    const key = /[A-Z]/.test(ch) ? ch : "#";
    const arr = map.get(key);
    if (arr) arr.push(c);
    else map.set(key, [c]);
  }
  return [...map.entries()]
    .sort((a, b) => (a[0] === "#" ? 1 : b[0] === "#" ? -1 : a[0].localeCompare(b[0])))
    .map(([letter, rows]) => ({ letter, rows }));
}

/* ---------------- 好友请求面板 ---------------- */

function RequestsPanel({ onBack }: { onBack: () => void }) {
  const toast = useToast();
  const svc = useDesktopAppService();
  const { requests, loading, error } = useContact();
  const [busy, setBusy] = useState<Record<string, "accept" | "decline">>({});
  const [userId, setUserId] = useState("");
  const [message, setMessage] = useState("");
  const [formError, setFormError] = useState<string | null>(null);
  const [sending, setSending] = useState(false);

  const setBusyId = (id: string, action: "accept" | "decline" | null) =>
    setBusy((b) => {
      const next = { ...b };
      if (action) next[id] = action;
      else delete next[id];
      return next;
    });

  const accept = async (r: FriendRequest) => {
    setBusyId(r.request_id, "accept");
    try {
      await svc.contact.acceptRequest(r.request_id);
      toast("已接受好友请求");
    } catch (e) {
      // service 失败不修改 requests 快照 → 列表自然回滚；这里明确提示。
      toast(`接受失败，列表未变更：${errMessage(e)}`);
    } finally {
      setBusyId(r.request_id, null);
    }
  };

  const decline = async (r: FriendRequest) => {
    setBusyId(r.request_id, "decline");
    try {
      await svc.contact.declineRequest(r.request_id);
      toast("已拒绝好友请求");
    } catch (e) {
      toast(`拒绝失败，列表未变更：${errMessage(e)}`);
    } finally {
      setBusyId(r.request_id, null);
    }
  };

  const send = async () => {
    const uid = userId.trim();
    if (!uid) {
      setFormError("请输入对方账号（user_id）");
      return;
    }
    if (message.length > 200) {
      setFormError("验证消息不能超过 200 字");
      return;
    }
    setFormError(null);
    setSending(true);
    try {
      await svc.contact.sendRequest(uid, message.trim());
      toast("好友请求已发送");
      setUserId("");
      setMessage("");
    } catch (e) {
      setFormError(errMessage(e));
      toast(`发送失败：${errMessage(e)}`);
    } finally {
      setSending(false);
    }
  };

  return (
    <div className="contacts-requests">
      <button type="button" className="contacts-requests__back" onClick={onBack}>
        <Icon name="arrowLeft" size={15} />
        返回通讯录
      </button>
      <div className="contacts-requests__title">新的朋友</div>

      {loading && requests.length === 0 ? (
        <div className="contacts-state">正在加载好友请求…</div>
      ) : error && requests.length === 0 ? (
        <div className="contacts-state contacts-state--error" role="alert">
          <span>好友请求读取失败：{error.message}</span>
          <Btn size="sm" onClick={() => void svc.contact.incomingRequests()}>
            重试
          </Btn>
        </div>
      ) : requests.length === 0 ? (
        <EmptyState icon="contacts" text="暂无好友请求" />
      ) : (
        <div className="contacts-request-list">
          {requests.map((r) => (
            <div className="contacts-request" key={r.request_id}>
              <Avatar name={r.from.name || r.from.user_id} size={40} radius={8} />
              <div className="contacts-request__main">
                <div className="contacts-request__name">{r.from.name || r.from.user_id}</div>
                <div className="contacts-request__msg">{r.message || "请求添加你为朋友"}</div>
                {r.created_at_ms ? <div className="contacts-request__time">{formatTime(r.created_at_ms)}</div> : null}
              </div>
              <div className="contacts-request__actions">
                <Btn size="sm" variant="primary" disabled={Boolean(busy[r.request_id])} onClick={() => void accept(r)}>
                  {busy[r.request_id] === "accept" ? "处理中…" : "接受"}
                </Btn>
                <Btn size="sm" disabled={Boolean(busy[r.request_id])} onClick={() => void decline(r)}>
                  {busy[r.request_id] === "decline" ? "处理中…" : "拒绝"}
                </Btn>
              </div>
            </div>
          ))}
        </div>
      )}

      <div className="contacts-addform">
        <div className="contacts-addform__title">发起好友请求</div>
        <input
          className="contacts-addform__input"
          value={userId}
          placeholder="对方账号（user_id）"
          aria-label="对方账号"
          onChange={(e) => setUserId(e.target.value)}
        />
        <textarea
          className="contacts-addform__textarea"
          value={message}
          maxLength={200}
          placeholder="验证消息（可选，最多 200 字）"
          aria-label="好友验证消息"
          onChange={(e) => setMessage(e.target.value)}
        />
        {formError ? (
          <div className="contacts-addform__error" role="alert">
            {formError}
          </div>
        ) : null}
        <Btn size="sm" variant="primary" disabled={sending} onClick={() => void send()}>
          {sending ? "发送中…" : "发送请求"}
        </Btn>
      </div>
    </div>
  );
}

/* ---------------- 通讯录列表主体（真实态） ---------------- */

export function RealContactsListBody({ query = "", onPick }: { query?: string; onPick?: (id: string) => void }) {
  const toast = useToast();
  const svc = useDesktopAppService();
  const contact = useContact();
  const [view, setView] = useState<"list" | "requests">("list");
  const [starOnly, setStarOnly] = useState(false);
  const [tagFilter, setTagFilter] = useState<string | null>(null);
  const [collapsed, setCollapsed] = useState(false);

  // 搜索 / 星标 / 标签过滤都走真实 contact.list；参数变化即重新读。
  useEffect(() => {
    void svc.contact
      .list(query.trim() || undefined, starOnly || undefined, tagFilter || undefined)
      .catch(() => {
        /* 错误落入 contact 域快照 error，列表区显式呈现 */
      });
  }, [svc, query, starOnly, tagFilter]);

  // 好友请求只在进入通讯录时拉一次（进入「新的朋友」面板时也可手动 reload）。
  useEffect(() => {
    void svc.contact.incomingRequests().catch(() => {
      /* 同上 */
    });
  }, [svc]);

  const visibleItems = useMemo(() => contact.items.filter((c) => !c.blocked), [contact.items]);
  const groups = useMemo(() => groupByLetter(visibleItems), [visibleItems]);

  const openTag = (tag: string) => {
    setStarOnly(false);
    setTagFilter((cur) => (cur === tag ? null : tag));
    setView("list");
  };

  const pick = (id: string) => {
    if (onPick) onPick(id);
    else go(`/contacts/${id}`);
  };

  if (view === "requests") {
    return <RequestsPanel onBack={() => setView("list")} />;
  }

  return (
    <div className="contacts-listbody">
      <button
        type="button"
        className="wx-btn contacts-manage"
        onClick={() => toast("当前版本未实现：通讯录管理（批量分组/备注编辑未在桌面 service 暴露）")}
      >
        <Icon name="contacts" size={17} />
        通讯录管理
      </button>

      <button type="button" className="contacts-entry" onClick={() => setView("requests")}>
        <span className="contacts-entry__ico">
          <Icon name="contacts" size={18} />
        </span>
        <span className="contacts-entry__label">新的朋友</span>
        {contact.requests.length > 0 ? <span className="contacts-entry__badge">{contact.requests.length}</span> : null}
      </button>

      <button
        type="button"
        className="contacts-entry"
        onClick={() => toast("当前版本未实现：群聊列表（relations.group.* 未在桌面 service 暴露）")}
      >
        <span className="contacts-entry__ico">
          <Icon name="chat" size={18} />
        </span>
        <span className="contacts-entry__label">群聊</span>
      </button>

      {/* 分组（标签）真实来自 contact.tags，不写死 */}
      {contact.tags.map((tag) => (
        <button
          type="button"
          key={tag}
          className={"contacts-entry" + (tagFilter === tag ? " is-active" : "")}
          onClick={() => openTag(tag)}
        >
          <span className="contacts-entry__ico">
            <Icon name="folder" size={18} />
          </span>
          <span className="contacts-entry__label">{tag}</span>
        </button>
      ))}

      <button
        type="button"
        className="contacts-entry"
        onClick={() => toast("当前版本未实现：内容号（无对应桌面 action）")}
      >
        <span className="contacts-entry__ico">
          <Icon name="article" size={18} />
        </span>
        <span className="contacts-entry__label">内容号</span>
      </button>

      <div className="contacts-section-head" onClick={() => setCollapsed((c) => !c)}>
        <span>联系人</span>
        <span className="contacts-section-head__count">{visibleItems.length}</span>
        <Icon name="chevronDown" size={14} className={collapsed ? "is-collapsed" : ""} />
      </div>

      {!collapsed && (
        <>
          <button
            type="button"
            className={"contacts-star" + (starOnly ? " is-active" : "")}
            onClick={() => {
              setTagFilter(null);
              setStarOnly((s) => !s);
            }}
          >
            <span className="contacts-star__ico">
              <Icon name="contacts" size={18} />
            </span>
            <span>星标朋友</span>
          </button>

          {contact.loading && visibleItems.length === 0 ? (
            <div className="contacts-state">正在加载联系人…</div>
          ) : contact.error && visibleItems.length === 0 ? (
            <div className="contacts-state contacts-state--error" role="alert">
              <span>联系人读取失败：{contact.error.message}</span>
              <Btn
                size="sm"
                onClick={() =>
                  void svc.contact.list(query.trim() || undefined, starOnly || undefined, tagFilter || undefined)
                }
              >
                重试
              </Btn>
            </div>
          ) : visibleItems.length === 0 ? (
            <EmptyState
              icon="contacts"
              text={query.trim() || starOnly || tagFilter ? "没有符合条件的联系人" : "暂无联系人"}
            />
          ) : (
            groups.map((g) => (
              <div className="contacts-group" key={g.letter} id={`contacts-group-${g.letter}`}>
                <div className="contacts-group__letter">{g.letter}</div>
                {g.rows.map((c) => (
                  <button
                    type="button"
                    key={c.user_id}
                    className="wx-row contacts-person"
                    onClick={() => pick(c.user_id)}
                  >
                    <Avatar name={c.name} size={40} radius={8} />
                    <span className="wx-row__main">
                      <span className="wx-row__top">
                        <span className="wx-row__name">{c.name}</span>
                      </span>
                      <span className="wx-row__sub">
                        {c.tags.length > 0 ? c.tags.join(" / ") : c.online ? "在线" : c.user_id}
                      </span>
                    </span>
                  </button>
                ))}
              </div>
            ))
          )}
        </>
      )}
    </div>
  );
}

/* ---------------- 通讯录紧凑列表（窄屏，真实态） ---------------- */

export function RealContactsCompactList() {
  const [query, setQuery] = useState("");
  return (
    <div className="wx-content contacts-compact">
      <div className="contacts-compact__head">
        <Search placeholder="搜索" value={query} onChange={setQuery} />
      </div>
      <div className="contacts-compact__body">
        <RealContactsListBody query={query} />
      </div>
      <ContactsIndexBar />
    </div>
  );
}

/* ---------------- 联系人详情（真实态） ---------------- */

export function RealContactsDetail({ id }: { id?: string }) {
  const toast = useToast();
  const svc = useDesktopAppService();
  const contact = useContact();
  const [sending, setSending] = useState(false);
  const [confirmBlock, setConfirmBlock] = useState(false);

  const person = useMemo(() => contact.items.find((c) => c.user_id === id), [contact.items, id]);

  useEffect(() => {
    if (id && !person) void svc.contact.list().catch(() => {});
  }, [svc, id, person]);

  if (!id) {
    return (
      <div className="contacts-detail">
        <div className="contacts-watermark">
          <Icon name="contacts" size={96} strokeWidth={1} />
          <div>选择一位联系人查看详情</div>
        </div>
      </div>
    );
  }

  if (contact.loading && !person) {
    return (
      <div className="contacts-detail">
        <div className="contacts-state">正在加载联系人…</div>
      </div>
    );
  }

  if (contact.error && !person) {
    return (
      <div className="contacts-detail">
        <div className="contacts-state contacts-state--error" role="alert">
          <span>联系人读取失败：{contact.error.message}</span>
          <Btn size="sm" onClick={() => void svc.contact.list()}>
            重试
          </Btn>
        </div>
      </div>
    );
  }

  if (!person) {
    return (
      <div className="contacts-detail">
        <div className="contacts-state">
          <div>未找到该联系人</div>
          <Btn size="sm" onClick={() => go("/contacts")}>
            返回通讯录
          </Btn>
        </div>
      </div>
    );
  }

  const onMessage = async () => {
    setSending(true);
    try {
      // 先确保会话存在，再跳转到真实 convId；失败提示且不跳转。
      const conv = await svc.conversation.ensure(person.user_id);
      go(`/chats/${conv.conv_id}`);
    } catch (e) {
      toast(`无法发起会话：${errMessage(e)}`);
    } finally {
      setSending(false);
    }
  };

  const onBlock = async () => {
    try {
      await svc.contact.block(person.user_id);
      // service 成功后把该联系人标记 blocked；列表派生过滤即移除。
      toast("已拉黑该联系人");
      setConfirmBlock(false);
      go("/contacts");
    } catch (e) {
      // 失败不动列表（service 不修改快照），明确提示。
      toast(`拉黑失败，列表未变更：${errMessage(e)}`);
      setConfirmBlock(false);
    }
  };

  const note = (person as unknown as Record<string, unknown>).note;

  return (
    <div className="contacts-detail">
      <button type="button" className="contacts-detail__back" onClick={() => go("/contacts")}>
        <Icon name="arrowLeft" size={16} />
        返回
      </button>

      <div className="contacts-profile">
        <Avatar name={person.name} size={72} radius={12} />
        <div className="contacts-profile__name">{person.name}</div>
        <div className="contacts-profile__sub">{person.tags.length > 0 ? person.tags.join(" · ") : person.user_id}</div>
        <div className="contacts-profile__actions">
          <Btn variant="primary" disabled={sending} onClick={() => void onMessage()}>
            <Icon name="send" size={15} />
            {sending ? "正在打开…" : "发消息"}
          </Btn>
          <Btn
            onClick={() =>
              toast("当前版本未实现：音视频通话（call.* 未在桌面 service 暴露）")
            }
          >
            <Icon name="phoneCall" size={15} />
            音视频通话
          </Btn>
          <Btn variant="danger" onClick={() => setConfirmBlock(true)}>
            <Icon name="lock" size={15} />
            拉黑
          </Btn>
        </div>
      </div>

      <div className="contacts-info">
        <div className="contacts-info__row">
          <span>昵称</span>
          <b>{person.name}</b>
        </div>
        <div className="contacts-info__row">
          <span>账号</span>
          <b>{person.user_id}</b>
        </div>
        <div className="contacts-info__row">
          <span>标签</span>
          <b>{person.tags.length > 0 ? person.tags.join("、") : "无"}</b>
        </div>
        <div className="contacts-info__row">
          <span>备注</span>
          <b>{typeof note === "string" && note ? note : "未设置（桌面 service 暂未返回备注字段）"}</b>
        </div>
        <div className="contacts-info__row">
          <span>状态</span>
          <b>
            {person.online ? "在线" : "离线"}
            {person.star ? " · 星标" : ""}
          </b>
        </div>
      </div>

      <Modal
        open={confirmBlock}
        onClose={() => setConfirmBlock(false)}
        title="拉黑联系人"
        width={400}
        footer={
          <>
            <Btn onClick={() => setConfirmBlock(false)}>取消</Btn>
            <Btn variant="danger" onClick={() => void onBlock()}>
              确认拉黑
            </Btn>
          </>
        }
      >
        确认拉黑「{person.name}」？拉黑后该联系人将从通讯录列表移除。
      </Modal>
    </div>
  );
}
