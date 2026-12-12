/**
 * 收藏页真实链路（Wave 1 二级页 D 路）。
 *
 * 仅在 isDemoMode() === false 时挂载；演示态仍由 favorites-view.tsx 的原 fixture 分支渲染，
 * DOM/class 与基线保持一致。本文件：
 * - favorite.list 真实投影 + 加载/空/错误态；
 * - favorite.remove 乐观删除，失败回滚并如实暴露 ServiceError；
 * - 点条目：有 convId 先 conversation.select 再跳 /chats/:id；
 * - 写笔记走 favorite.add（桥要求 body 快照对象）。
 */
import { useCallback, useEffect, useState } from "react";
import { Icon } from "../../icons";
import { Btn, Modal, Search, useToast } from "../../ui";
import { go } from "../../router";
import { useBreakpoint } from "../../theme";
import { useDesktopAppService, ServiceError } from "../../service";
import { FAV_CATEGORY_TITLE } from "./favorites-data";
import { FavIcon } from "./favorites-icons";
import {
  addFavoriteNote,
  filterFavoritesByCategory,
  getFavorite,
  listFavorites,
  removeFavorite,
  updateFavoriteLabel,
  type FavoriteRecord,
} from "./favorites-api";
import { InlineError, SecondaryEmpty, SecondaryError, SecondaryLoading } from "../discover/secondary-ui";
import "./favorites.css";

function toServiceError(error: unknown): ServiceError {
  if (error instanceof ServiceError) return error;
  return new ServiceError({
    code: "UNKNOWN",
    message: error instanceof Error ? error.message : "收藏操作失败",
    actionId: "favorite",
    requestId: "local",
  });
}

function kindIcon(kind: string): string {
  switch (kind.toLowerCase()) {
    case "video":
    case "channels":
      return "video";
    case "file":
      return "file";
    case "image":
      return "image";
    case "chat":
      return "chat";
    case "voice":
      return "mic";
    case "mini":
      return "grid";
    default:
      return "link";
  }
}

