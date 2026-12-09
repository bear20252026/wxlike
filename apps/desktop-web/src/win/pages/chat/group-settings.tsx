import { useEffect, useState, type CSSProperties } from "react";
import { Icon } from "../../icons";
import { Modal, Switch, useToast } from "../../ui";
import { isDemoMode } from "../../demo";
import {
  getWinCoreClient,
  stableIdempotencyKey,
  useConversation,
  useDesktopAppService,
  type Conversation,
} from "../../service";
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
  "当前版本未接入（未实现）：外观、字体、语言、翻译与文件偏好等写操作尚未接入群设置，对应控件已禁用；置顶、免打扰、群名称与群成员已接真实桥。";

const DISABLED_TITLE = "当前版本未接入";

/** Group settings modal (reference 21): left nav + grouped rows, switches, selects.
 *  win.css turns .wx-setmodal into full-screen at <=759px and .wx-modal at <=559px.
 *
 *  双模式纪律：
 *  - 演示态（?demo=1）：保留 Wave 1 纯本地 state + demo toast 基线，行为不变；
 *  - 真实态：只接 win/service 已暴露或桥已核实存在的 action
 *    （conversation.setPinned / setMuted、relations.group.settings.set、
 *    relations.group.members 经聊天页成员面板）；桥没有的写操作一律 disabled +
 *    “当前版本未接入”，绝不本地假装生效。 */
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

  // 真实态：群名称编辑（relations.group.settings.set 桥已实现，
  // 见 ui/src-tauri/src/core_bridge/relations.inc act_relations_group_settings_set，
  // 参数 { group_id, name }，fixture core 同样实现）。
  const [renameName, setRenameName] = useState("");
  const [renameBusy, setRenameBusy] = useState(false);
  const [renameError, setRenameError] = useState<string | null>(null);
  const [pinBusy, setPinBusy] = useState(false);
  const [muteBusy, setMuteBusy] = useState(false);

  useEffect(() => {
    if (open) {
      setRenameName(conv?.title ?? "");
      setRenameError(null);
    }
  }, [open, conv?.title]);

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

  const onSaveGroupName = async () => {
    const name = renameName.trim();
    if (!chatId || !conv || renameBusy) return;
    if (!name) {
      setRenameError("群名称不能为空");
      return;
    }
    if (name === conv.title) return;
    setRenameBusy(true);
    setRenameError(null);
    try {
      // 群改名未被 win/service 域门面包装，按 members.tsx 先例直接走 typed core client；
      // 幂等键由本层按逻辑操作生成，重试复用。
      const client = getWinCoreClient();
      await client.call<{ group_id: string; name: string }>(
        "relations.group.settings.set",
        { group_id: chatId, name },
        { idempotencyKey: stableIdempotencyKey("relations.group.settings.set", chatId, name) },
      );
      toast("群名称已更新");
      // 刷新会话列表投影，让聊天页头部标题同步。
      void svc.conversation.list().catch(() => {
        /* 列表刷新失败不影响改名已成功的事实；下次进入会话会重新拉取。 */
      });
    } catch (e) {
      const message = e instanceof Error ? e.message : String(e);
      setRenameError(message);
      toast(`群名称修改失败：${message}`);
    } finally {
      setRenameBusy(false);
    }
  };

  const renameUnchanged = !renameName.trim() || (conv != null && renameName.trim() === conv.title);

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
                  <div className="wx-c2-setrow">
                    <div className="wx-c2-setrow__label">
                      <div className="wx-c2-setrow__name">群聊名称</div>
                      <div className="wx-c2-setrow__desc">
                        经 relations.group.settings.set 写真实群资料。
                      </div>
                    </div>
                    <div style={{ display: "flex", gap: 8, alignItems: "center" }}>
                      <input
                        className="wx-c2-set-input"
                        value={renameName}
                        aria-label="群聊名称"
                        disabled={!chatId || renameBusy}
                        onChange={(e) => setRenameName(e.target.value)}
                        onKeyDown={(e) => {
                          if (e.key === "Enter") void onSaveGroupName();
                        }}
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
                      <button
                        type="button"
                        className="wx-c2-select"
                        disabled={!chatId || renameBusy || renameUnchanged}
                        onClick={() => void onSaveGroupName()}
                      >
                        {renameBusy ? "保存中…" : "保存"}
                      </button>
                    </div>
                  </div>
                  {renameError && (
                    <div className="wx-c2-inline-error wx-c2-inline-error--block" role="alert">
                      <span>群名称保存失败：{renameError}</span>
                    </div>
                  )}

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
