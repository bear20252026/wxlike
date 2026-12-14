import { useEffect, useState } from "react";
import { Icon } from "../../icons";
import { Badge, Row, useToast } from "../../ui";
import { go } from "../../router";
import { isDemoMode } from "../../demo";
import { ServiceError } from "../../service";
import { DISCOVER_ENTRIES, type DiscoverEntry } from "./discover-config";
import { listDiscoverServices, type DiscoverServiceEntry } from "./discover-api";
import { NotImplemented, SecondaryError, SecondaryLoading } from "./secondary-ui";

/* 发现入口图标：基线为彩色描边图标，icons.tsx 为单色 1.6 描边集，
   这里用 token 语义色近似（brand/warning/danger/link），不写死颜色。 */
function MenuIcon({ entry }: { entry: DiscoverEntry }) {
  return (
    <span className={"wx-dc-menu-ic wx-dc-ic--" + entry.tone}>
      <Icon name={entry.icon} size={22} strokeWidth={1.7} />
    </span>
  );
}

function EntryThumb() {
  return (
    <span className="wx-dc-thumb" aria-hidden="true">
      <Icon name="image" size={16} strokeWidth={1.6} />
      <Badge dot />
    </span>
  );
}

/* ---------------- 真实态菜单（非演示） ---------------- */

/**
 * 静态入口的真实能力判定：
 * - 动态(moments) / 搜索(search) / 小程序(mini) 有对应桥域与页面，可点跳转；
 * - 短视频 / 游戏在本桌面壳本轮没有可执行 action + 结果投影，
 *   渲染为禁用并在点击时给出统一「当前版本未实现」说明，不做假交互。
 * 搜索面板 R42-A4 已接 search.query（见 search-panel.tsx），不再禁用。
 */
const ENTRY_BLOCKED_NOTE: Record<string, string> = {
  channels: "短视频播放与视频号内容在当前桌面版本尚未接入。",
  games: "小游戏中心在当前桌面版本尚未接入。",
};

function DiscoverMenuRowsReal({ selected, showThumb = true }: { selected?: string; showThumb?: boolean }) {
  const [services, setServices] = useState<DiscoverServiceEntry[] | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<ServiceError | null>(null);
  const [blocked, setBlocked] = useState<string | null>(null);
  const [reloadKey, setReloadKey] = useState(0);

  useEffect(() => {
    let alive = true;
    setLoading(true);
    setError(null);
    listDiscoverServices()
      .then((rows) => alive && setServices(rows))
      .catch((e) =>
        alive &&
        setError(
          e instanceof ServiceError
            ? e
            : new ServiceError({
                code: "UNKNOWN",
                message: e instanceof Error ? e.message : "服务目录加载失败",
                actionId: "discover.services",
                requestId: "local",
              }),
        ),
      )
      .finally(() => alive && setLoading(false));
    return () => {
      alive = false;
    };
  }, [reloadKey]);

  return (
    <div className="wx-dc-menu" role="menu" aria-label="发现入口">
      {DISCOVER_ENTRIES.map((e) => {
        const active = selected === e.id;
        const blockedNote = ENTRY_BLOCKED_NOTE[e.id];
        const disabled = Boolean(blockedNote);
        const row = (
          <Row
            key={e.id}
            selected={active}
            brand={active}
            avatar={<MenuIcon entry={e} />}
            name={<span className="wx-dc-menu-name">{e.name}</span>}
            right={
              disabled ? (
                <span
                  className="wx-dc-menu-tag"
                  style={{ fontSize: 11, color: "var(--wx-text-tertiary)", border: "1px solid var(--wx-border-divider)", borderRadius: 4, padding: "1px 6px" }}
                >
                  未实现
                </span>
              ) : e.thumb && showThumb ? (
                <EntryThumb />
              ) : undefined
            }
            onClick={() => {
              if (disabled) {
                setBlocked(e.id);
                return;
              }
              if (e.to) go(e.to);
            }}
          />
        );
        return disabled ? (
          <div key={e.id} role="menuitem" aria-disabled="true" style={{ opacity: 0.55 }}>
            {row}
          </div>
        ) : (
          row
        );
      })}

      {/* discover.services 真实服务目录：只读投影，无下单面板时不伪造操作 */}
      {loading ? <SecondaryLoading text="正在加载服务目录…" /> : null}
      {!loading && error ? <SecondaryError error={error} onRetry={() => setReloadKey((k) => k + 1)} /> : null}
      {!loading && !error && services && services.length > 0 ? (
        <div style={{ padding: "8px 14px 4px" }}>
          <div style={{ fontSize: 11, color: "var(--wx-text-tertiary)", marginBottom: 4 }}>服务目录</div>
          {services.map((s) => (
            <div key={s.id} role="menuitem" aria-disabled="true" style={{ opacity: 0.8 }}>
              <Row
                avatar={
                  <span className="wx-dc-menu-ic wx-dc-ic--link">
                    <Icon name={s.icon ?? "grid"} size={20} strokeWidth={1.7} />
                  </span>
                }
                name={<span className="wx-dc-menu-name">{s.name}</span>}
                sub={s.description}
              />
            </div>
          ))}
        </div>
      ) : null}

      {blocked ? (
        <div style={{ padding: "4px 12px 12px" }}>
          <NotImplemented detail={ENTRY_BLOCKED_NOTE[blocked]} compact />
        </div>
      ) : null}
    </div>
  );
}

/* ---------------- 演示态菜单（原 fixture，DOM/class 不变） ---------------- */
export function DiscoverMenuRows({ selected, showThumb = true }: { selected?: string; showThumb?: boolean }) {
  if (!isDemoMode()) return <DiscoverMenuRowsReal selected={selected} showThumb={showThumb} />;
  return <DiscoverMenuRowsDemo selected={selected} showThumb={showThumb} />;
}

function DiscoverMenuRowsDemo({ selected, showThumb = true }: { selected?: string; showThumb?: boolean }) {
  const toast = useToast();
  return (
    <div className="wx-dc-menu" role="menu" aria-label="发现入口">
      {DISCOVER_ENTRIES.map((e) => {
        const active = selected === e.id;
        return (
          <Row
            key={e.id}
            selected={active}
            brand={active}
            avatar={<MenuIcon entry={e} />}
            name={<span className="wx-dc-menu-name">{e.name}</span>}
            right={e.thumb && showThumb ? <EntryThumb /> : undefined}
            onClick={() => {
              if (e.to) {
                go(e.to);
              } else {
                toast(`「${e.name}」由对应页面组实现（本地演示态）`);
              }
            }}
          />
        );
      })}
    </div>
  );
}

/* 宽/中屏：左侧列表列（基线 10/11/13/29） */
export function DiscoverMenuList({ selected }: { selected?: string }) {
  return (
    <section className="wx-list" aria-label="发现列表">
      <div className="wx-list__head wx-dc-list-head">
        <span className="wx-dc-list-title">发现</span>
      </div>
      <div className="wx-list__body">
        <DiscoverMenuRows selected={selected} />
      </div>
    </section>
  );
}

/* Compact/Mini：整宽单列页（基线 30，567 逻辑宽，左 rail 由壳隐藏） */
export function DiscoverMenuPage() {
  return (
    <div className="wx-content wx-dc-page">
      <div className="wx-dc-page__head">
        <span className="wx-dc-page__title">发现</span>
      </div>
      <DiscoverMenuRows showThumb={false} />
    </div>
  );
}
