/**
 * settings 域：偏好读写（乐观合并 + 失败回滚）与服务器配置读写。
 */
import { ACTIONS } from "../../shell/core-contract";
import type { ServiceContext } from "./context";
import { ServiceError, stableIdempotencyKey } from "./errors";
import { normalizePreferences, normalizeServerConfig } from "./normalize";
import type { Preferences, ServerConfig, SettingsActions, SettingsState } from "./domain-types";
import type { DomainStore } from "./domain-store";

export interface SettingsDomain {
  store: DomainStore<SettingsState>;
  actions: SettingsActions;
}

export function createSettingsDomain(ctx: ServiceContext): SettingsDomain {
  const store = ctx.settingsStore;

  function toServiceError(error: unknown, actionId: string): ServiceError {
    if (error instanceof ServiceError) return error;
    return new ServiceError({ code: "UNKNOWN", message: String(error), actionId, requestId: "local" });
  }

  async function getPreferences(): Promise<Preferences> {
    const gen = ctx.generation;
    store.set((p) => ({ ...p, loading: true, error: null }));
    try {
      const data = await ctx.client.call<unknown>(ACTIONS.preferencesGet, {});
      if (ctx.isStale(gen)) return {};
      const preferences = normalizePreferences(data);
      store.set((p) => ({ ...p, preferences, loading: false, error: null }));
      return preferences;
    } catch (error) {
      if (ctx.isStale(gen)) return {};
      const se = toServiceError(error, ACTIONS.preferencesGet);
      store.set((p) => ({ ...p, loading: false, error: se }));
      throw se;
    }
  }

  async function setPreferences(patch: Record<string, unknown>): Promise<Preferences> {
    const gen = ctx.generation;
    const prev = store.getSnapshot().preferences ?? {};
    // 乐观合并；失败回滚到旧偏好。
    store.set((p) => ({ ...p, preferences: { ...prev, ...patch } }));
    const patchKey = Object.keys(patch).sort().map((k) => `${k}=${String(patch[k])}`).join("&");
    const key = stableIdempotencyKey(ACTIONS.preferencesSet, patchKey);
    try {
      const data = await ctx.client.call<unknown>(ACTIONS.preferencesSet, { patch }, { idempotencyKey: key });
      if (ctx.isStale(gen)) return prev;
      const next = normalizePreferences(data);
      store.set((p) => ({ ...p, preferences: next, error: null }));
      return next;
    } catch (error) {
      if (ctx.isStale(gen)) return prev;
      store.set((p) => ({ ...p, preferences: prev })); // 回滚
      throw error;
    }
  }

  async function getServerConfig(): Promise<ServerConfig> {
    const gen = ctx.generation;
    store.set((p) => ({ ...p, loading: true, error: null }));
    try {
      const data = await ctx.client.call<unknown>(ACTIONS.serverConfigGet, {});
      if (ctx.isStale(gen)) return { base_url: "" };
      const config = normalizeServerConfig(data);
      store.set((p) => ({ ...p, serverConfig: config, loading: false, error: null }));
      return config;
    } catch (error) {
      if (ctx.isStale(gen)) return { base_url: "" };
      const se = toServiceError(error, ACTIONS.serverConfigGet);
      store.set((p) => ({ ...p, loading: false, error: se }));
      throw se;
    }
  }

  async function setServerConfig(baseUrl: string): Promise<ServerConfig> {
    const gen = ctx.generation;
    const key = stableIdempotencyKey(ACTIONS.serverConfigSet, baseUrl);
    const data = await ctx.client.call<unknown>(ACTIONS.serverConfigSet, { base_url: baseUrl }, { idempotencyKey: key });
    if (ctx.isStale(gen)) return { base_url: baseUrl };
    const config = normalizeServerConfig(data);
    store.set((p) => ({ ...p, serverConfig: config }));
    return config;
  }

  const actions: SettingsActions = {
    getPreferences,
    setPreferences,
    getServerConfig,
    setServerConfig,
  };

  return { store, actions };
}
