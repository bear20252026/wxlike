/**
 * 小程序「权限与授权」面板（第八轮）。
 *
 * 最小真实入口：打开时按当前 app_id 调 mini.grants（ports.grants(appId)，
 * 桥参数 app_id 可选，这里固定传当前应用），列出服务端返回的 MiniGrant 字段
 * （scopes / granted_at / expires_at），不编造字段、不把失败显示成“没有授权”。
 *
 * 撤销/授予：mini.revoke（DELETE /api/mini-grants/{app_id}，按应用整体撤回）与
 * mini.grant（POST {app_id,scopes}）在桥与 MiniAppApi 中均真实存在；但本面板只做
 * 只读展示——撤销已由卡片菜单「撤回授权」（RevokeDialog）承担，授予新 scope 需要
 * 授权选择器，这里不放假按钮。面板打开且有 app_id 时注册 "mini-grants-panel"
 * resume，重连后复用同一个 loadGrants；关闭即卸载注销。
 */

import { useCallback, useEffect, useState } from "react";
import { errorText } from "../../lib/http";
import { isUpstreamMissing } from "./api";
import type { MiniAppRecord, MiniGrant, MiniPorts } from "./model";
import { Banner, EmptyState, GhostButton, Modal } from "../content/ui";
import { useResumeOnReconnect } from "../../shell/resume-registry";

export function GrantsDialog({
  ports,
  app,
  onClose,
}: {
  ports: MiniPorts;
  app: MiniAppRecord;
  onClose: () => void;
}) {
  const [grants, setGrants] = useState<MiniGrant[] | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState("");

  // 复用同一请求函数：挂载拉取与 resume 重拉都走这里，不复制请求逻辑。
  const loadGrants = useCallback(async () => {
    setLoading(true);
    setError("");
    try {
      const rows = await ports.grants(app.app_id);
      // 先成功再替换；失败时保留上一次列表（首次为 null，不冒充空列表）。
      setGrants(rows);
    } catch (err) {
      setGrants(null);
      if (isUpstreamMissing(err)) {
        setError("小程序授权接口（G08 MiniAppPort）尚未开通或未挂载，无法读取授权列表。");
      } else {
        setError(errorText(err));
      }
    } finally {
      setLoading(false);
    }
  }, [ports, app.app_id]);

  useEffect(() => {
    void loadGrants();
  }, [loadGrants]);

  // 组件仅在弹窗打开时挂载，因此这里的注册天然“按当前上下文条件进行”；关闭即注销。
  useResumeOnReconnect("mini-grants-panel", loadGrants);

  return (
    <Modal title={`权限与授权 · ${app.name}`} onClose={onClose}>
      <div className="space-y-3 text-sm" data-testid="mini-grants-dialog">
        <p className="font-mono text-xs text-zinc-400">{app.app_id}</p>

        {loading ? (
          <p className="text-xs text-zinc-400" data-testid="mini-grants-loading">
            加载中…
          </p>
        ) : null}

        {error ? <Banner tone="error" text={error} /> : null}

        {!loading && !error && grants !== null && grants.length === 0 ? (
          <EmptyState title="该应用暂无已授予权限" hint="授权由小程序在安装或调用敏感能力时申请" />
        ) : null}

        {grants && grants.length > 0 ? (
          <ul className="space-y-2" data-testid="mini-grants-list">
            {grants.map((grant, index) => (
              <li
                key={`${grant.app_id}-${grant.granted_at}-${index}`}
                className="rounded-lg border border-zinc-200 p-2"
                data-testid="mini-grant-item"
              >
                <p className="text-[11px] text-zinc-500">授权时间戳：{grant.granted_at}</p>
                <ul className="mt-1 flex flex-wrap gap-1">
                  {grant.scopes.map((scope) => (
                    <li
                      key={scope}
                      className="rounded bg-zinc-100 px-1.5 py-0.5 font-mono text-[11px] text-zinc-700"
                      data-testid="mini-grant-scope"
                    >
                      {scope}
                    </li>
                  ))}
                </ul>
                {grant.expires_at !== undefined ? (
                  <p className="mt-1 text-[11px] text-zinc-400">到期时间戳：{grant.expires_at}</p>
                ) : null}
              </li>
            ))}
          </ul>
        ) : null}

        <p className="text-[11px] leading-relaxed text-zinc-400">
          本面板只读取展示（mini.grants）。撤回全部授权请关闭后使用卡片菜单「撤回授权」（mini.revoke，按应用整体撤回）；
          授予新的 scope 需要授权选择器，本面板不提供未实现的假按钮。
        </p>

        <div className="flex justify-end">
          <GhostButton onClick={onClose}>关闭</GhostButton>
        </div>
      </div>
    </Modal>
  );
}
