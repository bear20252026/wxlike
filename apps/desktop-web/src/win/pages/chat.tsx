import { useEffect, useState } from "react";
import { Icon } from "../icons";
import { IconButton, useToast } from "../ui";
import { GROUP_INFO, MESSAGES, SELF_MSGS, type Msg } from "../data";
import { go, useRoute } from "../router";
import { useBreakpoint } from "../theme";
import { isDemoMode } from "../demo";
import { getSecretClient, useConversation } from "../service";
import { useConversationDraftLifecycle } from "../shell/conversation-draft";
import { Composer } from "./chat/composer";
import { MembersPanel } from "./chat/members";
import { GroupSettingsModal } from "./chat/group-settings";
import { SecretChatModal } from "./chat/secret-chat-modal";
import { CallPanelModal } from "./chat/call-panel-modal";
import { HistoryModal } from "./chat/history-modal";
import { ImagePreviewLayer } from "./chat/image-preview";
import { MessageList, Watermark } from "./chat/messages";
import "./chat/chat.css";

/** Seeded group message fixture: reference 07 shows an image message first and
 *  the group stream also carries a self (green) bubble for the three-type requirement. */
const GROUP_MSGS: Msg[] = [
  { id: "g-img", who: "哈吉咪面", text: "__IMG__" },
  ...MESSAGES,
  { id: "g-self", who: "Bear", text: "收到，我这边同步一下进度。", self: true },
];

/* 演示态基线专用 fixture 元数据：仅在 isDemoMode() 为真时参与渲染。
 * 真实态（非 demo）的群判定与标题一律来自 useConversation() 的服务端会话对象，
 * 绝不读取这两个演示常量（见 ChatContent 内 demo 分支）。 */
const DEMO_FIXTURE_GROUP_IDS = new Set(["c7", "c3"]);

function demoFixtureTitle(chatId: string): string {
  if (chatId === "c7") return GROUP_INFO.name;
  if (chatId === "c1") return "ClawBot AI";
  if (chatId === "c4") return "Bear";
  return "WxLike 会话";
}

/**
 * Chat & group-chat page group (Windows v5).
 * Props contract preserved for src/win/main.tsx: ChatContent({ chatId, panel }).
 * Additional overlay states are read from the hash route:
 *   ?modal=group-settings  ?preview=1
 */
