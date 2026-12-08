import { useEffect, useState } from "react";

/** Minimal hash router: "#/chats/c1?panel=members" -> {path, params}. */
export interface RouteState {
  path: string;
  params: URLSearchParams;
}

function parse(): RouteState {
  const raw = window.location.hash.replace(/^#/, "") || "/chats";
  const [path, qs] = raw.split("?");
  return { path: path || "/chats", params: new URLSearchParams(qs ?? "") };
}

export function go(path: string, params?: Record<string, string>) {
  const qs = params ? "?" + new URLSearchParams(params).toString() : "";
  window.location.hash = `#${path}${qs}`;
}

export function useRoute(): RouteState {
  const [route, setRoute] = useState<RouteState>(() => parse());
  useEffect(() => {
    const onHash = () => setRoute(parse());
    window.addEventListener("hashchange", onHash);
    return () => window.removeEventListener("hashchange", onHash);
  }, []);
  return route;
}

export function segments(path: string): string[] {
  return path.split("/").filter(Boolean);
}
