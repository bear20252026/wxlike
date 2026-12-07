import { useCallback, useEffect, useState, type JSX } from "react";
import {
  AlertTriangle,
  HelpCircle,
  Loader2,
  RefreshCw,
  Server,
  Wifi,
  WifiOff,
  X,
} from "lucide-react";
import { ACTIONS, domainError, type DomainError } from "../../shell/core-contract";
import { useCoreAction, useToast } from "../../shell/store";
import { Button, InlineError, Spinner, cn } from "../../shell/ui";

/** 契约第三节：app.server.config.get / app.connection.status 的 data 形状。 */
interface ServerConfig {
  base_url: string;
  default_base_url: string;
  source: "default" | "saved" | "env";
  configurable: boolean;
}

interface ConnectionStatus {
  state: "online" | "offline" | "connecting" | "unknown";
  base_url: string;
  attempts: number;
  last_error: string | null;
  last_event_at_ms: number;
}

const SOURCE_LABEL: Record<ServerConfig["source"], string> = {
  default: "内置默认地址",
  saved: "本地保存的地址",
  env: "环境变量 WXLIKE_SERVER",
};

const STATUS_META: Record<ConnectionStatus["state"], { label: string; className: string; icon: JSX.Element }> = {
  online: {
    label: "已连接",
    className: "bg-[var(--accent-soft)] text-[var(--accent-ink)]",
    icon: <Wifi size={12} />,
  },
  offline: {
    label: "离线",
    className: "bg-[var(--danger)]/10 text-[var(--danger)]",
    icon: <WifiOff size={12} />,
  },
  connecting: {
    label: "连接中",
    className: "bg-[var(--warn)]/10 text-[var(--warn)]",
    icon: <Loader2 size={12} className="spin" />,
  },
  unknown: {
    label: "状态未知",
    className: "bg-[var(--surface-3)] text-[var(--muted)]",
    icon: <HelpCircle size={12} />,
  },
};

/** 客户端侧校验：非空、http(s) 前缀、含主机名、无尾斜杠（契约：非法值服务端回 VALIDATION）。 */
export function validateServerBaseUrl(value: string): string | null {
  const trimmed = value.trim();
  if (!trimmed) return "服务器地址不能为空";
  let url: URL;
  try {
    url = new URL(trimmed);
  } catch {
    return "地址格式不正确，需以 http:// 或 https:// 开头并包含主机名";
  }
  if (url.protocol !== "http:" && url.protocol !== "https:") {
    return "仅支持 http:// 或 https:// 地址";
  }
  if (!url.hostname) return "地址缺少主机名";
  if (trimmed.endsWith("/")) return "地址不能以尾斜杠 / 结尾（请填写到主机与端口为止）";
  return null;
}

function formatEventTime(ms: number): string {
  if (!Number.isFinite(ms) || ms <= 0) return "—";
  const date = new Date(ms);
  if (!Number.isFinite(date.getTime())) return "—";
  return date.toLocaleString("zh-CN", { hour12: false });
}