/* ---------------- 列表数据 hook（页面本地态，非全局 store） ---------------- */
function useFavoriteList() {
  const [items, setItems] = useState<FavoriteRecord[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<ServiceError | null>(null);
  const [removingId, setRemovingId] = useState<string | null>(null);

  const load = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const rows = await listFavorites();
      setItems(rows);
    } catch (e) {
      setError(toServiceError(e));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  /** 乐观删除；失败回滚到删除前列表，并把错误抛给调用方提示。 */
  const remove = useCallback(
    async (id: string) => {
      const prev = items;
      setItems((cur) => cur.filter((f) => f.id !== id));
      setRemovingId(id);
      setError(null);
      try {
        await removeFavorite(id);
      } catch (e) {
        // 回滚到删除前列表；变更错误由调用方以内联错误/toast 呈现，
        // 不写入加载态 error，避免整页错误面板把已回滚的列表卸载。
        setItems(prev);
        throw toServiceError(e);
      } finally {
        setRemovingId(null);
      }
    },
    [items],
  );

  /** 编辑保存成功后就地更新列表卡片（标题/摘要），不重新拉全量。 */
  const updateItem = useCallback((id: string, patch: Partial<FavoriteRecord>) => {
    setItems((cur) => cur.map((f) => (f.id === id ? { ...f, ...patch } : f)));
  }, []);

  return { items, loading, error, removingId, load, remove, updateItem };
}

/* ---------------- 收藏卡片 ---------------- */
function RealFavCard({
  item,
  removing,
  onOpen,
  onRemove,
}: {
  item: FavoriteRecord;
  removing: boolean;
  onOpen: (item: FavoriteRecord) => void;
  onRemove: (item: FavoriteRecord) => void;
}) {
  return (
    <article className="fav-card" data-fav-id={item.id} role="button" tabIndex={0} onClick={() => onOpen(item)}>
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
        </div>
        <span className="fav-card__date">{item.time}</span>
        <button
          type="button"
          className="fav-card__delete"
          aria-label={`删除收藏 ${item.title}`}
          title="删除收藏"
          data-testid="fav-delete"
          disabled={removing}
          onClick={(e) => {
            e.stopPropagation();
            void onRemove(item);
          }}
          style={{
            marginTop: 6,
            border: 0,
            background: "transparent",
            color: "var(--wx-text-tertiary)",
            cursor: "pointer",
            padding: 2,
          }}
        >
          <Icon name="trash" size={15} />
        </button>
      </div>
    </article>
  );
}

/* ---------------- 收藏详情（favorite.one 真实详情 + favorite.update 编辑） ---------------- */

function FavoriteDetailModal({
  item,
  onClose,
  onUpdated,
}: {
  item: FavoriteRecord;
  onClose: () => void;
  onUpdated: (next: FavoriteRecord) => void;
}) {
  const toast = useToast();
  const svc = useDesktopAppService();
  const [detail, setDetail] = useState<FavoriteRecord | null>(item);
  const [loading, setLoading] = useState(true);
  const [loadError, setLoadError] = useState<ServiceError | null>(null);
  const [editing, setEditing] = useState(false);
  const [labelDraft, setLabelDraft] = useState(item.title);
  const [saving, setSaving] = useState(false);
  const [saveError, setSaveError] = useState<ServiceError | null>(null);

  const load = useCallback(async () => {
    setLoading(true);
    setLoadError(null);
    try {
      const d = await getFavorite(item.id);
      setDetail(d);
      setLabelDraft(d.title);
    } catch (e) {
      setLoadError(toServiceError(e));
    } finally {
      setLoading(false);
    }
  }, [item.id]);

  useEffect(() => {
    void load();
  }, [load]);

  const startEdit = () => {
    setLabelDraft(detail?.title ?? item.title);
    setSaveError(null);
    setEditing(true);
  };

  const saveLabel = async () => {
    const label = labelDraft.trim();
    if (!label) {
      setSaveError(
        new ServiceError({ code: "VALIDATION", message: "收藏名称不能为空", actionId: "favorite.update", requestId: "local" }),
      );
      return;
    }
    setSaving(true);
    setSaveError(null);
    try {
      const updated = await updateFavoriteLabel(item.id, label);
      setDetail(updated);
      setEditing(false);
      onUpdated(updated);
      toast("收藏已更新");
    } catch (e) {
      const se = toServiceError(e);
      setSaveError(se);
      toast(`保存失败：${se.message}`);
    } finally {
      setSaving(false);
    }
  };

  const openConversation = () => {
    const convId = detail?.sourceConv || item.convId;
    if (!convId) {
      toast("该收藏未关联可跳转的会话");
      return;
    }
    svc.conversation.select(convId);
    go(`/chats/${convId}`);
  };

  const shown = detail ?? item;
  const canOpenConv = Boolean(detail?.sourceConv || item.convId);

  return (
    <Modal
      open
      onClose={onClose}
      title="收藏详情"
      width={500}
      footer={
        <>
          <Btn onClick={onClose} disabled={saving}>
            关闭
          </Btn>
          {editing ? (
            <Btn variant="primary" onClick={() => void saveLabel()} disabled={saving}>
              {saving ? "保存中…" : "保存"}
            </Btn>
          ) : (
            <Btn variant="primary" onClick={startEdit}>
              编辑名称/备注
            </Btn>
          )}
        </>
      }
    >
      {loading ? (
        <SecondaryLoading text="正在加载收藏详情…" />
      ) : loadError ? (
        <SecondaryError error={loadError} onRetry={() => void load()} />
      ) : (
        <div className="fav-detail">
          {shown.revoked ? (
            <div className="fav-detail__revoked" role="status">
              该收藏的源内容已被删除或撤权，正文不可见。
            </div>
          ) : null}

          {editing ? (
            <div className="fav-detail__edit">
              <label className="fav-detail__label" htmlFor="fav-label-input">
                收藏名称 / 备注
              </label>
              <input
                id="fav-label-input"
                className="wx-input"
                value={labelDraft}
                maxLength={120}
                onChange={(e) => setLabelDraft(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") void saveLabel();
                }}
              />
              {saveError ? (
                <div className="fav-detail__error" role="alert">
                  保存失败：{saveError.message}
                </div>
              ) : null}
            </div>
          ) : (
            <div className="fav-detail__title">{shown.title}</div>
          )}

          <div className="fav-detail__meta">
            {shown.sourceKind ? <span>{shown.sourceKind}</span> : null}
            {shown.sender ? <span>来自：{shown.sender}</span> : null}
            <span>{shown.time}</span>
          </div>

          {shown.text ? (
            <div className="fav-detail__text">{shown.text}</div>
          ) : !shown.revoked ? (
            <div className="fav-detail__text fav-detail__text--empty">（该收藏没有文本快照）</div>
          ) : null}

          {shown.url ? (
            <div className="fav-detail__url">
              <span className="fav-detail__url-text">{shown.url}</span>
              <button
                type="button"
                className="wx-btn wx-btn--sm"
                disabled
                title="当前桌面版本暂不支持直接打开外部链接"
              >
                外部链接暂不支持打开
              </button>
            </div>
          ) : null}

          <div className="fav-detail__actions">
            <button
              type="button"
              className="wx-btn wx-btn--sm"
              onClick={openConversation}
              disabled={!canOpenConv}
              title={canOpenConv ? "打开关联会话" : "该收藏未关联会话"}
            >
              <Icon name="chat" size={14} />
              打开关联会话
            </button>
          </div>
        </div>
      )}
    </Modal>
  );
}

/* ---------------- 右侧分类内容（真实态） ---------------- */
export function RealFavoritesCategory({ id }: { id?: string }) {
  const { bp } = useBreakpoint();
  const compact = bp === "compact" || bp === "mini";
  const active = id ?? "all";
  const title = FAV_CATEGORY_TITLE[active] ?? "收藏";
  const toast = useToast();
  const { items, loading, error, removingId, load, remove, updateItem } = useFavoriteList();
  const [mutationError, setMutationError] = useState<ServiceError | null>(null);
  const [activeItem, setActiveItem] = useState<FavoriteRecord | null>(null);

  const visible = filterFavoritesByCategory(items, active);

  // 点收藏项一律打开 favorite.one 真实详情；会话跳转放在详情弹窗内。
  const openItem = useCallback((item: FavoriteRecord) => {
    setActiveItem(item);
  }, []);

  const onRemove = useCallback(
    async (item: FavoriteRecord) => {
      setMutationError(null);
      try {
        await remove(item.id);
        toast("已删除收藏");
      } catch (e) {
        const se = e instanceof ServiceError ? e : toServiceError(e);
        setMutationError(se);
        toast(`删除失败：${se.message}`);
      }
    },
    [remove, toast],
  );

  // macOS 右键菜单（macos/context-menu.tsx）取消收藏：经全局事件进入本页乐观删除管线，
  // 避免绕过 useFavoriteList 直接调桥导致列表不刷新。
  useEffect(() => {
    const handler = (e: Event) => {
      const id = (e as CustomEvent<{ id?: string }>).detail?.id;
      if (!id) return;
      setMutationError(null);
      remove(id)
        .then(() => toast("已删除收藏"))
        .catch((err: unknown) => {
          const se = err instanceof ServiceError ? err : toServiceError(err);
          setMutationError(se);
          toast(`删除失败：${se.message}`);
        });
    };
    window.addEventListener("wx:remove-favorite", handler);
    return () => window.removeEventListener("wx:remove-favorite", handler);
  }, [remove, toast]);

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
      <div className="fav-scroll">
        {loading ? (
          <SecondaryLoading text="正在加载收藏…" />
        ) : error ? (
          <SecondaryError error={error} onRetry={() => void load()} />
        ) : visible.length === 0 ? (
          <SecondaryEmpty text="暂无收藏" />
        ) : (
          <div className="fav-cards">
            {visible.map((it) => (
              <RealFavCard
                key={it.id}
                item={it}
                removing={removingId === it.id}
                onOpen={openItem}
                onRemove={onRemove}
              />
            ))}
          </div>
        )}
        <InlineError error={mutationError} />
      </div>

      {activeItem ? (
        <FavoriteDetailModal
          item={activeItem}
          onClose={() => setActiveItem(null)}
          onUpdated={(next) => {
            updateItem(next.id, next);
            setActiveItem(next);
          }}
        />
      ) : null}
    </div>
  );
}

