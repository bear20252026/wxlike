import { useCallback, useEffect, useState } from "react";
import { Icon } from "../../icons";
import { Avatar, Search, useToast } from "../../ui";
import { GROUP_INFO, GROUP_MEMBERS } from "../../data";
import { isDemoMode } from "../../demo";
import { useConversation, getWinCoreClient } from "../../service";
import { createWinBridgeApi } from "../../service/app-service";
import { useChatConvId } from "./use-chat-route";
import { describeError } from "./media-api";

/* ========================================================================== */
/* 演示态：保留 Wave 1 基线 DOM/class（reference 17 右侧成员栏）。            */
/* ========================================================================== */

function DemoMembersPanel({ onClose }: { onClose?: () => void }) {
  const toast = useToast();
  return (
    <aside className="wx-rightpanel" data-drawer="true" aria-label="群成员">
      <div className="wx-c2-members-head">
        <Search placeholder="搜索群成员" />
        <button
          type="button"
          className="wx-iconbtn wx-c2-drawer-close"
          aria-label="关闭成员栏"
          title="关闭成员栏"
          onClick={onClose}
        >
          <Icon name="close" size={16} />
        </button>
      </div>

      <div className="wx-c2-members">
        {GROUP_MEMBERS.map((name, i) => (
          <button
            key={`${name}-${i}`}
            type="button"
            className="wx-c2-member"
            onClick={() => toast(`查看成员 ${name}（演示态）`)}
          >
            <Avatar name={name} size={40} radius={4} />
            <span className="wx-c2-member__name">{name}</span>
          </button>
        ))}
        <button
          type="button"
          className="wx-c2-member wx-c2-member--add"
          onClick={() => toast("添加成员（演示态）")}
        >
          <span className="wx-c2-member__addbox">
            <Icon name="plus" size={20} />
          </span>
          <span className="wx-c2-member__name">添加</span>
        </button>
      </div>

      <button type="button" className="wx-c2-more" onClick={() => toast("查看更多成员（演示态）")}>
        查看更多
        <Icon name="chevronDown" size={13} />
      </button>

      <div className="wx-c2-info">
        <div className="wx-c2-infoblock">
          <div className="wx-c2-infolabel">群聊名称</div>
          <div className="wx-c2-infovalue wx-c2-infovalue--single">{GROUP_INFO.name}</div>
        </div>

        <div className="wx-c2-infoblock">
          <div className="wx-c2-infolabel">群公告</div>
          <button
            type="button"
            className="wx-c2-info-row"
            onClick={() => toast("群公告（演示态）")}
          >
            <Icon name="mute" size={15} style={{ color: "var(--wx-warning)" }} />
            <span className="wx-c2-info-row__text">
              <span className="wx-c2-info-row__link">{GROUP_INFO.announcement}</span>
              <span className="wx-c2-info-row__sub">欢迎加入本群交流！</span>
            </span>
            <Icon name="chevronRight" size={14} />
          </button>
        </div>

        <div className="wx-c2-infoblock">
          <div className="wx-c2-infolabel">备注</div>
          <div className="wx-c2-infovalue wx-c2-infovalue--muted">{GROUP_INFO.remark}</div>
        </div>

        <div className="wx-c2-infoblock">
          <div className="wx-c2-infolabel">我在本群的昵称</div>
          <div className="wx-c2-infovalue">{GROUP_INFO.myNick}</div>
        </div>

        <button
          type="button"
          className="wx-c2-infoblock wx-c2-info-row"
          onClick={() => toast("群二维码（演示态）")}
        >
          <span className="wx-c2-infolabel" style={{ margin: 0, flex: 1 }}>
            群二维码
          </span>
          <Icon name="qr" size={16} />
          <Icon name="chevronRight" size={14} />
        </button>
      </div>
    </aside>
  );
}

/* ========================================================================== */
/* 真实态：relations.group.members（dispatch.inc 288 行）。                    */
/* 添加成员走 relations.group.member.add（dispatch.inc 289 行，已接真），      */
/* 交互口径与 group-settings.tsx 的“添加成员”一致：输入用户 ID、成功刷新列表、 */
/* 失败展示服务端/VALIDATION 真实原因；不做假按钮。                            */
/* ========================================================================== */

interface GroupMember {
  user_id: string;
  name: string;
  role: string;
  joined_at_ms?: string;
}

interface GroupMembersReply {
  group_id?: string;
  name?: string;
  my_role?: string;
  members?: GroupMember[];
}

