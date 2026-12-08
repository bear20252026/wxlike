import { EmptyState } from "../ui";
export function FavoritesList() { return <div style={{ padding: 16 }}>收藏列表（G3 实现）</div>; }
export function FavoritesContent(_: { id?: string }) { return <EmptyState icon="box" text="收藏（G3 实现）" />; }