/* ---------------- 左列头部：写笔记（favorite.add 真实写） ---------------- */
export function FavoritesNavHeadReal() {
  const toast = useToast();
  const [open, setOpen] = useState(false);
  const [title, setTitle] = useState("");
  const [content, setContent] = useState("");
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<ServiceError | null>(null);

  const submit = async () => {
    if (!title.trim() && !content.trim()) {
      setError(new ServiceError({ code: "VALIDATION", message: "请填写标题或内容", actionId: "favorite.add", requestId: "local" }));
      return;
    }
    setSubmitting(true);
    setError(null);
    try {
      await addFavoriteNote({ title: title.trim() || content.trim().slice(0, 20), content });
      setOpen(false);
      setTitle("");
      setContent("");
      toast("收藏已添加");
    } catch (e) {
      const se = e instanceof ServiceError ? e : toServiceError(e);
      setError(se);
      toast(`添加失败：${se.message}`);
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div className="fav-head">
      <Search placeholder="搜索收藏" />
      <button type="button" className="wx-btn fav-write" onClick={() => setOpen(true)}>
        <FavIcon name="note" size={16} />
        写笔记
      </button>
      <Modal
        open={open}
        onClose={() => !submitting && setOpen(false)}
        title="写笔记"
        width={420}
        footer={
          <>
            <Btn onClick={() => setOpen(false)} disabled={submitting}>
              取消
            </Btn>
            <Btn variant="primary" onClick={() => void submit()} disabled={submitting}>
              {submitting ? "保存中…" : "保存"}
            </Btn>
          </>
        }
      >
        <div style={{ display: "flex", flexDirection: "column", gap: 10 }}>
          <input
            className="wx-input"
            placeholder="标题"
            value={title}
            onChange={(e) => setTitle(e.target.value)}
            aria-label="笔记标题"
          />
          <textarea
            className="wx-input"
            placeholder="笔记内容"
            rows={5}
            value={content}
            onChange={(e) => setContent(e.target.value)}
            aria-label="笔记内容"
            style={{ resize: "vertical" }}
          />
          {error && <InlineError error={error} />}
        </div>
      </Modal>
    </div>
  );
}

/* ---------------- 左列底部存储条（真实态不伪造容量数字） ----------------
 * 口径：favorite.* 桥只提供 list/add/remove/update/one，没有收藏容量/用量统计；
 * storage.status 返回的 cache/media/message/total_bytes 是【本机缓存】字节，
 * 不是收藏占用，故这里不展示任何 MB/GB 数字，也不把本地缓存冒充收藏用量。 */
export function FavoritesStorageReal() {
  return (
    <div className="fav-storage" data-testid="fav-storage-note" role="note">
      收藏内容保存在服务端；当前桥未提供收藏容量/用量统计，故不展示占用数字。
    </div>
  );
}
