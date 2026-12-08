import { Icon } from "../../icons";
import { Badge, Row, useToast } from "../../ui";
import { go } from "../../router";
import { DISCOVER_ENTRIES, type DiscoverEntry } from "./fixtures";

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

export function DiscoverMenuRows({ selected, showThumb = true }: { selected?: string; showThumb?: boolean }) {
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
