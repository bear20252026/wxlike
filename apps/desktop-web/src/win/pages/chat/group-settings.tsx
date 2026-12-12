import { useEffect, useState, type CSSProperties } from "react";
import { Icon } from "../../icons";
import { Modal, Switch, useToast } from "../../ui";
import { isDemoMode } from "../../demo";
import {
  getWinCoreClient,
  useConversation,
  useDesktopAppService,
  type Conversation,
} from "../../service";
import { createWinBridgeApi, type WinGroupSettings } from "../../service/app-service";
import { serviceErrorCode } from "../../shell/conversation-actions";

const NAV = [
  { id: "account", label: "账号与存储", icon: "account" },
  { id: "general", label: "通用", icon: "gear" },
  { id: "shortcuts", label: "快捷键", icon: "keyboard" },
  { id: "notify", label: "通知", icon: "bell" },
  { id: "plugins", label: "插件", icon: "plugin" },
  { id: "about", label: "关于", icon: "info" },
] as const;

/** 真实态未接入写操作的统一说明（禁用控件 + 可见文案，不允许纯本地开关假装生效）。 */
const UNIMPLEMENTED_NOTE =
  "当前版本未接入（未实现）：外观、字体、语言、翻译与文件偏好等写操作尚未接入群设置，对应控件已禁用；置顶、免打扰、群公告、入群审批、全员禁言、我的备注与添加成员已接真实桥，群改名与群二维码因服务端缺接口已禁用。";

const DISABLED_TITLE = "当前版本未接入";

/** Group settings modal (reference 21): left nav + grouped rows, switches, selects.
 *  win.css turns .wx-setmodal into full-screen at <=759px and .wx-modal at <=559px.
 *
 *  双模式纪律：
 *  - 演示态（?demo=1）：保留 Wave 1 纯本地 state + demo toast 基线，行为不变；
 *  - 真实态：只接桥已核实存在的 action（conversation.setPinned/setMuted、
 *    relations.group.settings.get/set、announcement.get/set、remark.set、member.add、
 *    relations.group.members 经聊天页成员面板）；服务端缺接口的群改名/群二维码一律
 *    disabled + 原因，绝不本地假装生效。 */
