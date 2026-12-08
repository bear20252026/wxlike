/** 动态组局部图标：icons.tsx 暂无 refresh/camera/heart/comment，先在本组实现，建议上收。 */
const LOCAL: Record<string, string> = {
  refresh: "M20 12a8 8 0 1 1-2.34-5.66 M20 4v4h-4",
  camera: "M4 8h3l2-2h6l2 2h3v11H4V8Z M12 16.2a3.2 3.2 0 1 0 0-6.4 3.2 3.2 0 0 0 0 6.4Z",
  heart: "M12 20.5s-7.2-4.7-9.3-9.2C1.2 8 3 4.6 6.3 4.6c2 0 3.3 1.2 3.9 2.4.6-1.2 1.9-2.4 3.9-2.4 3.3 0 5.1 3.4 3.6 6.7-2.1 4.5-9.3 9.2-9.3 9.2Z",
  comment: "M4 5.5h16v11H9.6L4 20.5v-15Z",
};

export function MomIcon({ name, size = 18, filled = false }: { name: string; size?: number; filled?: boolean }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill={filled ? "currentColor" : "none"}
      stroke="currentColor"
      strokeWidth={1.6}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <path d={LOCAL[name] ?? ""} />
    </svg>
  );
}