export function ChatContent({ chatId, panel }: { chatId?: string; panel?: string }) {
  const route = useRoute();
  const { bp } = useBreakpoint();
  const toast = useToast();
  const [extra, setExtra] = useState<Msg[]>([]);
  const [localSettings, setLocalSettings] = useState(false);
  const [secretOpen, setSecretOpen] = useState(false);
  const [secretEnabled, setSecretEnabled] = useState(false);
  const [callOpen, setCallOpen] = useState(false);
  const [historyOpen, setHistoryOpen] = useState(false);
  const demo = isDemoMode();
  // 真实态会话对象：标题与群判定的唯一来源；演示态不读它（保留 fixture 基线）。
  const convState = useConversation();
  const secretConv = chatId ? convState.items.find((row) => row.conv_id === chatId) : undefined;
  const canSecret = !demo && Boolean(chatId) && Boolean(secretConv) && secretConv?.kind !== "group";

  // 进入单聊时读取秘密会话真实状态（服务端优先，离线回退本地最近确认值）。
  useEffect(() => {
    let cancelled = false;
    if (!canSecret || !chatId) {
      setSecretEnabled(false);
      return;
    }
    getSecretClient()
      .status(chatId)
      .then((s) => {
        if (!cancelled) setSecretEnabled(s.enabled);
      })
      .catch(() => {
        if (!cancelled) setSecretEnabled(false);
      });
    return () => {
      cancelled = true;
    };
  }, [canSecret, chatId]);

  // 草稿生命周期：进入会话 getDraft，离开/切会话 saveDraft（失败 toast 且不清空输入）。
  useConversationDraftLifecycle(chatId);

  const modalParam = route.params.get("modal");
  const previewOpen = route.params.get("preview") === "1";
  const settingsOpen = modalParam === "group-settings" || localSettings;
  const membersOpen = panel === "members" || modalParam === "group-settings";

  /* ---------------- empty state (05 dark wide / 22 light narrow) ---------------- */
  if (!chatId) {
    if (bp === "wide") {
      if (isDemoMode()) {
        return (
          <div className="wx-chat wx-content wx-c2-root">
            <Watermark />
          </div>
        );
      }
      // 真实态：未选会话的显式空态（未登录 / 没有会话的区分在左侧列表空态）。
      return (
        <div className="wx-chat wx-content wx-c2-root">
          <div className="wx-content__empty">
            <div style={{ textAlign: "center", color: "var(--wx-text-tertiary)" }}>
              <Icon name="chat" size={48} strokeWidth={1.2} />
              <div style={{ marginTop: 8, fontSize: 13 }}>选择一个会话开始聊天</div>
            </div>
          </div>
        </div>
      );
    }
    // Medium / compact / mini: keep a persistent composer shell so the input bar
    // stays available; compact/mini are hidden by the shell pane switch (.wx-content).
    return (
      <div className="wx-chat wx-content wx-c2-root">
        <div className="wx-c2-main">
          <div className="wx-header">
            {/* 真实态未选会话时标题用中性“会话”，不泄漏演示态 ClawBot AI 夹具。 */}
            <span className="wx-header__title">{demo ? "ClawBot AI" : "会话"}</span>
            {demo && <span className="wx-c2-header__ai">AI</span>}
            <div className="wx-header__spacer" />
            <div className="wx-header__actions">
              {demo ? (
                <IconButton icon="gear" label="聊天设置" onClick={() => toast("聊天设置（演示态）")} />
              ) : (
                // 无选中会话：真实态没有可打开的群/会话设置，禁用并明示，不弹演示态 toast。
                <IconButton
                  icon="gear"
                  label="聊天设置"
                  disabled
                  title="当前版本未接入：请先选择一个会话"
                />
              )}
            </div>
          </div>
          <div className="wx-chat__scroll" />
          <Composer
            onSend={() => toast(isDemoMode() ? "请先选择一个会话（演示态）" : "请先选择一个会话")}
          />
        </div>
      </div>
    );
  }

  // 真实态：conv 来自服务端会话列表（useConversation），kind === "group" 即群聊；
  // 取不到会话时标题回退中性“会话”，绝不静默回退 fixture。演示态保留 Wave 1 基线查表。
  const conv = convState.items.find((row) => row.conv_id === chatId);
  const isGroup = demo ? DEMO_FIXTURE_GROUP_IDS.has(chatId) : conv?.kind === "group";
  const title = demo ? demoFixtureTitle(chatId) : conv?.title || "会话";
  // baseMsgs 仅演示态构造；真实态 MessageList 完全走 service（分页/发送/重试）。
  const baseMsgs = demo ? (isGroup ? GROUP_MSGS : SELF_MSGS).concat(extra) : undefined;

  const toggleMembers = () => {
    if (membersOpen) go(`/chats/${chatId}`);
    else go(`/chats/${chatId}`, { panel: "members" });
  };

  const closeSettings = () => {
    if (modalParam === "group-settings") go(`/chats/${chatId}`);
    else setLocalSettings(false);
  };

  // 群设置弹窗内“查看群成员”：关闭弹窗并打开右侧真实成员面板（relations.group.members）。
  const openMembersFromSettings = () => {
    setLocalSettings(false);
    go(`/chats/${chatId}`, { panel: "members" });
  };

  const closePreview = () => go(`/chats/${chatId}`);

  return (
    <div className={"wx-chat wx-content wx-c2-root" + (membersOpen ? " wx-c2-root--panel" : "")}>
      <div className="wx-c2-main">
        <div className="wx-header">
          <span className="wx-header__title">{title}</span>
          {!demo && secretEnabled && (
            <span
              title="秘密聊天已启用（端到端加密文本）"
              style={{
                display: "inline-flex",
                alignItems: "center",
                gap: 3,
                fontSize: 11,
                color: "var(--wx-brand)",
                border: "1px solid var(--wx-border-divider)",
                borderRadius: 4,
                padding: "1px 5px",
              }}
            >
              <Icon name="lock" size={11} /> 秘密
            </span>
          )}
          {isGroup && <Icon name="qr" size={15} className="wx-c2-header-qr" />}
          {demo && !isGroup && chatId === "c1" && <span className="wx-c2-header__ai">AI</span>}
          <div className="wx-header__spacer" />
          <div className="wx-header__actions">
            {isGroup ? (
              <>
                <IconButton
                  icon="chat"
                  label="聊天信息"
                  onClick={toggleMembers}
                />
                {!demo && (
                  <IconButton icon="search" label="聊天记录" title="搜索聊天记录 / 本地历史" onClick={() => setHistoryOpen(true)} />
                )}
                {/* 语音/视频通话：真实态打开房间控制面板（call.* 桥 +
                    LiveKit 凭证签发）；演示态保留原 toast 行为。 */}
                <IconButton
                  icon="phoneCall"
                  label="语音通话"
                  title={demo ? "语音通话" : "语音 / 视频通话"}
                  onClick={() => {
                    if (demo) toast("语音通话（演示态）");
                    else setCallOpen(true);
                  }}
                />
                {/* 群设置入口：演示态保留“更多”基线；真实态显式命名“聊天设置”，
                    打开真实 GroupSettingsModal（置顶/免打扰/群名称/群成员接真桥）。 */}
                {demo ? (
                  <IconButton icon="more" label="更多" onClick={() => setLocalSettings(true)} />
                ) : (
                  <IconButton icon="gear" label="聊天设置" onClick={() => setLocalSettings(true)} />
                )}
              </>
            ) : (
              <>
                {!demo && (
                  <IconButton
                    icon="search"
                    label="聊天记录"
                    title="搜索聊天记录 / 本地历史"
                    onClick={() => setHistoryOpen(true)}
                  />
                )}
                {!demo && (
                  <IconButton
                    icon="videoCall"
                    label="音视频通话"
                    title="语音 / 视频通话"
                    onClick={() => setCallOpen(true)}
                  />
                )}
                {!demo && (
                  <IconButton
                    icon="lock"
                    label="秘密聊天"
                    active={secretEnabled}
                    title={secretEnabled ? "秘密聊天（已启用）" : "秘密聊天"}
                    onClick={() => setSecretOpen(true)}
                  />
                )}
                <IconButton
                  icon="gear"
                  label="聊天设置"
                  onClick={() => {
                    // 真实态打开会话设置弹窗（置顶/免打扰走真实 service）；演示态保留 toast。
                    if (demo) toast("聊天设置（演示态）");
                    else setLocalSettings(true);
                  }}
                />
              </>
            )}
          </div>
        </div>

        {/* 群公告条仅演示态保留 fixture 文案；真实态桥无公告字段，直接隐藏，不伪造空公告。 */}
        {demo && isGroup && (
          <button
            type="button"
            className="wx-c2-announce"
            onClick={() => toast("群公告（演示态）")}
          >
            <Icon name="mute" size={14} style={{ color: "var(--wx-warning)" }} />
            <span className="wx-c2-announce__text">{GROUP_INFO.announcement}</span>
            <Icon name="chevronRight" size={13} />
          </button>
        )}

        <MessageList msgs={baseMsgs} isGroup={isGroup} />

        <Composer
          onSend={(text) => {
            setExtra((xs) => [
              ...xs,
              { id: `x${xs.length}`, who: "Bear", text, self: true },
            ]);
            toast("已发送（本地演示态）");
          }}
        />
      </div>

      {/* 真实态仅群聊可开成员面板（单聊即便手改 URL 也不触发 relations.group.members）；
          演示态保持原有 membersOpen 行为不变。 */}
      {membersOpen && (demo || isGroup) && (
        <MembersPanel onClose={() => go(`/chats/${chatId}`)} />
      )}

      <GroupSettingsModal
        open={settingsOpen}
        onClose={closeSettings}
        chatId={chatId}
        onOpenMembers={openMembersFromSettings}
      />
      {canSecret && (
        <SecretChatModal
          open={secretOpen}
          onClose={() => setSecretOpen(false)}
          chatId={chatId}
          enabled={secretEnabled}
          onChanged={setSecretEnabled}
        />
      )}
      {chatId && (
        <CallPanelModal
          open={callOpen}
          onClose={() => setCallOpen(false)}
          chatId={chatId}
        />
      )}
      {!demo && chatId && (
        <HistoryModal
          open={historyOpen}
          onClose={() => setHistoryOpen(false)}
          chatId={chatId}
        />
      )}
      <ImagePreviewLayer open={previewOpen} onClose={closePreview} />
    </div>
  );
}
