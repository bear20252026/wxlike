import { Icon } from "../icons";
import { useRoute, go, segments } from "../router";
import { useBreakpoint } from "../theme";
import { DiscoverMenuList, DiscoverMenuPage } from "./discover/menu";
import { DiscoverSettingsModal } from "./discover/settings-modal";
import { DiscoverSearchPanel } from "./discover/search-panel";
import { ChannelsPanel } from "./discover/channels-panel";
import { ArticlesListColumn } from "./articles";
import "./discover/discover.css";

/**
 * 发现页组（G4）：
 * - DiscoverList：壳的左侧列表列。/discover 默认渲染发现入口菜单（基线 10/11/30）；
 *   /discover/mini 选中「小程序」（13/29）；/discover/articles 切换为内容号会话列（06）。
 * - DiscoverContent：/discover 主内容区。宽屏为空态水印（10/11），Compact/Mini 整宽菜单（30），
 *   ?modal=settings 时在内容区内弹出设置浮层（12，遮罩只压内容区，Esc/点遮罩关闭）。
 */
export function DiscoverList() {
  const route = useRoute();
  const sub = segments(route.path)[1];

  if (sub === "articles") return <ArticlesListColumn />;
  if (sub === "mini") return <DiscoverMenuList selected="mini" />;
  if (sub === "channels") return <DiscoverMenuList selected="channels" />;
  if (sub === "moments") return <DiscoverMenuList selected="moments" />;
  if (sub === "search") return <DiscoverMenuList selected="search" />;
  return <DiscoverMenuList />;
}

export function DiscoverContent({ sub }: { sub?: string }) {
  const route = useRoute();
  const { bp } = useBreakpoint();
  const settingsOpen = route.params.get("modal") === "settings";
  const closeSettings = () => go("/discover");
  const compact = bp === "compact" || bp === "mini";

  // 发现搜索面板（R42-A4）：真实接 search.query，窄档/宽档均在内容区渲染。
  if (sub === "search") return <DiscoverSearchPanel />;
  if (sub === "channels") return <ChannelsPanel />;

  if (compact) {
    return (
      <>
        <DiscoverMenuPage />
        <DiscoverSettingsModal open={settingsOpen} onClose={closeSettings} />
      </>
    );
  }

  return (
    <div className="wx-content" data-sub={sub ?? "home"}>
      <div className="wx-dc-watermark" aria-hidden="true">
        <Icon name="chat" size={128} strokeWidth={1.1} />
      </div>
      <DiscoverSettingsModal open={settingsOpen} onClose={closeSettings} />
    </div>
  );
}
