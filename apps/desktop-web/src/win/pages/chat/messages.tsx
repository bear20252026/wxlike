import { Avatar } from "../../ui";
import type { Msg } from "../../data";

/** Message stream: other / self (green bubble) / centered system gray text. */
export function MessageList({ msgs, isGroup }: { msgs: Msg[]; isGroup: boolean }) {
  return (
    <div className="wx-chat__scroll">
      {msgs.map((m) =>
        m.system ? (
          <div key={m.id} className="wx-msg__sys">
            {m.text}
          </div>
        ) : (
          <div
            key={m.id}
            className={
              "wx-msg" +
              (m.self ? " wx-msg--self" : "") +
              (isGroup && !m.self ? " wx-c2-msg--other" : "")
            }
          >
            <Avatar name={m.who ?? "?"} size={36} radius={4} />
            <div className="wx-c2-msg__body">
              {isGroup && !m.self && <div className="wx-msg__name">{m.who}</div>}
              <div className="wx-msg__bubble">
                {m.text === "__IMG__" ? (
                  <span className="wx-c2-imgph" role="img" aria-label="图片消息占位" />
                ) : (
                  m.text
                )}
              </div>
            </div>
          </div>
        ),
      )}
    </div>
  );
}

/** Faint double-bubble watermark for the wide empty chat state (reference 05). */
export function Watermark() {
  return (
    <div className="wx-c2-watermark" aria-hidden="true">
      <svg width="150" height="120" viewBox="0 0 150 120" fill="none">
        <path
          d="M58 14C33.7 14 14 31.3 14 52.6c0 11.6 6.3 22 16.2 29.1L25 96l15.6-7.9c5.5 1.5 11.4 2.3 17.4 2.3 24.3 0 44-17.3 44-38.7S82.3 14 58 14Z"
          fill="currentColor"
        />
        <circle cx="44" cy="47" r="5" style={{ fill: "var(--wx-bg-content)" }} />
        <circle cx="72" cy="47" r="5" style={{ fill: "var(--wx-bg-content)" }} />
        <path
          d="M136 74.5c0-18.6-18-33.7-40.2-33.7S55.6 55.9 55.6 74.5 73.6 108 95.8 108c5 0 9.8-.7 14.2-2l13.4 6.8-4.6-12.6c10.3-6.3 17.2-15.8 17.2-25.7Z"
          fill="currentColor"
        />
        <circle cx="82" cy="71" r="4.2" style={{ fill: "var(--wx-bg-content)" }} />
        <circle cx="108" cy="71" r="4.2" style={{ fill: "var(--wx-bg-content)" }} />
      </svg>
    </div>
  );
}
