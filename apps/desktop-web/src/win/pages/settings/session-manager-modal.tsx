/**
 * 登录设备与会话管理（设置 → 账号）：真实调用 identity.session.list /
 * identity.device.list / identity.session.revoke / identity.device.revoke。
 *
 * 约定：
 * - 只展示脱敏字段（不读取 `/api/sessions` 里的 push_devices 推送令牌）；
 * - 撤销失败（如 step-up 未满足、会话已失效）原样报错，不伪造成功；
 * - 当前会话不允许在 UI 内撤销（退出登录走账号页既有入口）。
 */
import { useCallback, useEffect, useState } from "react";
import { Btn, Modal, useToast } from "../../ui";
import { getSecurityClient, type DeviceInfo, type SessionInfo } from "../../service";
import { errMessage } from "./settings-shared";

function fmtTime(ms: number): string {
  if (!Number.isFinite(ms) || ms <= 0) return "未知";
  const d = new Date(ms);
  return Number.isNaN(d.getTime()) ? "未知" : d.toLocaleString();
}

function sessionLabel(s: SessionInfo): string {
  return s.deviceName || s.deviceId || "未命名设备";
}

export function SessionManagerModal({ open, onClose }: { open: boolean; onClose: () => void }) {
  const toast = useToast();
  const [sessions, setSessions] = useState<SessionInfo[]>([]);
  const [devices, setDevices] = useState<DeviceInfo[]>([]);
  const [loading, setLoading] = useState(false);
  const [busyKey, setBusyKey] = useState<string | null>(null);
  const [sessionError, setSessionError] = useState<string | null>(null);
  const [deviceError, setDeviceError] = useState<string | null>(null);

  const load = useCallback(async () => {
    setLoading(true);
    const [sRes, dRes] = await Promise.allSettled([getSecurityClient().sessions(), getSecurityClient().devices()]);
    if (sRes.status === "fulfilled") {
      setSessions(sRes.value.sessions);
      setSessionError(null);
    } else {
      setSessions([]);
      setSessionError(errMessage(sRes.reason));
    }
    if (dRes.status === "fulfilled") {
      setDevices(dRes.value);
      setDeviceError(null);
    } else {
      setDevices([]);
      setDeviceError(errMessage(dRes.reason));
    }
    setLoading(false);
  }, []);

  useEffect(() => {
    if (!open) return;
    void load();
  }, [open, load]);

  const revokeSession = async (s: SessionInfo) => {
    if (busyKey) return;
    setBusyKey(`s:${s.sid}`);
    try {
      await getSecurityClient().revokeSession(s.sid);
      toast("已下线该会话");
      await load();
    } catch (e) {
      toast(`下线会话失败：${errMessage(e)}`);
    } finally {
      setBusyKey(null);
    }
  };

  const revokeOthers = async () => {
    if (busyKey) return;
    setBusyKey("others");
    try {
      const res = await getSecurityClient().revokeOtherSessions();
      if (res.failed.length > 0) {
        toast(`已下线 ${res.revoked} 个会话，${res.failed.length} 个失败：${res.failed[0]?.message ?? ""}`);
      } else {
        toast(res.revoked > 0 ? `已下线其余 ${res.revoked} 个会话` : "没有其他登录会话");
      }
      await load();
    } catch (e) {
      toast(`下线其他设备失败：${errMessage(e)}`);
    } finally {
      setBusyKey(null);
    }
  };

  const revokeDevice = async (d: DeviceInfo) => {
    if (busyKey) return;
    setBusyKey(`d:${d.deviceId}`);
    try {
      await getSecurityClient().revokeDevice(d.deviceId);
      toast("已撤销该设备");
      await load();
    } catch (e) {
      toast(`撤销设备失败：${errMessage(e)}`);
    } finally {
      setBusyKey(null);
    }
  };

  const hasOther = sessions.some((s) => !s.current && s.sid);

  return (
    <Modal
      open={open}
      onClose={onClose}
      title="登录设备与会话"
      width={620}
      footer={
        <div style={{ display: "flex", justifyContent: "flex-end", gap: 8 }}>
          <Btn size="sm" onClick={() => void load()} disabled={loading}>
            {loading ? "刷新中…" : "刷新"}
          </Btn>
          <Btn size="sm" onClick={onClose}>
            关闭
          </Btn>
        </div>
      }
    >
      <div style={{ display: "flex", flexDirection: "column", gap: 14, minHeight: 220 }}>
        <section>
          <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8 }}>
            <div style={{ fontSize: 13, fontWeight: 600 }}>登录会话</div>
            <Btn
              size="sm"
              variant="danger"
              disabled={busyKey !== null || !hasOther}
              onClick={() => void revokeOthers()}
            >
              {busyKey === "others" ? "下线中…" : "下线其他设备"}
            </Btn>
          </div>
          {sessionError ? (
            <div className="wx-set-error" role="alert" style={{ marginTop: 8 }}>
              会话列表读取失败：{sessionError}
            </div>
          ) : null}
          {!loading && !sessionError && sessions.length === 0 ? (
            <div className="wx-tiny" style={{ marginTop: 8 }}>
              暂无登录会话
            </div>
          ) : null}
          <div style={{ display: "flex", flexDirection: "column", gap: 6, marginTop: 8 }}>
            {sessions.map((s) => (
              <div
                key={s.sid || `${s.deviceId}:${s.createdAt}`}
                style={{
                  display: "flex",
                  alignItems: "center",
                  gap: 8,
                  border: "1px solid var(--wx-border, #e5e7eb)",
                  borderRadius: 8,
                  padding: "8px 10px",
                }}
              >
                <div style={{ flex: 1, minWidth: 0 }}>
                  <div style={{ fontSize: 13, fontWeight: 500 }}>
                    {sessionLabel(s)}
                    {s.current ? (
                      <span className="wx-tiny" style={{ marginLeft: 6 }}>
                        当前设备
                      </span>
                    ) : null}
                  </div>
                  <div className="wx-tiny" style={{ marginTop: 2 }}>
                    IP {s.ip || "未知"} · 最近活动 {fmtTime(s.lastSeen)} · 登录于 {fmtTime(s.createdAt)}
                  </div>
                </div>
                {s.current ? (
                  <span className="wx-tiny">当前会话</span>
                ) : (
                  <Btn
                    size="sm"
                    variant="danger"
                    disabled={busyKey !== null || !s.sid}
                    onClick={() => void revokeSession(s)}
                  >
                    {busyKey === `s:${s.sid}` ? "下线中…" : "下线"}
                  </Btn>
                )}
              </div>
            ))}
          </div>
        </section>

        <section>
          <div style={{ fontSize: 13, fontWeight: 600 }}>设备</div>
          {deviceError ? (
            <div className="wx-set-error" role="alert" style={{ marginTop: 8 }}>
              设备列表读取失败：{deviceError}
            </div>
          ) : null}
          {!loading && !deviceError && devices.length === 0 ? (
            <div className="wx-tiny" style={{ marginTop: 8 }}>
              暂无已登记设备
            </div>
          ) : null}
          <div style={{ display: "flex", flexDirection: "column", gap: 6, marginTop: 8 }}>
            {devices.map((d) => {
              const pushOnly = d.deviceId.startsWith("push:");
              return (
                <div
                  key={d.deviceId || `${d.platform}:${d.lastSeen}`}
                  style={{
                    display: "flex",
                    alignItems: "center",
                    gap: 8,
                    border: "1px solid var(--wx-border, #e5e7eb)",
                    borderRadius: 8,
                    padding: "8px 10px",
                  }}
                >
                  <div style={{ flex: 1, minWidth: 0 }}>
                    <div style={{ fontSize: 13, fontWeight: 500 }}>
                      {d.platform || "未知平台"}
                      {d.current ? (
                        <span className="wx-tiny" style={{ marginLeft: 6 }}>
                          当前设备
                        </span>
                      ) : null}
                      {d.pushEnabled ? (
                        <span className="wx-tiny" style={{ marginLeft: 6 }}>
                          已登记推送
                        </span>
                      ) : null}
                    </div>
                    <div className="wx-tiny" style={{ marginTop: 2 }}>
                      最近活动 {fmtTime(d.lastSeen)}
                      {pushOnly ? " · 仅推送注册，无存活会话" : ""}
                    </div>
                  </div>
                  {pushOnly || d.current ? (
                    <span className="wx-tiny">{pushOnly ? "仅推送" : "当前设备"}</span>
                  ) : (
                    <Btn
                      size="sm"
                      variant="danger"
                      disabled={busyKey !== null || !d.deviceId}
                      onClick={() => void revokeDevice(d)}
                    >
                      {busyKey === `d:${d.deviceId}` ? "撤销中…" : "撤销设备"}
                    </Btn>
                  )}
                </div>
              );
            })}
          </div>
        </section>
      </div>
    </Modal>
  );
}