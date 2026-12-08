import type { CSSProperties } from "react";

/** Hand-drawn icon set approximating the reference screenshots (24x24 grid, 1.6 stroke). */
const P: Record<string, string> = {
  chat: "M4 5.5h16v11H9.5L4 20.5v-15Z",
  chatSolid: "M4 5.5h16v11H9.5L4 20.5v-15Z",
  contacts: "M9 11a3.2 3.2 0 1 0 0-6.4A3.2 3.2 0 0 0 9 11Zm0 0c-3 0-5.5 1.7-5.5 4.5V19h11v-3.5C14.5 12.7 12 11 9 11Z M16 5.5a3 3 0 0 1 0 5.6 M17.5 13c2 .6 3.3 2 3.3 3.7V19h-4",
  box: "M12 3 21 8v8l-9 5-9-5V8l9-5Z M3 8l9 5 9-5 M12 13v8",
  compass: "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18Z M15.5 8.5l-2 5-5 2 2-5 5-2Z",
  phone: "M8 3h8v18H8V3Z M11 18.5h2",
  menu: "M4 7h16 M4 12h16 M4 17h16",
  search: "M10.5 17a6.5 6.5 0 1 0 0-13 6.5 6.5 0 0 0 0 13Z M15.5 15.5 20 20",
  plus: "M12 5v14 M5 12h14",
  pin: "M9 3h6l-1 6 3 4H7l3-4-1-6Z M12 13v8",
  minimize: "M4 12h16",
  maximize: "M5 5h14v14H5z",
  restore: "M8 8h11v11H8z M5 16V5h11",
  close: "M6 6l12 12 M18 6 6 18",
  send: "M4 12 20 4l-4 16-4-7-8-1Z",
  emoji: "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18Z M8.5 14c.9 1.3 2.1 2 3.5 2s2.6-.7 3.5-2 M9 9.5h.01 M15 9.5h.01",
  folder: "M3 6h6l2 2h10v11H3V6Z",
  scissors: "M6 7a2 2 0 1 0 0-.01 M6 17a2 2 0 1 0 0-.01 M7.5 8.5 20 19 M7.5 15.5 20 5",
  mic: "M12 3a3 3 0 0 1 3 3v5a3 3 0 0 1-6 0V6a3 3 0 0 1 3-3Z M5.5 11a6.5 6.5 0 0 0 13 0 M12 17.5V21",
  gear: "M12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6Z M19 12a7 7 0 0 0-.1-1.2l2-1.4-2-3.4-2.2 1a7 7 0 0 0-2-1.2L14.4 3H9.6l-.3 2.8a7 7 0 0 0-2 1.2l-2.2-1-2 3.4 2 1.4A7 7 0 0 0 5 12c0 .4 0 .8.1 1.2l-2 1.4 2 3.4 2.2-1a7 7 0 0 0 2 1.2l.3 2.8h4.8l.3-2.8a7 7 0 0 0 2-1.2l2.2 1 2-3.4-2-1.4c.1-.4.1-.8.1-1.2Z",
  more: "M5 12h.01 M12 12h.01 M19 12h.01",
  phoneCall: "M6 3h3l2 5-2.5 1.5a11 11 0 0 0 5 5L15 12l5 2v3a2 2 0 0 1-2.2 2A16 16 0 0 1 4 5.2 2 2 0 0 1 6 3Z",
  videoCall: "M3 6h12v12H3z M15 10l6-3v10l-6-3",
  chevronDown: "M6 9l6 6 6-6",
  chevronRight: "M9 5l7 7-7 7",
  chevronLeft: "M15 5l-7 7 7 7",
  check: "M4 12.5 9.5 18 20 6",
  checkCircle: "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18Z M8 12l3 3 5-6",
  link: "M10 14a4 4 0 0 0 6 .5l2-2a4 4 0 0 0-5.5-5.5l-1 1 M14 10a4 4 0 0 0-6-.5l-2 2A4 4 0 0 0 11.5 17l1-1",
  image: "M3 5h18v14H3z M3 15l5-4 4 3 3-3 6 5",
  file: "M6 3h8l4 4v14H6V3Z M14 3v4h4",
  video: "M3 6h12v12H3z M15 10l6-3v10l-6-3",
  bookmark: "M6 3h12v18l-6-4-6 4V3Z",
  grid: "M4 4h7v7H4z M13 4h7v7h-7z M4 13h7v7H4z M13 13h7v7h-7z",
  article: "M5 3h14v18H5z M8 7h8 M8 11h8 M8 15h5",
  moon: "M20 14a8 8 0 0 1-10-10 8.5 8.5 0 1 0 10 10Z",
  sun: "M12 17a5 5 0 1 0 0-10 5 5 0 0 0 0 10Z M12 2v2 M12 20v2 M2 12h2 M20 12h2 M5 5l1.5 1.5 M17.5 17.5 19 19 M19 5l-1.5 1.5 M6.5 17.5 5 19",
  monitor: "M3 5h18v11H3z M9 20h6 M12 16v4",
  trash: "M4 7h16 M9 7V4h6v3 M6 7l1 14h10l1-14",
  download: "M12 3v12 M7 11l5 5 5-5 M4 20h16",
  qr: "M4 4h6v6H4z M14 4h6v6h-6z M4 14h6v6H4z M14 14h2v2h-2z M19 14h1v6h-3v-2 M14 19h1",
  bell: "M12 3a6 6 0 0 0-6 6v5l-2 3h16l-2-3V9a6 6 0 0 0-6-6Z M10 20a2 2 0 0 0 4 0",
  keyboard: "M3 6h18v12H3z M7 10h.01 M11 10h.01 M15 10h.01 M8 14h8",
  plugin: "M9 3v4 M15 3v4 M5 7h14v6a5 5 0 0 1-5 5h-4a5 5 0 0 1-5-5V7Z",
  info: "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18Z M12 11v6 M12 8h.01",
  account: "M12 12a4 4 0 1 0 0-8 4 4 0 0 0 0 8Z M4 21c0-4 3.6-6.5 8-6.5S20 17 20 21",
  storage: "M4 6c0-1.7 3.6-3 8-3s8 1.3 8 3-3.6 3-8 3-8-1.3-8-3Z M4 6v12c0 1.7 3.6 3 8 3s8-1.3 8-3V6 M4 12c0 1.7 3.6 3 8 3s8-1.3 8-3",
  up: "M12 20V4 M6 10l6-6 6 6",
  at: "M16 12a4 4 0 1 1-4-4 M16 8v4c0 2 1 3 2.5 3S21 14 21 12a9 9 0 1 0-4 7",
  mute: "M4 8h4l5-4v12l-5-4H4V8Z M17 9l4 6 M21 9l-4 6",
  arrowLeft: "M20 12H4 M10 6l-6 6 6 6",
  play: "M7 4l13 8-13 8V4Z",
  lock: "M6 10h12v11H6z M9 10V7a3 3 0 0 1 6 0v3",
  scan: "M4 8V4h4 M20 8V4h-4 M4 16v4h4 M20 16v4h-4 M8 12h8",
  hand: "M8 12V6a1.5 1.5 0 0 1 3 0v5 M11 11V5a1.5 1.5 0 0 1 3 0v6 M14 11V7a1.5 1.5 0 0 1 3 0v7c0 3-2 6-5 6s-5-2-5-5v-3l-2-1 2-3",
};

export type IconName = keyof typeof P;

export function Icon({
  name,
  size = 20,
  strokeWidth = 1.6,
  className,
  style,
  fill = "none",
}: {
  name: string;
  size?: number;
  strokeWidth?: number;
  className?: string;
  style?: CSSProperties;
  fill?: string;
}) {
  const d = P[name] ?? P.info;
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill={fill}
      stroke="currentColor"
      strokeWidth={strokeWidth}
      strokeLinecap="round"
      strokeLinejoin="round"
      className={className}
      style={style}
      aria-hidden="true"
    >
      <path d={d} />
    </svg>
  );
}