function roleLabel(role: string): string {
  if (role === "owner") return "群主";
  if (role === "admin") return "管理员";
  return "成员";
}

function RealMembersPanel({ onClose }: { onClose?: () => void }) {
  const convId = useChatConvId();
  const convState = useConversation();
  const toast = useToast();
  const [query, setQuery] = useState("");
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [data, setData] = useState<GroupMembersReply | null>(null);
  // 添加成员内联编辑器：与 group-settings.tsx 同一套 state/文案口径。
  const [addOpen, setAddOpen] = useState(false);
  const [addMemberId, setAddMemberId] = useState("");
  const [addMemberBusy, setAddMemberBusy] = useState(false);
  const [addMemberError, setAddMemberError] = useState<string | null>(null);
  const [addMemberOk, setAddMemberOk] = useState<string | null>(null);

  const conv = convId ? convState.items.find((c) => c.conv_id === convId) : undefined;

  const load = useCallback(async () => {
    if (!convId) return;
    setLoading(true);
    setError(null);
    try {
      const client = getWinCoreClient();
      const res = await client.call<GroupMembersReply>("relations.group.members", {
        group_id: convId,
      });
      setData(res);
    } catch (e) {
      setError(describeError(e));
    } finally {
      setLoading(false);
    }
  }, [convId]);

  useEffect(() => {
    void load();
  }, [load]);

  // 与 group-settings.tsx onAddMember 同一口径：trim 校验 → member.add(user_ids[])
  // → 成功提示并重新拉取成员列表；失败原样展示桥/服务端错误（含 VALIDATION）。
  const onAddMember = useCallback(async () => {
    if (!convId || addMemberBusy) return;
    const uid = addMemberId.trim();
    if (!uid) {
      setAddMemberError("请输入要添加的用户 ID");
      return;
    }
    setAddMemberBusy(true);
    setAddMemberError(null);
    setAddMemberOk(null);
    try {
      const res = await createWinBridgeApi(getWinCoreClient()).groupMemberAdd(convId, [uid]);
      setAddMemberOk(`已添加 ${res.added} 名成员`);
      setAddMemberId("");
      await load();
    } catch (e) {
      setAddMemberError(e instanceof Error ? e.message : String(e));
    } finally {
      setAddMemberBusy(false);
    }
  }, [convId, addMemberBusy, addMemberId, load]);

  const onToggleAdd = useCallback(() => {
    setAddOpen((open) => {
      const next = !open;
      if (!next) {
        setAddMemberId("");
        setAddMemberError(null);
        setAddMemberOk(null);
      }
      return next;
    });
  }, []);

  const members = data?.members ?? [];
  const filtered = members.filter(
    (m) => !query.trim() || m.name.includes(query.trim()) || m.user_id.includes(query.trim()),
  );
  const groupName = data?.name || conv?.title || "群聊";

  return (
    <aside className="wx-rightpanel" data-drawer="true" aria-label="群成员">
      <div className="wx-c2-members-head">
        <Search placeholder="搜索群成员" value={query} onChange={setQuery} />
        <button
          type="button"
          className="wx-iconbtn wx-c2-drawer-close"
          aria-label="关闭成员栏"
          title="关闭成员栏"
          onClick={onClose}
        >
          <Icon name="close" size={16} />
        </button>
      </div>

      {loading && (
        <div className="wx-c2-members-state" aria-label="群成员加载中">
          <span className="wx-c2-skeleton__line" />
          <span className="wx-c2-skeleton__line" />
        </div>
      )}

      {!loading && error && (
        <div className="wx-c2-inline-error wx-c2-inline-error--block" role="alert">
          <span>群成员加载失败：{error}</span>
          <button type="button" className="wx-c2-inline-error__retry" onClick={() => void load()}>
            重试
          </button>
        </div>
      )}

      {!loading && !error && (
        <>
          <div className="wx-c2-members">
            {filtered.map((m) => (
              <button
                key={m.user_id || m.name}
                type="button"
                className="wx-c2-member"
                onClick={() => toast(`${m.name}（${roleLabel(m.role)}）`)}
              >
                <Avatar name={m.name || m.user_id || "?"} size={40} radius={4} />
                <span className="wx-c2-member__name">
                  {m.name || m.user_id}
                  {m.role === "owner" || m.role === "admin" ? (
                    <span className={"wx-c2-member-role wx-c2-member-role--" + m.role}>
                      {roleLabel(m.role)}
                    </span>
                  ) : null}
                </span>
              </button>
            ))}
            <button
              type="button"
              className="wx-c2-member wx-c2-member--add"
              aria-label="添加成员"
              aria-expanded={addOpen}
              aria-controls="wx-c2-addmember"
              onClick={onToggleAdd}
            >
              <span className="wx-c2-member__addbox">
                <Icon name="plus" size={20} />
              </span>
              <span className="wx-c2-member__name">添加</span>
            </button>
          </div>

          {addOpen ? (
            <div className="wx-c2-addmember" id="wx-c2-addmember" role="group" aria-label="添加成员">
              <div style={{ display: "flex", gap: 8, alignItems: "center" }}>
                <input
                  className="wx-c2-set-input"
                  value={addMemberId}
                  aria-label="添加成员用户 ID"
                  placeholder="用户 ID"
                  disabled={!convId || addMemberBusy}
                  onChange={(e) => setAddMemberId(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") void onAddMember();
                  }}
                  style={{
                    flex: 1,
                    minWidth: 0,
                    height: 30,
                    padding: "0 10px",
                    borderRadius: 6,
                    border: "1px solid var(--wx-border-strong)",
                    background: "var(--wx-bg-input-plain)",
                    color: "var(--wx-text-primary)",
                    fontSize: 13,
                  }}
                />
                <button
                  type="button"
                  className="wx-c2-select"
                  aria-label="确认添加成员"
                  disabled={!convId || addMemberBusy || !addMemberId.trim()}
                  onClick={() => void onAddMember()}
                >
                  {addMemberBusy ? "添加中…" : "添加"}
                </button>
              </div>
              <div className="wx-c2-addmember__hint">
                输入用户 ID 拉人入群（relations.group.member.add）；完整选择器待通讯录选择器接入。
              </div>
              {addMemberError ? (
                <div className="wx-c2-inline-error wx-c2-inline-error--block" role="alert">
                  <span>添加成员失败：{addMemberError}</span>
                </div>
              ) : null}
              {addMemberOk ? (
                <div
                  className="wx-c2-inline-error wx-c2-inline-error--block"
                  style={{ color: "var(--wx-brand)" }}
                  role="status"
                >
                  <span>{addMemberOk}</span>
                </div>
              ) : null}
            </div>
          ) : null}

          <button
            type="button"
            className="wx-c2-more"
            onClick={() => toast(`共 ${members.length} 名成员`)}
          >
            查看更多
            <Icon name="chevronDown" size={13} />
          </button>

          <div className="wx-c2-info">
            <div className="wx-c2-infoblock">
              <div className="wx-c2-infolabel">群聊名称</div>
              <div className="wx-c2-infovalue wx-c2-infovalue--single">{groupName}</div>
            </div>

            <div className="wx-c2-infoblock">
              <div className="wx-c2-infolabel">我的角色</div>
              <div className="wx-c2-infovalue">{roleLabel(data?.my_role ?? "member")}</div>
            </div>

            <div className="wx-c2-infoblock">
              <div className="wx-c2-infolabel">群公告</div>
              <div className="wx-c2-infovalue wx-c2-infovalue--muted">桥未提供群公告读取字段</div>
            </div>

            <div className="wx-c2-infoblock">
              <div className="wx-c2-infolabel">备注</div>
              <div className="wx-c2-infovalue wx-c2-infovalue--muted">桥未提供群备注读取字段</div>
            </div>

            <div className="wx-c2-infoblock">
              <div className="wx-c2-infolabel">我在本群的昵称</div>
              <div className="wx-c2-infovalue wx-c2-infovalue--muted">桥未提供该字段</div>
            </div>

            <button
              type="button"
              className="wx-c2-infoblock wx-c2-info-row"
              onClick={() => toast("群二维码暂未实现")}
            >
              <span className="wx-c2-infolabel" style={{ margin: 0, flex: 1 }}>
                群二维码
              </span>
              <Icon name="qr" size={16} />
              <Icon name="chevronRight" size={14} />
            </button>
          </div>
        </>
      )}
    </aside>
  );
}

/** Right-hand group member panel (reference 17).
 *  Wide: 260px inline column. <=1079px: win.css turns .wx-rightpanel into a drawer. */
export function MembersPanel({ onClose }: { onClose?: () => void }) {
  if (isDemoMode()) {
    return <DemoMembersPanel onClose={onClose} />;
  }
  return <RealMembersPanel onClose={onClose} />;
}
