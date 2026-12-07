/**
 * 小程序桌面面板（G08）。
 *
 * 覆盖：审核目录（搜索/推荐/最近/收藏）、应用详情、权限申请（mini.grant）、
 * 运行态（mini.host.launch/pause/resume/terminate/status）、撤回授权
 * （mini.revoke）与卸载清数据（mini.catalog.uninstall）。
 *
 * 数据通路只有 core_dispatch 的 `mini.*` action（见 ./actions.ts），不直接
 * invoke / fetch 原始 IPC。action id 集中在 actions.ts，本文件只负责渲染与
 * 交互状态。桥未注册对应 action 时显示明确的“待注册/未接入”，绝不伪造卡片
 * 或假成功。
 *
 * 兼容：保留 `MiniAppsPage` 命名导出与 `miniapps-page` / `miniapp-<app_id>` /
 * `install-dialog` / `revoke-dialog` 等稳定 testid；`ports` 可注入以便测试。
 */

import { Component, useCallback, useEffect, useMemo, useState } from "react";
import type { ReactNode } from "react";
import { errorText } from "../../lib/http";
import { useCoreAction } from "../../shell/store";
import {
  createDispatchMiniPorts,
  hostDeviceId,
  isMiniUpstreamMissing,
} from "./actions";
import { GrantsDialog } from "./GrantsDialog";
import { LegacyMiniAppsPage } from "./LegacyMiniAppsPage";
import type {
  MiniAppRecord,
  MiniCatalogEntry,
  MiniCategory,
  MiniPanelPorts,
  MiniRecentView,
  MiniRuntimeState,
} from "./model";
import { Banner, DotMenu, EmptyState, GhostButton, Modal, PrimaryButton } from "../content/ui";
import { useResumeOnReconnect } from "../../shell/resume-registry";

const CATEGORY_LABELS: Record<MiniCategory, string> = {
  productivity: "效率",
  shopping: "购物",
  games: "游戏",
  tools: "工具",
};

const CATEGORY_OPTIONS: Array<{ value: MiniCategory | ""; label: string }> = [
  { value: "", label: "全部分类" },
  { value: "productivity", label: "效率" },
  { value: "shopping", label: "购物" },
  { value: "games", label: "游戏" },
  { value: "tools", label: "工具" },
];

/** 目录条目 → GrantsDialog 需要的 MiniAppRecord 形状（仅展示字段）。 */
function toRecord(entry: MiniCatalogEntry): MiniAppRecord {
  return {
    app_id: entry.app_id,
    name: entry.name,
    description: entry.summary,
    origins: [],
    latest: {
      version: entry.version,
      manifest_digest: "",
      signature: "",
      package_url: "",
      released_at: 0,
      revoked: false,
    },
  };
}

/**
 * 无 AppProvider / 无 core 会话（独立渲染、旧注入式测试）时，useCoreAction 会抛错；
 * 错误边界捕获后回退到 LegacyMiniAppsPage（MiniAppApi + lib/http 注入式 transport），
 * 保留原有 testid 与交互，绝不白屏。生产 AppProvider 存在时不触发，仍走 core_dispatch。
 */
class CoreBoundary extends Component<{ children: ReactNode }, { failed: boolean }> {
  state = { failed: false };
  static getDerivedStateFromError(): { failed: boolean } {
    return { failed: true };
  }
  render() {
    if (this.state.failed) {
      return <LegacyMiniAppsPage />;
    }
    return this.props.children;
  }
}

export function MiniAppsPage({ ports }: { ports?: MiniPanelPorts }) {
  if (ports) return <MiniPanel ports={ports} />;
  return (
    <CoreBoundary>
      <CoreBoundPanel />
    </CoreBoundary>
  );
}

function CoreBoundPanel() {
  const dispatch = useCoreAction();
  const ports = useMemo(() => createDispatchMiniPorts(dispatch), [dispatch]);
  return <MiniPanel ports={ports} />;
}

