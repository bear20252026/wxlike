/**
 * 把 shell 的 useCoreAction 适配成 G09 CallsClient。
 * 页面只依赖这个 hook 与 CallsClient，不直接碰 shell store，便于后续 W1 挂载路由。
 */
import { useMemo } from "react";
import { useCoreAction } from "../../shell/store";
import { CallsClient } from "./core-client";

export function useCallsClient(): CallsClient {
  const dispatch = useCoreAction();
  return useMemo(() => new CallsClient(dispatch), [dispatch]);
}