export function ServerSettingsPage({ onClose }: { onClose?: () => void }): JSX.Element {
  const dispatch = useCoreAction();
  const toast = useToast();

  const [config, setConfig] = useState<ServerConfig | null>(null);
  const [baseUrl, setBaseUrlDraft] = useState("");
  const [configLoading, setConfigLoading] = useState(true);
  const [configError, setConfigError] = useState<DomainError | null>(null);

  const [saving, setSaving] = useState(false);
  const [saveError, setSaveError] = useState<DomainError | null>(null);

  const [status, setStatus] = useState<ConnectionStatus | null>(null);
  const [statusLoading, setStatusLoading] = useState(true);
  const [statusError, setStatusError] = useState<DomainError | null>(null);
  const [reconnecting, setReconnecting] = useState(false);

  const loadConfig = useCallback(async () => {
    setConfigLoading(true);
    setConfigError(null);
    const response = await dispatch<ServerConfig>(ACTIONS.serverConfigGet, {}, { silent: true });
    if (response.ok) {
      setConfig(response.data);
      setBaseUrlDraft(response.data.base_url ?? "");
    } else {
      setConfigError(response.error);
    }
    setConfigLoading(false);
  }, [dispatch]);

  const loadStatus = useCallback(async () => {
    setStatusLoading(true);
    setStatusError(null);
    const response = await dispatch<ConnectionStatus>(ACTIONS.connectionStatus, {}, { silent: true });
    if (response.ok) {
      setStatus(response.data);
    } else {
      setStatusError(response.error);
    }
    setStatusLoading(false);
  }, [dispatch]);

  useEffect(() => {
    void loadConfig();
    void loadStatus();
  }, [loadConfig, loadStatus]);

  const save = async () => {
    const problem = validateServerBaseUrl(baseUrl);
    if (problem) {
      setSaveError(domainError("VALIDATION", problem, "local"));
      return;
    }
    setSaving(true);
    setSaveError(null);
    const response = await dispatch<{ base_url: string; applied: boolean }>(
      ACTIONS.serverConfigSet,
      { base_url: baseUrl.trim() },
      { silent: true },
    );
    setSaving(false);
    if (response.ok) {
      toast("服务器地址已保存，客户端正在按新地址重连");
      setConfig((prev) => (prev ? { ...prev, base_url: response.data.base_url } : prev));
      setBaseUrlDraft(response.data.base_url);
      void loadStatus();
      onClose?.();
    } else {
      // VALIDATION 等错误码如实展示；useCoreAction 已 silent，这里由内联错误承担提示。
      setSaveError(response.error);
    }
  };

  const reconnect = async () => {
    if (reconnecting) return;
    setReconnecting(true);
    const response = await dispatch<{ state: string }>(ACTIONS.connectionReconnect, {}, { silent: true });
    setReconnecting(false);
    if (response.ok) {
      toast("已发起重新连接");
      setStatus((prev) => (prev ? { ...prev, state: "connecting" } : prev));
      void loadStatus();
    } else {
      setStatusError(response.error);
    }
  };

  const statusMeta = status ? STATUS_META[status.state] : null;

  return (
    <div className="mx-auto flex w-full max-w-[580px] flex-col gap-4" data-testid="server-settings-page">
      <div className="flex items-start justify-between gap-3">
        <div>
          <h2 className="flex items-center gap-2 text-[14px] font-semibold text-[var(--ink)]">
            <Server size={15} /> 服务器地址
          </h2>
          <p className="mt-1 text-[10.5px] leading-5 text-[var(--muted)]">
            这里只修改本客户端连接的服务器地址，<span className="font-medium text-[var(--ink-2)]">不会在本机部署或启动服务端</span>
            ；服务端需要由你填写的地址提供。地址保存在客户端本地（Rust 侧 SQLite kv），不写入浏览器 localStorage。
          </p>
        </div>
        {onClose ? (
          <IconClose onClick={onClose} />
        ) : null}
      </div>

      <section className="rounded-lg border border-[var(--line)] bg-[var(--surface-2)] p-3.5">
        <div className="mb-2 flex items-center justify-between gap-2">
          <h3 className="text-[11.5px] font-medium text-[var(--ink)]">连接地址</h3>
          {config ? (
            <span className="text-[9px] text-[var(--muted)]">
              当前来源：{SOURCE_LABEL[config.source] ?? config.source}
              {config.default_base_url && config.default_base_url !== config.base_url
                ? ` · 内置默认 ${config.default_base_url}`
                : ""}
            </span>
          ) : null}
        </div>

        {configLoading ? (
          <div className="py-3">
            <Spinner label="正在读取当前服务器配置…" />
          </div>
        ) : (
          <>
            {configError ? (
              <div className="mb-2 flex flex-col items-start gap-1.5">
                <InlineError error={configError} />
                <Button size="sm" variant="ghost" onClick={() => void loadConfig()} data-testid="server-config-retry">
                  <RefreshCw size={11} /> 重试读取
                </Button>
              </div>
            ) : null}
            <label className="block">
              <span className="mb-1 block text-[10.5px] font-medium text-[var(--ink-2)]">Base URL</span>
              <input
                value={baseUrl}
                onChange={(event) => {
                  setBaseUrlDraft(event.target.value);
                  if (saveError) setSaveError(null);
                }}
                onKeyDown={(event) => {
                  if (event.key === "Enter") void save();
                }}
                placeholder="https://im.example.com"
                aria-label="服务器 Base URL"
                className="h-9 w-full rounded-md border border-[var(--line-strong)] bg-[var(--surface)] px-3 font-mono text-[12px] text-[var(--ink)] outline-none placeholder:text-[var(--muted)] focus:border-[var(--accent)]"
                data-testid="server-config-input"
              />
            </label>
            <InlineError error={saveError} />
            <div className="mt-2.5 flex items-center gap-2">
              <Button size="sm" variant="primary" onClick={() => void save()} pending={saving} data-testid="server-config-save">
                保存并应用
              </Button>
              <span className="text-[9px] text-[var(--muted)]">仅接受 http:// 或 https:// 前缀，且不能以 / 结尾</span>
            </div>
          </>
        )}
      </section>

      <section className="rounded-lg border border-[var(--line)] bg-[var(--surface-2)] p-3.5">
        <div className="mb-2 flex items-center justify-between gap-2">
          <h3 className="text-[11.5px] font-medium text-[var(--ink)]">连接状态</h3>
          <Button size="sm" variant="secondary" onClick={() => void reconnect()} pending={reconnecting} data-testid="server-reconnect">
            <RefreshCw size={11} /> 立即重连
          </Button>
        </div>

        {statusLoading ? (
          <div className="py-2">
            <Spinner label="正在读取连接状态…" />
          </div>
        ) : statusError ? (
          <div className="flex flex-col items-start gap-1.5">
            <InlineError error={statusError} />
            <Button size="sm" variant="ghost" onClick={() => void loadStatus()} data-testid="server-status-retry">
              <RefreshCw size={11} /> 重新读取状态
            </Button>
          </div>
        ) : status && statusMeta ? (
          <dl className="grid grid-cols-[88px_1fr] gap-x-3 gap-y-1.5 text-[10.5px]">
            <dt className="text-[var(--muted)]">状态</dt>
            <dd>
              <span
                className={cn("inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-[9.5px] font-medium", statusMeta.className)}
                data-testid="server-status-state"
              >
                {statusMeta.icon} {statusMeta.label}
              </span>
            </dd>
            <dt className="text-[var(--muted)]">Base URL</dt>
            <dd className="break-all font-mono text-[var(--ink)]" data-testid="server-status-base-url">
              {status.base_url || "—"}
            </dd>
            <dt className="text-[var(--muted)]">尝试次数</dt>
            <dd className="tabular-nums text-[var(--ink)]" data-testid="server-status-attempts">
              {status.attempts}
            </dd>
            <dt className="text-[var(--muted)]">最近错误</dt>
            <dd className="break-all text-[var(--ink-2)]" data-testid="server-status-last-error">
              {status.last_error ? (
                <span className="flex items-start gap-1">
                  <AlertTriangle size={11} className="mt-0.5 shrink-0 text-[var(--danger)]" />
                  {status.last_error}
                </span>
              ) : (
                "无"
              )}
            </dd>
            <dt className="text-[var(--muted)]">最近事件</dt>
            <dd className="tabular-nums text-[var(--ink-2)]" data-testid="server-status-updated">
              {formatEventTime(status.last_event_at_ms)}
            </dd>
          </dl>
        ) : (
          <p className="text-[10px] text-[var(--muted)]">暂无连接状态数据。</p>
        )}
      </section>
    </div>
  );
}

function IconClose({ onClick }: { onClick: () => void }): JSX.Element {
  return (
    <button
      type="button"
      aria-label="关闭服务器设置"
      title="关闭"
      onClick={onClick}
      className="grid h-7 w-7 shrink-0 place-items-center rounded-md text-[var(--muted)] hover:bg-[var(--surface-3)] hover:text-[var(--ink)]"
      data-testid="server-settings-close"
    >
      <X size={15} />
    </button>
  );
}