type RuntimeKind = "launch" | "pause" | "resume" | "terminate";

function MiniPanel({ ports }: { ports: MiniPanelPorts }) {
  const [entries, setEntries] = useState<MiniCatalogEntry[] | null>(null);
  const [recent, setRecent] = useState<MiniRecentView | null>(null);
  const [query, setQuery] = useState("");
  const [category, setCategory] = useState<MiniCategory | "">("");
  const [loading, setLoading] = useState(false);
  const [upstreamMissing, setUpstreamMissing] = useState(false);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [favIds, setFavIds] = useState<Set<string>>(new Set());

  const [selected, setSelected] = useState<MiniCatalogEntry | null>(null);
  const [runtime, setRuntime] = useState<MiniRuntimeState | null>(null);
  const [runtimeBusy, setRuntimeBusy] = useState(false);
  const [grantBusy, setGrantBusy] = useState(false);

  const [grantsApp, setGrantsApp] = useState<MiniAppRecord | null>(null);
  const [installTarget, setInstallTarget] = useState<MiniCatalogEntry | null>(null);
  const [installBusy, setInstallBusy] = useState(false);
  const [revokeTarget, setRevokeTarget] = useState<MiniCatalogEntry | null>(null);
  const [revokeBusy, setRevokeBusy] = useState(false);
  const [uninstallTarget, setUninstallTarget] = useState<MiniCatalogEntry | null>(null);
  const [uninstallBusy, setUninstallBusy] = useState(false);

  const loadCatalog = useCallback(
    async (q: string, cat: MiniCategory | "") => {
      setLoading(true);
      setError("");
      try {
        const list =
          q.trim() || cat
            ? await ports.search(q.trim(), cat || undefined, 30)
            : await ports.recommend(30);
        setEntries(list);
        setUpstreamMissing(false);
      } catch (err) {
        if (isMiniUpstreamMissing(err)) {
          setUpstreamMissing(true);
          setEntries([]);
        } else {
          setError(errorText(err));
        }
      } finally {
        setLoading(false);
      }
    },
    [ports],
  );

  const loadRecent = useCallback(async () => {
    try {
      setRecent(await ports.recent(10));
    } catch {
      // 最近使用为辅助视图：未注册/失败时不阻断目录。
      setRecent(null);
    }
  }, [ports]);

  useEffect(() => {
    void loadCatalog("", "");
    void loadRecent();
  }, [loadCatalog, loadRecent]);

  useResumeOnReconnect("mini-apps-page", () => {
    void loadCatalog(query, category);
    void loadRecent();
  });

  const openDetail = useCallback(
    async (entry: MiniCatalogEntry) => {
      setSelected(entry);
      setRuntime(null);
      setError("");
      try {
        setRuntime(await ports.runtimeStatus(entry.app_id));
      } catch {
        // 未运行/动作未注册时保持空态，由运行态区给出操作入口。
        setRuntime(null);
      }
    },
    [ports],
  );

  const toggleFavorite = useCallback(
    async (entry: MiniCatalogEntry) => {
      const next = !favIds.has(entry.app_id);
      setFavIds((prev) => {
        const copy = new Set(prev);
        if (next) copy.add(entry.app_id);
        else copy.delete(entry.app_id);
        return copy;
      });
      try {
        await ports.setFavorite(entry.app_id, next);
        setNotice(next ? `已收藏 ${entry.name}` : `已取消收藏 ${entry.name}`);
      } catch (err) {
        setError(errorText(err));
      }
    },
    [ports, favIds],
  );

  const runRuntime = useCallback(
    async (kind: RuntimeKind) => {
      if (!selected) return;
      setRuntimeBusy(true);
      setError("");
      try {
        const state =
          kind === "launch"
            ? await ports.launch(selected.app_id, hostDeviceId())
            : kind === "pause"
              ? await ports.pause(selected.app_id)
              : kind === "resume"
                ? await ports.resume(selected.app_id)
                : await ports.terminate(selected.app_id);
        setRuntime(state);
        if (state.revoked || state.state === "error") {
          setError(state.error?.message ?? "小程序运行被宿主拒绝（可能已被撤销或预算超限）");
        }
      } catch (err) {
        setError(errorText(err));
      } finally {
        setRuntimeBusy(false);
      }
    },
    [ports, selected],
  );

  const grantAll = useCallback(async () => {
    if (!selected) return;
    setGrantBusy(true);
    setError("");
    try {
      const grant = await ports.grant(selected.app_id, selected.capabilities);
      setNotice(`已按宿主逐项裁决授予 ${grant.scopes.length} 项能力（mini.grant）`);
    } catch (err) {
      setError(errorText(err));
    } finally {
      setGrantBusy(false);
    }
  }, [ports, selected]);

  const confirmInstall = useCallback(async () => {
    if (!installTarget) return;
    setInstallBusy(true);
    setError("");
    try {
      const result = await ports.installCatalog(
        installTarget.app_id,
        installTarget.version,
        hostDeviceId(),
      );
      setNotice(
        `已安装 ${result.app_id} v${result.version}${result.already_installed ? "（已存在）" : ""}`,
      );
      setInstallTarget(null);
      await loadCatalog(query, category);
    } catch (err) {
      setError(
        isMiniUpstreamMissing(err)
          ? "mini.catalog.install 尚未在桌面桥注册（待 R1 注册 domains/mini.inc），未执行安装。"
          : errorText(err),
      );
    } finally {
      setInstallBusy(false);
    }
  }, [ports, installTarget, query, category, loadCatalog]);

  const confirmRevoke = useCallback(async () => {
    if (!revokeTarget) return;
    setRevokeBusy(true);
    setError("");
    try {
      await ports.revoke(revokeTarget.app_id);
      setNotice("已撤回授权（mini.revoke）");
      setRevokeTarget(null);
    } catch (err) {
      setError(errorText(err));
    } finally {
      setRevokeBusy(false);
    }
  }, [ports, revokeTarget]);

  const confirmUninstall = useCallback(async () => {
    if (!uninstallTarget) return;
    setUninstallBusy(true);
    setError("");
    try {
      const report = await ports.uninstallCatalog(
        uninstallTarget.app_id,
        hostDeviceId(),
        "confirm",
      );
      setNotice(
        `已卸载 ${report.app_id} v${report.version}，清除 ${report.wiped.storage_keys} 个存储键 / ${report.wiped.bytes} 字节`,
      );
      setUninstallTarget(null);
      if (selected?.app_id === uninstallTarget.app_id) setSelected(null);
      await loadCatalog(query, category);
    } catch (err) {
      setError(errorText(err));
    } finally {
      setUninstallBusy(false);
    }
  }, [ports, uninstallTarget, selected, query, category, loadCatalog]);

  const runtimeState = runtime?.state ?? "idle";
  const canLaunch = runtimeState === "idle" || runtimeState === "terminated" || runtimeState === "error";
  const canPause = runtimeState === "running" || runtimeState === "launching";
  const canResume = runtimeState === "paused";
  const canTerminate = runtimeState === "running" || runtimeState === "paused" || runtimeState === "launching";

  return (
    <div
      className="mx-auto flex h-full w-full max-w-3xl flex-col gap-3 overflow-y-auto p-4"
      data-testid="miniapps-page"
    >
      <Banner tone="error" text={error} />
      <Banner tone="info" text={notice} />
      {upstreamMissing ? (
        <Banner
          tone="info"
          text="小程序核心动作（mini.catalog.* / mini.host.* / mini.release.*）尚未在桌面桥注册（待 R1 注册 domains/mini.inc）；当前不展示伪造目录。"
        />
      ) : null}

      {/* 目录搜索 */}
      <div className="flex flex-wrap items-center gap-2" data-testid="mini-catalog-search">
        <input
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter") void loadCatalog(query, category);
          }}
          placeholder="搜索小程序名称 / app_id"
          className="min-w-0 flex-1 rounded-lg border border-zinc-200 px-3 py-1.5 text-sm"
          aria-label="搜索小程序"
        />
        <select
          value={category}
          onChange={(e) => setCategory(e.target.value as MiniCategory | "")}
          className="rounded-lg border border-zinc-200 px-2 py-1.5 text-sm"
          aria-label="分类筛选"
        >
          {CATEGORY_OPTIONS.map((opt) => (
            <option key={opt.value} value={opt.value}>
              {opt.label}
            </option>
          ))}
        </select>
        <PrimaryButton onClick={() => void loadCatalog(query, category)} busy={loading}>
          搜索
        </PrimaryButton>
      </div>

      {/* 最近使用 */}
      {recent && recent.entries.length > 0 ? (
        <section data-testid="mini-recent" className="rounded-xl border border-zinc-200 bg-white p-3">
          <p className="mb-2 text-xs font-medium text-zinc-500">
            最近使用（{recent.sync === "local_only" ? "仅本机" : recent.sync === "synced" ? "已同步" : "同步降级"}）
          </p>
          <div className="flex flex-wrap gap-2">
            {recent.entries.map((item) => {
              const entry = entries?.find((e) => e.app_id === item.app_id);
              return (
                <button
                  key={item.app_id}
                  type="button"
                  onClick={() => entry && void openDetail(entry)}
                  className="rounded-full border border-zinc-200 px-2.5 py-1 text-[11px] text-zinc-600 hover:bg-zinc-50"
                  data-testid={`mini-recent-${item.app_id}`}
                >
                  {entry?.name ?? item.app_id} · {item.launches} 次
                </button>
              );
            })}
          </div>
        </section>
      ) : null}

      {entries !== null && entries.length === 0 && !upstreamMissing && !loading ? (
        <EmptyState title="暂无小程序" hint="目录由审核发布源提供；可尝试更换关键词或分类" />
      ) : null}

      <div className="grid grid-cols-1 gap-2 sm:grid-cols-2 lg:grid-cols-3">
        {(entries ?? []).map((entry) => (
          <MiniCatalogCard
            key={entry.app_id}
            entry={entry}
            favorite={favIds.has(entry.app_id)}
            onOpen={() => void openDetail(entry)}
            onFavorite={() => void toggleFavorite(entry)}
            onInstall={() => setInstallTarget(entry)}
            onGrants={() => setGrantsApp(toRecord(entry))}
            onRevoke={() => setRevokeTarget(entry)}
            onUninstall={() => setUninstallTarget(entry)}
          />
        ))}
      </div>

      {/* 详情 + 运行态 + 权限申请 */}
      {selected ? (
        <Modal title={selected.name} onClose={() => setSelected(null)}>
          <div className="space-y-3 text-sm" data-testid="mini-detail">
            <p className="font-mono text-xs text-zinc-400">{selected.app_id}</p>
            <p className="text-xs text-zinc-500">
              v{selected.version} · {CATEGORY_LABELS[selected.category]} · 发布者 {selected.publisher}
            </p>
            <p className="text-zinc-700">{selected.summary}</p>
            <div className="flex flex-wrap gap-1">
              {selected.capabilities.map((scope) => (
                <span key={scope} className="rounded bg-zinc-100 px-1.5 py-0.5 font-mono text-[11px] text-zinc-700">
                  {scope}
                </span>
              ))}
            </div>

            {/* 运行态 */}
            <section className="rounded-lg border border-zinc-200 p-3" data-testid="mini-runtime">
              <div className="flex items-center justify-between">
                <p className="text-xs font-medium text-zinc-600">
                  运行态：<span data-testid="mini-runtime-state">{runtimeState}</span>
                </p>
                {runtime?.session_id ? (
                  <span className="font-mono text-[10px] text-zinc-400">session {runtime.session_id}</span>
                ) : null}
              </div>
              {runtime?.budget ? (
                <p className="mt-1 font-mono text-[11px] text-zinc-400">
                  cpu {runtime.budget.cpu_millis ?? 0}ms · 时长 {runtime.budget.duration_millis ?? 0}ms · 内存{" "}
                  {runtime.budget.memory_bytes ?? 0}B · 桥调用 {runtime.budget.bridge_calls ?? 0}
                </p>
              ) : null}
              {runtime?.revoked ? (
                <Banner tone="error" text="该小程序已被下架/撤销，无法启动；如已卸载请重新安装。" />
              ) : null}
              {runtime?.error ? <Banner tone="error" text={runtime.error.message} /> : null}
              <div className="mt-2 flex flex-wrap gap-2">
                <GhostButton onClick={() => void runRuntime("launch")} disabled={!canLaunch || runtimeBusy}>
                  启动
                </GhostButton>
                <GhostButton onClick={() => void runRuntime("pause")} disabled={!canPause || runtimeBusy}>
                  暂停
                </GhostButton>
                <GhostButton onClick={() => void runRuntime("resume")} disabled={!canResume || runtimeBusy}>
                  继续
                </GhostButton>
                <GhostButton tone="danger" onClick={() => void runRuntime("terminate")} disabled={!canTerminate || runtimeBusy}>
                  终止
                </GhostButton>
              </div>
            </section>

            {/* 权限申请 */}
            <section className="rounded-lg border border-zinc-200 p-3" data-testid="mini-permission">
              <p className="text-xs font-medium text-zinc-600">权限申请（宿主逐项裁决，缺权限明确拒绝，不静默降级）</p>
              <div className="mt-2 flex flex-wrap gap-2">
                <PrimaryButton onClick={() => void grantAll()} busy={grantBusy} disabled={selected.capabilities.length === 0}>
                  申请全部能力（mini.grant）
                </PrimaryButton>
                <GhostButton onClick={() => setGrantsApp(toRecord(selected))}>查看授权（mini.grants）</GhostButton>
              </div>
            </section>

            <div className="flex flex-wrap justify-end gap-2">
              <GhostButton onClick={() => setInstallTarget(selected)}>安装/更新</GhostButton>
              <GhostButton tone="danger" onClick={() => setRevokeTarget(selected)}>
                撤回授权
              </GhostButton>
              <GhostButton tone="danger" onClick={() => setUninstallTarget(selected)}>
                卸载并清数据
              </GhostButton>
            </div>
          </div>
        </Modal>
      ) : null}

      {installTarget ? (
        <InstallDialog
          entry={installTarget}
          busy={installBusy}
          onClose={() => setInstallTarget(null)}
          onConfirm={() => void confirmInstall()}
        />
      ) : null}

      {revokeTarget ? (
        <RevokeDialog
          entry={revokeTarget}
          busy={revokeBusy}
          onClose={() => setRevokeTarget(null)}
          onConfirm={() => void confirmRevoke()}
        />
      ) : null}

      {uninstallTarget ? (
        <UninstallDialog
          entry={uninstallTarget}
          busy={uninstallBusy}
          onClose={() => setUninstallTarget(null)}
          onConfirm={() => void confirmUninstall()}
        />
      ) : null}

      {grantsApp ? (
        <GrantsDialog ports={ports} app={grantsApp} onClose={() => setGrantsApp(null)} />
      ) : null}
    </div>
  );
}

