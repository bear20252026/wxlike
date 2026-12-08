import { ListColumn } from "../shell";
import { useBreakpoint } from "../theme";
import {
  FavoritesCategory,
  FavoritesCompactNav,
  FavoritesNavBody,
  FavoritesNavHead,
  FavoritesStorage,
  useFavoritesActive,
} from "./favorites/favorites-view";

/**
 * 收藏组（Windows v5）。
 * 导出契约：FavoritesList() 左侧二级导航列；FavoritesContent({ id }) 右侧收藏内容。
 * Compact/Mini 档由 main.tsx 切到 content pane：无选中时在内容区单列铺满导航（27 用例）。
 */
export function FavoritesList() {
  const active = useFavoritesActive();
  return (
    <ListColumn head={<FavoritesNavHead />} footer={<FavoritesStorage />}>
      <FavoritesNavBody active={active} />
    </ListColumn>
  );
}

export function FavoritesContent({ id }: { id?: string }) {
  const { bp } = useBreakpoint();
  const compact = bp === "compact" || bp === "mini";

  if (compact && !id) {
    // 27 窄版基线为「链接」选中态；紧凑档无路由 id 时对齐该截图状态。
    return <FavoritesCompactNav active="link" />;
  }

  return <FavoritesCategory id={id} />;
}