export function GroupSettingsModal({
  open,
  onClose,
  chatId,
  onOpenMembers,
}: {
  open: boolean;
  onClose: () => void;
  /** 当前会话 id；真实态置顶/免打扰/群改名都依赖它。 */
  chatId?: string;
  /** 打开聊天页右侧真实成员面板（relations.group.members）。 */
  onOpenMembers?: () => void;
}) {
  const [nav, setNav] = useState<(typeof NAV)[number]["id"]>("general");
  // 以下本地 state 仅演示态基线使用；真实态不读取、不写回。
  const [autoTranslate, setAutoTranslate] = useState(false);
  const [readonlyFiles, setReadonlyFiles] = useState(true);
  const [searchHistory, setSearchHistory] = useState(true);
  const [fontSize, setFontSize] = useState(42);
  const toast = useToast();

  const demo = isDemoMode();
  const svc = useDesktopAppService();
  const convState = useConversation();
  const conv: Conversation | undefined = chatId
    ? convState.items.find((row) => row.conv_id === chatId)
    : undefined;

  // 真实态群设置：群公告 / 入群审批 / 全员禁言 / 我的备注 / 添加成员。
  // 群改名服务端无路由（PUT /api/groups/{id} 未挂载），UI 禁用并说明，不发假请求。
  const [groupSettings, setGroupSettings] = useState<WinGroupSettings | null>(null);
  const [settingsLoading, setSettingsLoading] = useState(false);
  const [settingsError, setSettingsError] = useState<string | null>(null);
  const [announcementText, setAnnouncementText] = useState("");
  const [announcementBusy, setAnnouncementBusy] = useState(false);
  const [announcementError, setAnnouncementError] = useState<string | null>(null);
  const [remarkText, setRemarkText] = useState("");
  const [remarkBusy, setRemarkBusy] = useState(false);
  const [remarkError, setRemarkError] = useState<string | null>(null);
  const [joinApproval, setJoinApproval] = useState(false);
  const [allMuted, setAllMuted] = useState(false);
  // 群可见性 public/private（relations.group.settings.get 读、settings.set 写）。
  const [visibility, setVisibility] = useState<string>("");
  const [visibilityBusy, setVisibilityBusy] = useState(false);
  const [visibilityError, setVisibilityError] = useState<string | null>(null);
  const [settingBusy, setSettingBusy] = useState(false);
  const [addMemberId, setAddMemberId] = useState("");
  const [addMemberBusy, setAddMemberBusy] = useState(false);
  const [addMemberError, setAddMemberError] = useState<string | null>(null);
  const [addMemberOk, setAddMemberOk] = useState<string | null>(null);
  const [pinBusy, setPinBusy] = useState(false);
  const [muteBusy, setMuteBusy] = useState(false);

  // 打开群设置时聚合读取（群信息 + 公告 + 全员禁言）；失败只在面板内提示，不阻断置顶/免打扰。
  useEffect(() => {
    if (!open || !chatId || conv?.kind !== "group") return;
    let cancelled = false;
    setSettingsLoading(true);
    setSettingsError(null);
    createWinBridgeApi(getWinCoreClient())
      .groupSettingsGet(chatId)
      .then((s) => {
        if (cancelled) return;
        setGroupSettings(s);
        setAnnouncementText(s.announcement?.text ?? "");
        setJoinApproval(Boolean(s.join_approval));
        setAllMuted(Boolean(s.all_muted));
        setVisibility(s.visibility === "public" || s.visibility === "private" ? s.visibility : "");
      })
      .catch((e: unknown) => {
        if (!cancelled) setSettingsError(e instanceof Error ? e.message : String(e));
      })
      .finally(() => {
        if (!cancelled) setSettingsLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [open, chatId, conv?.kind]);

  const onTogglePin = async (value: boolean) => {
    if (!chatId || pinBusy) return;
    setPinBusy(true);
    try {
      // service 乐观更新 + 失败回滚；失败只 toast 真实错误码。
      await svc.conversation.setPinned(chatId, value);
    } catch (e) {
      toast(`置顶操作失败（${serviceErrorCode(e)}）`);
    } finally {
      setPinBusy(false);
    }
  };

  const onToggleMute = async (value: boolean) => {
    if (!chatId || muteBusy) return;
    setMuteBusy(true);
    try {
      await svc.conversation.setMuted(chatId, value);
    } catch (e) {
      toast(`免打扰设置失败（${serviceErrorCode(e)}）`);
    } finally {
      setMuteBusy(false);
    }
  };

  const onToggleGroupSetting = async (key: "join_approval" | "all_muted", value: boolean) => {
    if (!chatId || settingBusy) return;
    const prev = key === "join_approval" ? joinApproval : allMuted;
    if (key === "join_approval") setJoinApproval(value);
    else setAllMuted(value);
    setSettingBusy(true);
    try {
      await createWinBridgeApi(getWinCoreClient()).groupSettingsSet(chatId, { [key]: value });
      toast("群设置已保存");
    } catch (e) {
      // 失败回滚开关到旧值，不假装生效。
      if (key === "join_approval") setJoinApproval(prev);
      else setAllMuted(prev);
      toast(`群设置保存失败（${serviceErrorCode(e)}）`);
    } finally {
      setSettingBusy(false);
    }
  };

  /**
   * 群可见性写：relations.group.settings.set { visibility: "public"|"private" }。
   * 乐观切换 + 失败回滚到旧值；服务端/VALIDATION 错误原样上屏，不假装生效。
   */
  const onToggleVisibility = async (next: "public" | "private") => {
    if (!chatId || visibilityBusy || next === visibility) return;
    const prev = visibility;
    setVisibility(next);
    setVisibilityBusy(true);
    setVisibilityError(null);
    try {
      await createWinBridgeApi(getWinCoreClient()).groupSettingsSet(chatId, { visibility: next });
      toast("群可见性已保存");
    } catch (e) {
      setVisibility(prev);
      setVisibilityError(e instanceof Error ? e.message : String(e));
      toast(`群可见性保存失败（${serviceErrorCode(e)}）`);
    } finally {
      setVisibilityBusy(false);
    }
  };

  const onSaveAnnouncement = async () => {
    if (!chatId || announcementBusy) return;
    const text = announcementText.trim();
    if (!text) {
      setAnnouncementError("群公告内容不能为空");
      return;
    }
    setAnnouncementBusy(true);
    setAnnouncementError(null);
    try {
      await createWinBridgeApi(getWinCoreClient()).groupAnnouncementSet(chatId, text);
      toast("群公告已保存");
    } catch (e) {
      setAnnouncementError(e instanceof Error ? e.message : String(e));
      toast(`群公告保存失败（${serviceErrorCode(e)}）`);
    } finally {
      setAnnouncementBusy(false);
    }
  };

  const onSaveRemark = async () => {
    if (!chatId || remarkBusy) return;
    setRemarkBusy(true);
    setRemarkError(null);
    try {
      await createWinBridgeApi(getWinCoreClient()).groupRemarkSet(chatId, remarkText.trim());
      toast("我的群备注已保存");
    } catch (e) {
      setRemarkError(e instanceof Error ? e.message : String(e));
      toast(`群备注保存失败（${serviceErrorCode(e)}）`);
    } finally {
      setRemarkBusy(false);
    }
  };

  const onAddMember = async () => {
    if (!chatId || addMemberBusy) return;
    const uid = addMemberId.trim();
    if (!uid) {
      setAddMemberError("请输入要添加的用户 ID");
      return;
    }
    setAddMemberBusy(true);
    setAddMemberError(null);
    setAddMemberOk(null);
    try {
      const res = await createWinBridgeApi(getWinCoreClient()).groupMemberAdd(chatId, [uid]);
      setAddMemberOk(`已添加 ${res.added} 名成员`);
      setAddMemberId("");
    } catch (e) {
      setAddMemberError(e instanceof Error ? e.message : String(e));
    } finally {
      setAddMemberBusy(false);
    }
  };

  return (
    <Modal
      open={open}
      onClose={onClose}
      width={620}
      height={548}
      className="wx-setmodal wx-c2-setmodal"
    >
      <button
        type="button"
        className="wx-c2-modal-close wx-iconbtn"
        aria-label="关闭"
        title="关闭"
        onClick={onClose}
      >
        <Icon name="close" size={16} />
      </button>

      <div className="wx-setmodal__body">
        <nav className="wx-setnav" aria-label="设置分组">
          {NAV.map((n) => (
            <button
              key={n.id}
              type="button"
              className="wx-setnav__item"
              aria-selected={nav === n.id}
              onClick={() => setNav(n.id)}
            >
              <Icon name={n.icon} size={17} />
              {n.label}
            </button>
          ))}
        </nav>

        <div className="wx-setpane wx-c2-setpane">
          {demo ? (
            nav === "general" ? (
              <>
                <div className="wx-c2-set-title">界面与显示</div>

                <div className="wx-c2-setrow">
                  <div className="wx-c2-setrow__label">
                    <div className="wx-c2-setrow__name">外观</div>
                  </div>
                  <button
                    type="button"
                    className="wx-c2-select"
                    onClick={() => toast("外观切换（演示态）")}
                  >
                    浅色模式
                    <Icon name="checkCircle" size={15} style={{ color: "var(--wx-brand)" }} />
                  </button>
                </div>

                <div className="wx-c2-setrow">
                  <div className="wx-c2-setrow__label">
                    <div className="wx-c2-setrow__name">字体大小</div>
                  </div>
                  <div className="wx-c2-slider">
                    <input
                      type="range"
                      min={0}
                      max={100}
                      value={fontSize}
                      onChange={(e) => setFontSize(Number(e.target.value))}
                      style={{ "--fill": `${fontSize}%` } as CSSProperties}
                      aria-label="字体大小"
                    />
                    <div className="wx-c2-slider__labels">
                      <span>小</span>
                      <span>标准</span>
                      <span>大</span>
                    </div>
                  </div>
                </div>

                <div className="wx-c2-setrow">
                  <div className="wx-c2-setrow__label">
                    <div className="wx-c2-setrow__name">语言</div>
                  </div>
                  <button
                    type="button"
                    className="wx-c2-select"
                    onClick={() => toast("语言切换（演示态）")}
                  >
                    跟随系统
                    <Icon name="checkCircle" size={15} style={{ color: "var(--wx-brand)" }} />
                  </button>
                </div>

                <div className="wx-c2-setrow">
                  <div className="wx-c2-setrow__label">
                    <div className="wx-c2-setrow__name">将文字翻译为</div>
                    <div className="wx-c2-setrow__desc">
                      在聊天、网页及图片中使用翻译功能时，文字会被翻译为所选语言。
                    </div>
                  </div>
                  <button
                    type="button"
                    className="wx-c2-select"
                    onClick={() => toast("翻译语言（演示态）")}
                  >
                    当前系统使用的语言
                    <Icon name="checkCircle" size={15} style={{ color: "var(--wx-brand)" }} />
                  </button>
                </div>

                <div className="wx-c2-setrow">
                  <div className="wx-c2-setrow__label">
                    <div className="wx-c2-setrow__name">自动翻译聊天中收到的消息</div>
                    <div className="wx-c2-setrow__desc">开启后，所有聊天收到的消息会被自动翻译。</div>
                  </div>
                  <Switch checked={autoTranslate} onChange={setAutoTranslate} label="自动翻译聊天消息" />
                </div>

                <div className="wx-c2-set-title wx-c2-set-title--gap">功能</div>

                <div className="wx-c2-setrow">
                  <div className="wx-c2-setrow__label">
                    <div className="wx-c2-setrow__name">以只读的方式打开聊天中的文件</div>
                    <div className="wx-c2-setrow__desc">开启后，可保护聊天中的文件不被修改。</div>
                  </div>
                  <Switch checked={readonlyFiles} onChange={setReadonlyFiles} label="只读打开聊天文件" />
                </div>

                <div className="wx-c2-setrow">
                  <div className="wx-c2-setrow__label">
                    <div className="wx-c2-setrow__name">显示网络搜索历史</div>
                  </div>
                  <Switch checked={searchHistory} onChange={setSearchHistory} label="显示网络搜索历史" />
                </div>
              </>
            ) : (
              <div className="wx-c2-set-placeholder">
                「{NAV.find((n) => n.id === nav)?.label}」由其它设置组实现（演示态）
              </div>
            )
          ) : nav === "general" ? (
            <>
              <div className="wx-c2-set-title">会话设置</div>

              <div className="wx-c2-setrow">
                <div className="wx-c2-setrow__label">
                  <div className="wx-c2-setrow__name">置顶聊天</div>
                  <div className="wx-c2-setrow__desc">
                    置顶后该会话固定在列表顶部（messaging.conversation.pin）。
                  </div>
                </div>
                <Switch
                  checked={Boolean(conv?.pinned)}
                  onChange={(v) => void onTogglePin(v)}
                  label="置顶聊天"
                  disabled={!chatId || pinBusy}
                />
              </div>

              <div className="wx-c2-setrow">
                <div className="wx-c2-setrow__label">
                  <div className="wx-c2-setrow__name">消息免打扰</div>
                  <div className="wx-c2-setrow__desc">
                    开启后该会话消息不提醒（messaging.conversation.mute）。
                  </div>
                </div>
                <Switch
                  checked={Boolean(conv?.muted)}
                  onChange={(v) => void onToggleMute(v)}
                  label="消息免打扰"
                  disabled={!chatId || muteBusy}
                />
              </div>

              {conv?.kind === "group" && (
                <>
                  <div className="wx-c2-set-title wx-c2-set-title--gap">群资料与成员</div>

                  {/* 群名：服务端无改名路由（PUT /api/groups/{id} 未挂载），禁用 + 原因，不发假请求 */}
                  <div className="wx-c2-setrow">
                    <div className="wx-c2-setrow__label">
                      <div className="wx-c2-setrow__name">群聊名称</div>
                      <div className="wx-c2-setrow__desc">
                        {"服务端未提供群改名接口（PUT /api/groups/{id} 未挂载），当前版本不可修改群名称。"}
                      </div>
                    </div>
                    <input
                      className="wx-c2-set-input"
                      value={conv?.title ?? ""}
                      aria-label="群聊名称"
                      disabled
                      title="服务端未提供群改名接口，当前版本不可修改"
                      style={{
                        width: 220,
                        height: 30,
                        padding: "0 10px",
                        borderRadius: 6,
                        border: "1px solid var(--wx-border-strong)",
                        background: "var(--wx-bg-input-plain)",
                        color: "var(--wx-text-primary)",
                        fontSize: 13,
                      }}
                    />
                  </div>

                  {/* 群可见性：relations.group.settings.get/set 的 visibility 字段（public/private）。
                      读不到时不臆造默认值；writable.visibility=false 时禁用，不发假请求。 */}
                  <div className="wx-c2-setrow">
                    <div className="wx-c2-setrow__label">
                      <div className="wx-c2-setrow__name">群可见性</div>
                      <div className="wx-c2-setrow__desc">
                        public / private 由服务端 set_group_visibility 定义；切换经 relations.group.settings.set。
                      </div>
                    </div>
                    <div
                      role="group"
                      aria-label="群可见性"
                      style={{ display: "flex", gap: 8, alignItems: "center" }}
                    >
                      {(["public", "private"] as const).map((v) => {
                        const label = v === "public" ? "公开" : "私密";
                        const active = visibility === v;
                        const disabled =
                          !chatId || visibilityBusy || !groupSettings?.writable?.visibility;
                        return (
                          <button
                            key={v}
                            type="button"
                            className="wx-c2-select"
                            aria-pressed={active}
                            aria-label={`群可见性 ${label}`}
                            disabled={disabled}
                            title={
                              groupSettings?.writable?.visibility === false
                                ? "当前账号无权修改群可见性（writable.visibility=false）"
                                : undefined
                            }
                            onClick={() => void onToggleVisibility(v)}
                            style={
                              active
                                ? { borderColor: "var(--wx-brand)", color: "var(--wx-brand)", fontWeight: 600 }
                                : undefined
                            }
                          >
                            {label}
                          </button>
                        );
                      })}
                      {visibilityBusy ? <span className="wx-tiny">保存中…</span> : null}
                    </div>
                  </div>
                  {visibilityError ? (
                    <div className="wx-c2-inline-error wx-c2-inline-error--block" role="alert">
                      <span>群可见性保存失败：{visibilityError}</span>
                    </div>
                  ) : null}

                  {/* 群公告：relations.group.announcement.get/set（管理员权限由服务端鉴权） */}
                  <div
                    className="wx-c2-setrow"
                    style={{ flexDirection: "column", alignItems: "stretch", gap: 8 }}
                  >
                    <div className="wx-c2-setrow__label">
                      <div className="wx-c2-setrow__name">群公告</div>
                      <div className="wx-c2-setrow__desc">
                        管理员可编辑（relations.group.announcement.set）；无公告时显示为空。
                      </div>
                    </div>
                    <textarea
                      className="wx-c2-set-input"
                      value={announcementText}
                      aria-label="群公告"
                      placeholder="输入群公告内容"
                      disabled={!chatId || announcementBusy}
                      onChange={(e) => setAnnouncementText(e.target.value)}
                      style={{
                        width: "100%",
                        minHeight: 64,
                        padding: "8px 10px",
                        borderRadius: 6,
                        border: "1px solid var(--wx-border-strong)",
                        background: "var(--wx-bg-input-plain)",
                        color: "var(--wx-text-primary)",
                        fontSize: 13,
                        resize: "vertical",
                      }}
                    />
                    <div style={{ display: "flex", gap: 8, alignItems: "center" }}>
                      <button
                        type="button"
                        className="wx-c2-select"
                        disabled={!chatId || announcementBusy || !announcementText.trim()}
                        onClick={() => void onSaveAnnouncement()}
                      >
                        {announcementBusy ? "保存中…" : "保存公告"}
                      </button>
                      {announcementError ? (
                        <span className="wx-c2-inline-error" role="alert">
                          {announcementError}
                        </span>
                      ) : null}
                    </div>
                  </div>

                  {/* 入群审批 / 全员禁言：relations.group.settings.set 真实字段 */}
                  <div className="wx-c2-setrow">
                    <div className="wx-c2-setrow__label">
                      <div className="wx-c2-setrow__name">入群审批</div>
                      <div className="wx-c2-setrow__desc">
                        开启后新成员加入需管理员审批（approval）。
                      </div>
                    </div>
                    <Switch
                      checked={joinApproval}
                      onChange={(v) => void onToggleGroupSetting("join_approval", v)}
                      label="入群审批"
                      disabled={!chatId || settingBusy || !groupSettings?.writable?.join_approval}
                    />
                  </div>
                  <div className="wx-c2-setrow">
                    <div className="wx-c2-setrow__label">
                      <div className="wx-c2-setrow__name">全员禁言</div>
                      <div className="wx-c2-setrow__desc">
                        开启后仅管理员可发言（mute-all）。
                      </div>
                    </div>
                    <Switch
                      checked={allMuted}
                      onChange={(v) => void onToggleGroupSetting("all_muted", v)}
                      label="全员禁言"
                      disabled={!chatId || settingBusy || !groupSettings?.writable?.all_muted}
                    />
                  </div>

                  {/* 我的群备注：relations.group.remark.set（空串=清空） */}
                  <div className="wx-c2-setrow">
                    <div className="wx-c2-setrow__label">
                      <div className="wx-c2-setrow__name">我的群备注</div>
                      <div className="wx-c2-setrow__desc">仅自己可见；留空保存即清空。</div>
                    </div>
                    <div style={{ display: "flex", gap: 8, alignItems: "center" }}>
                      <input
                        className="wx-c2-set-input"
                        value={remarkText}
                        aria-label="我的群备注"
                        placeholder="本群中我的备注"
                        disabled={!chatId || remarkBusy}
                        onChange={(e) => setRemarkText(e.target.value)}
                        style={{
                          width: 200,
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
                        disabled={!chatId || remarkBusy}
                        onClick={() => void onSaveRemark()}
                      >
                        {remarkBusy ? "保存中…" : "保存备注"}
                      </button>
                    </div>
                  </div>
                  {remarkError ? (
                    <div className="wx-c2-inline-error wx-c2-inline-error--block" role="alert">
                      <span>群备注保存失败：{remarkError}</span>
                    </div>
                  ) : null}

                  {/* 添加成员：最小可用输入（用户 ID），完整选择器待通讯录选择器接入 */}
                  <div className="wx-c2-setrow">
                    <div className="wx-c2-setrow__label">
                      <div className="wx-c2-setrow__name">添加成员</div>
                      <div className="wx-c2-setrow__desc">
                        输入用户 ID 拉人入群（relations.group.member.add）；完整选择器待通讯录选择器接入。
                      </div>
                    </div>
                    <div style={{ display: "flex", gap: 8, alignItems: "center" }}>
                      <input
                        className="wx-c2-set-input"
                        value={addMemberId}
                        aria-label="添加成员用户 ID"
                        placeholder="用户 ID"
                        disabled={!chatId || addMemberBusy}
                        onChange={(e) => setAddMemberId(e.target.value)}
                        onKeyDown={(e) => {
                          if (e.key === "Enter") void onAddMember();
                        }}
                        style={{
                          width: 180,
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
                        disabled={!chatId || addMemberBusy || !addMemberId.trim()}
                        onClick={() => void onAddMember()}
                      >
                        {addMemberBusy ? "添加中…" : "添加"}
                      </button>
                    </div>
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

                  {/* 群二维码：服务端无来源，禁用 + 原因（桥 action 为 NOT_IMPLEMENTED） */}
                  <div className="wx-c2-setrow">
                    <div className="wx-c2-setrow__label">
                      <div className="wx-c2-setrow__name">群二维码</div>
                      <div className="wx-c2-setrow__desc">
                        服务端暂无群二维码/载荷接口（仅有管理员邀请 token 接口），当前版本不可用。
                      </div>
                    </div>
                    <button
                      type="button"
                      className="wx-c2-select"
                      disabled
                      title="服务端未提供群二维码接口，桥返回 NOT_IMPLEMENTED"
                    >
                      二维码不可用
                    </button>
                  </div>

                  {/* 群成员面板入口 */}
                  <div className="wx-c2-setrow">
                    <div className="wx-c2-setrow__label">
                      <div className="wx-c2-setrow__name">群成员</div>
                      <div className="wx-c2-setrow__desc">
                        成员列表由聊天页右侧成员面板展示（relations.group.members）。
                      </div>
                    </div>
                    <button
                      type="button"
                      className="wx-c2-select"
                      disabled={!onOpenMembers}
                      title={onOpenMembers ? "查看群成员" : DISABLED_TITLE}
                      onClick={onOpenMembers}
                    >
                      查看群成员
                    </button>
                  </div>

                  {settingsLoading ? (
                    <div className="wx-c2-setrow">
                      <div className="wx-c2-setrow__label">
                        <div className="wx-c2-setrow__desc">正在加载群设置…</div>
                      </div>
                    </div>
                  ) : null}
                  {settingsError ? (
                    <div className="wx-c2-inline-error wx-c2-inline-error--block" role="alert">
                      <span>群设置读取失败：{settingsError}</span>
                    </div>
                  ) : null}
                </>
              )}

              <div className="wx-c2-set-title wx-c2-set-title--gap">外观与偏好（未实现）</div>
              <div className="wx-c2-setrow" role="note">
                <div className="wx-c2-setrow__label">
                  <div className="wx-c2-setrow__name">外观与偏好</div>
                  <div className="wx-c2-setrow__desc">{UNIMPLEMENTED_NOTE}</div>
                </div>
              </div>

              <div className="wx-c2-setrow">
                <div className="wx-c2-setrow__label">
                  <div className="wx-c2-setrow__name">外观</div>
                </div>
                <button
                  type="button"
                  className="wx-c2-select"
                  disabled
                  aria-label="外观，当前版本未接入"
                  title={DISABLED_TITLE}
                >
                  浅色模式
                  <Icon name="checkCircle" size={15} style={{ color: "var(--wx-brand)" }} />
                </button>
              </div>

              <div className="wx-c2-setrow">
                <div className="wx-c2-setrow__label">
                  <div className="wx-c2-setrow__name">字体大小</div>
                </div>
                <div className="wx-c2-slider">
                  <input
                    type="range"
                    min={0}
                    max={100}
                    value={fontSize}
                    disabled
                    aria-label="字体大小"
                    title={DISABLED_TITLE}
                    style={{ "--fill": `${fontSize}%` } as CSSProperties}
                  />
                  <div className="wx-c2-slider__labels">
                    <span>小</span>
                    <span>标准</span>
                    <span>大</span>
                  </div>
                </div>
              </div>

              <div className="wx-c2-setrow">
                <div className="wx-c2-setrow__label">
                  <div className="wx-c2-setrow__name">语言</div>
                </div>
                <button
                  type="button"
                  className="wx-c2-select"
                  disabled
                  aria-label="语言，当前版本未接入"
                  title={DISABLED_TITLE}
                >
                  跟随系统
                  <Icon name="checkCircle" size={15} style={{ color: "var(--wx-brand)" }} />
                </button>
              </div>

              <div className="wx-c2-setrow">
                <div className="wx-c2-setrow__label">
                  <div className="wx-c2-setrow__name">将文字翻译为</div>
                </div>
                <button
                  type="button"
                  className="wx-c2-select"
                  disabled
                  aria-label="翻译语言，当前版本未接入"
                  title={DISABLED_TITLE}
                >
                  当前系统使用的语言
                  <Icon name="checkCircle" size={15} style={{ color: "var(--wx-brand)" }} />
                </button>
              </div>

              <div className="wx-c2-setrow">
                <div className="wx-c2-setrow__label">
                  <div className="wx-c2-setrow__name">自动翻译聊天中收到的消息</div>
                </div>
                <Switch
                  checked={autoTranslate}
                  onChange={setAutoTranslate}
                  label="自动翻译聊天消息"
                  disabled
                />
              </div>

              <div className="wx-c2-setrow">
                <div className="wx-c2-setrow__label">
                  <div className="wx-c2-setrow__name">以只读的方式打开聊天中的文件</div>
                </div>
                <Switch
                  checked={readonlyFiles}
                  onChange={setReadonlyFiles}
                  label="只读打开聊天文件"
                  disabled
                />
              </div>

              <div className="wx-c2-setrow">
                <div className="wx-c2-setrow__label">
                  <div className="wx-c2-setrow__name">显示网络搜索历史</div>
                </div>
                <Switch
                  checked={searchHistory}
                  onChange={setSearchHistory}
                  label="显示网络搜索历史"
                  disabled
                />
              </div>
            </>
          ) : (
            <div className="wx-c2-set-placeholder">
              「{NAV.find((n) => n.id === nav)?.label}」当前版本未接入（未实现）
            </div>
          )}
        </div>
      </div>
    </Modal>
  );
}
