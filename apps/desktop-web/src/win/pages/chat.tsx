import { useState } from "react";
import { Icon } from "../icons";
import { Avatar, Btn, IconButton, Modal, useToast } from "../ui";
import { MESSAGES, SELF_MSGS, type Msg } from "../data";
import { go } from "../router";

/** Seed page: chat empty state + single chat. Pattern for every other page group. */

function Watermark() {
  return (
    <div className="wx-chat__empty">
      <svg width="120" height="100" viewBox="0 0 120 100" className="wx-chat__watermark" aria-hidden="true">
        <ellipse cx="52" cy="50" rx="30" ry="25" fill="none" stroke="currentColor" strokeWidth="4" />
        <ellipse cx="72" cy="58" rx="30" ry="25" fill="none" stroke="currentColor" strokeWidth="4" />
      </svg>
    </div>
  );
}

function Composer({ onSend }: { onSend: (text: string) => void }) {
  const [text, setText] = useState("");
  const toast = useToast();
  const canSend = text.trim().length > 0;
  return (
    <div className="wx-composer">
      <div className="wx-composer__box">
        <textarea
          className="wx-textarea"
          placeholder=""
          value={text}
          onChange={(e) => setText(e.target.value)}
          aria-label="输入消息"
          onKeyDown={(e) => {
            if (e.key === "Enter" && !e.shiftKey) {
              e.preventDefault();
              if (canSend) {
                onSend(text.trim());
                setText("");
              }
            }
          }}
        />
      </div>
      <div className="wx-composer__tools">
        <IconButton icon="emoji" label="表情" />
        <IconButton icon="folder" label="发送文件" onClick={() => go("/preview")} />
        <IconButton icon="scissors" label="截图" />
        <IconButton icon="mic" label="语音" />
        <div style={{ flex: 1 }} />
        <IconButton icon="mic" label="按住说话" />
        <Btn variant="primary" disabled={!canSend} onClick={() => { if (canSend) { onSend(text.trim()); setText(""); } }}>
          发送
        </Btn>
      </div>
      <div style={{ display: "flex", alignItems: "center", gap: 6, color: "var(--wx-text-tertiary)", fontSize: 11 }}>
        <span>Enter 发送，Shift + Enter 换行</span>
      </div>
      <span className="wx-hidden" aria-hidden="true" onClick={() => toast("")} />
    </div>
  );
}

export function ChatContent({ chatId, panel }: { chatId?: string; panel?: string }) {
  const [extra, setExtra] = useState<Msg[]>([]);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const toast = useToast();

  if (!chatId) {
    return (
      <div className="wx-chat">
        <div className="wx-content" style={{ flex: 1 }}>
          <div className="wx-header">
            <span className="wx-header__title" style={{ opacity: 0 }}>WxLike</span>
          </div>
          <Watermark />
        </div>
      </div>
    );
  }

  const isGroup = chatId === "c7" || chatId === "c3";
  const msgs = chatId === "c4" || chatId === "c1" ? SELF_MSGS : MESSAGES;
  const title =
    chatId === "c1" ? "ClawBot AI" : chatId === "c4" ? "Bear" : chatId === "c7" ? "妙手（CatPaw）用户交流群11（157）" : "WxLike 会话";

  return (
    <div className="wx-chat">
      <div className="wx-header">
        <span className="wx-header__title">{title}</span>
        {isGroup && <Icon name="qr" size={15} />}
        <div className="wx-header__spacer" />
        <div className="wx-header__actions">
          <IconButton icon="chat" label="聊天信息" />
          <IconButton icon="phoneCall" label="语音通话" />
          <IconButton icon="more" label="更多" onClick={() => setSettingsOpen(true)} />
        </div>
      </div>

      {isGroup && (
        <div
          className="wx-announce"
          style={{
            display: "flex",
            alignItems: "center",
            gap: 6,
            padding: "8px 16px",
            fontSize: 12,
            color: "var(--wx-text-secondary)",
            borderBottom: "1px solid var(--wx-border-divider)",
          }}
        >
          <Icon name="mute" size={14} />
          <span style={{ color: "var(--wx-text-link)" }}>CatPaw 用户交流群公告</span>
          <Icon name="chevronRight" size={13} />
        </div>
      )}

      <div className="wx-chat__scroll">
        {[...msgs, ...extra].map((m) =>
          m.system ? (
            <div key={m.id} className="wx-msg__sys">
              {m.text}
            </div>
          ) : (
            <div key={m.id} className={"wx-msg" + (m.self ? " wx-msg--self" : "")}>
              <Avatar name={m.who ?? "?"} size={36} radius={4} />
              <div style={{ maxWidth: "62%" }}>
                {isGroup && !m.self && <div className="wx-msg__name">{m.who}</div>}
                <div className="wx-msg__bubble">{m.text}</div>
              </div>
            </div>
          ),
        )}
      </div>

      <Composer
        onSend={(text) => {
          setExtra((xs) => [...xs, { id: `x${xs.length}`, who: "Bear", text, self: true }]);
          toast("已发送（本地演示态）");
        }}
      />

      <Modal open={settingsOpen} onClose={() => setSettingsOpen(false)} title="聊天信息" width={420}>
        <div style={{ padding: 16, fontSize: 13, color: "var(--wx-text-secondary)" }}>
          聊天信息面板由「聊天与群聊」组实现：群成员、群公告、备注、群二维码。
        </div>
      </Modal>
      {panel === "members" && <div />}
    </div>
  );
}