function MiniCatalogCard({
  entry,
  favorite,
  onOpen,
  onFavorite,
  onInstall,
  onGrants,
  onRevoke,
  onUninstall,
}: {
  entry: MiniCatalogEntry;
  favorite: boolean;
  onOpen: () => void;
  onFavorite: () => void;
  onInstall: () => void;
  onGrants: () => void;
  onRevoke: () => void;
  onUninstall: () => void;
}) {
  const menus = [
    { label: "查看详情", onSelect: onOpen },
    { label: favorite ? "取消收藏" : "收藏", onSelect: onFavorite },
    { label: "安装/更新", onSelect: onInstall },
    { label: "权限与授权", onSelect: onGrants },
    { label: "撤回授权", onSelect: onRevoke },
    { label: "卸载并清数据", onSelect: onUninstall },
  ];
  return (
    <div className="rounded-xl border border-zinc-200 bg-white p-3" data-testid={`miniapp-${entry.app_id}`}>
      <button type="button" onClick={onOpen} className="w-full text-left">
        <p className="truncate text-sm font-medium text-zinc-800">{entry.name}</p>
        <p className="mt-0.5 truncate font-mono text-[10px] text-zinc-400">{entry.app_id}</p>
        <p className="mt-0.5 text-[11px] text-zinc-400">
          v{entry.version} · {CATEGORY_LABELS[entry.category]}
          {entry.featured ? " · 精选" : ""}
        </p>
      </button>
      <div className="mt-1 flex justify-end">
        <DotMenu items={menus} />
      </div>
    </div>
  );
}

