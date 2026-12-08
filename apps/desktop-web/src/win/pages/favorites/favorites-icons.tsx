import { Icon } from "../../icons";

/**
 * 收藏组局部图标：icons.tsx 暂无 clock/tag/note，先在本组实现，
 * 建议上收至 src/win/icons.tsx（24 网格 1.6 描边，currentColor）。
 */
const LOCAL: Record<string, string> = {
  clock: "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18Z M12 7.5V12l3 2",
  tag: "M3.5 12.5V5a1.5 1.5 0 0 1 1.5-1.5h7.5L20.5 12l-8 8-9-7.5Z M7.6 7.6h.01",
  note: "M6 3.5h9.5L19.5 7.5V20.5H6V3.5Z M15.5 3.5v4h4 M9 13.5l5-5 1.8 1.8-5 5H9v-1.8Z",
};

export function FavIcon({ name, size = 18 }: { name: string; size?: number }) {
  if (LOCAL[name]) {
    return (
      <svg width={size} height={size} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth={1.6} strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
        <path d={LOCAL[name]} />
      </svg>
    );
  }
  return <Icon name={name} size={size} />;
}
