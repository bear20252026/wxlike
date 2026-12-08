import { useState } from "react";
import { Icon } from "../icons";
import { IconButton, useToast } from "../ui";
import { GROUP_INFO, MESSAGES, SELF_MSGS, type Msg } from "../data";
import { go, useRoute } from "../router";
import { useBreakpoint } from "../theme";
import { isDemoMode } from "../demo";
import { useConversationDraftLifecycle } from "../shell/conversation-draft";
import { Composer } from "./chat/composer";
import { MembersPanel } from "./chat/members";
import { GroupSettingsModal } from "./chat/group-settings";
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

const GROUP_IDS = new Set(["c7", "c3"]);

function chatTitle(chatId: string): string {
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
            <span className="wx-header__title">ClawBot AI</span>
            <span className="wx-c2-header__ai">AI</span>
            <div className="wx-header__spacer" />
            <div className="wx-header__actions">
              <IconButton icon="gear" label="聊天设置" onClick={() => toast("聊天设置（演示态）")} />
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

  const isGroup = GROUP_IDS.has(chatId);
  const title = chatTitle(chatId);
  const baseMsgs = (isGroup ? GROUP_MSGS : SELF_MSGS).concat(extra);

  const toggleMembers = () => {
    if (membersOpen) go(`/chats/${chatId}`);
    else go(`/chats/${chatId}`, { panel: "members" });
  };

  const closeSettings = () => {
    if (modalParam === "group-settings") go(`/chats/${chatId}`);
    else setLocalSettings(false);
  };

  const closePreview = () => go(`/chats/${chatId}`);

  return (
    <div className={"wx-chat wx-content wx-c2-root" + (membersOpen ? " wx-c2-root--panel" : "")}>
      <div className="wx-c2-main">
        <div className="wx-header">
          <span className="wx-header__title">{title}</span>
          {isGroup && <Icon name="qr" size={15} className="wx-c2-header-qr" />}
          {!isGroup && chatId === "c1" && <span className="wx-c2-header__ai">AI</span>}
          <div className="wx-header__spacer" />
          <div className="wx-header__actions">
            {isGroup ? (
              <>
                <IconButton
                  icon="chat"
                  label="聊天信息"
                  onClick={toggleMembers}
                />
                <IconButton
                  icon="phoneCall"
                  label="语音通话"
                  onClick={() => toast("语音通话（演示态）")}
                />
                <IconButton icon="more" label="更多" onClick={() => setLocalSettings(true)} />
              </>
            ) : (
              <IconButton
                icon="gear"
                label="聊天设置"
                onClick={() => toast("聊天设置（演示态）")}
              />
            )}
          </div>
        </div>

        {isGroup && (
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

      {membersOpen && <MembersPanel onClose={() => go(`/chats/${chatId}`)} />}

      <GroupSettingsModal open={settingsOpen} onClose={closeSettings} />
      <ImagePreviewLayer open={previewOpen} onClose={closePreview} />
    </div>
  );
}