function InstallDialog({
  entry,
  busy,
  onClose,
  onConfirm,
}: {
  entry: MiniCatalogEntry;
  busy: boolean;
  onClose: () => void;
  onConfirm: () => void;
}) {
  return (
    <Modal title="安装小程序" onClose={onClose}>
      <div className="space-y-3 text-sm" data-testid="install-dialog">
        <p className="text-zinc-600">
          {entry.name} <span className="font-mono text-xs text-zinc-400">{entry.app_id}</span>
        </p>
        <p className="text-xs text-zinc-400">
          版本 v{entry.version} · 发布者 {entry.publisher} · 安装前校验包结构与签名（无信任根时显式 NOT_IMPLEMENTED，不默认放行）
        </p>
        <p className="text-xs text-zinc-500">安装后按 scope 申请授权；敏感调用在宿主内逐次确认。</p>
        <div className="flex justify-end gap-2">
          <GhostButton onClick={onClose}>取消</GhostButton>
          <PrimaryButton onClick={onConfirm} busy={busy}>
            安装
          </PrimaryButton>
        </div>
      </div>
    </Modal>
  );
}

function RevokeDialog({
  entry,
  busy,
  onClose,
  onConfirm,
}: {
  entry: MiniCatalogEntry;
  busy: boolean;
  onClose: () => void;
  onConfirm: () => void;
}) {
  return (
    <Modal title="撤回授权" onClose={onClose}>
      <div className="space-y-3 text-sm" data-testid="revoke-dialog">
        <p className="text-zinc-600">
          将撤回 <strong>{entry.name}</strong>（<span className="font-mono text-xs">{entry.app_id}</span>）的全部授权，小程序将立即失去数据访问。
        </p>
        <div className="flex justify-end gap-2">
          <GhostButton onClick={onClose}>取消</GhostButton>
          <GhostButton tone="danger" onClick={onConfirm} disabled={busy}>
            确认撤回
          </GhostButton>
        </div>
      </div>
    </Modal>
  );
}

function UninstallDialog({
  entry,
  busy,
  onClose,
  onConfirm,
}: {
  entry: MiniCatalogEntry;
  busy: boolean;
  onClose: () => void;
  onConfirm: () => void;
}) {
  return (
    <Modal title="卸载并清除数据" onClose={onClose}>
      <div className="space-y-3 text-sm" data-testid="mini-uninstall-dialog">
        <p className="text-zinc-600">
          将卸载 <strong>{entry.name}</strong>（<span className="font-mono text-xs">{entry.app_id}</span>）并清除其本地存储（storage 键与缓存字节）。
        </p>
        <p className="text-xs text-zinc-500">该操作经 mini.catalog.uninstall 二次确认后执行，返回实际清除量。</p>
        <div className="flex justify-end gap-2">
          <GhostButton onClick={onClose}>取消</GhostButton>
          <GhostButton tone="danger" onClick={onConfirm} disabled={busy}>
            确认卸载
          </GhostButton>
        </div>
      </div>
    </Modal>
  );
}
