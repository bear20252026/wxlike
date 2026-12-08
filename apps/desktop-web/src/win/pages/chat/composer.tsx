import { useState } from "react";
import { Icon } from "../../icons";
import { Btn, IconButton, useToast } from "../../ui";

/** Boxed message composer: emoji / folder / scissors / mic + voice + send.
 *  Send stays disabled until there is non-whitespace text. */
export function Composer({ onSend }: { onSend: (text: string) => void }) {
  const [text, setText] = useState("");
  const toast = useToast();
  const canSend = text.trim().length > 0;

  const send = () => {
    if (!canSend) return;
    onSend(text.trim());
    setText("");
  };

  return (
    <div className="wx-c2-composer">
      <div className="wx-c2-composer__box">
        <textarea
          className="wx-textarea"
          placeholder=""
          aria-label="输入消息"
          value={text}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && !e.shiftKey) {
              e.preventDefault();
              send();
            }
          }}
        />
        <div className="wx-c2-composer__tools">
          <IconButton icon="emoji" label="表情" onClick={() => toast("表情面板（演示态）")} />
          <IconButton icon="folder" label="发送文件" onClick={() => toast("选择文件（演示态）")} />
          <span className="wx-c2-composer__scissors">
            <IconButton icon="scissors" label="截图" onClick={() => toast("截图（演示态）")} />
            <IconButton
              icon="chevronDown"
              label="截图选项"
              size={12}
              onClick={() => toast("截图选项（演示态）")}
            />
          </span>
          <IconButton icon="mic" label="语音输入" onClick={() => toast("语音输入（演示态）")} />
          <div className="wx-c2-composer__right">
            <button
              type="button"
              className="wx-c2-voice"
              aria-label="按住说话"
              title="按住说话"
              onClick={() => toast("按住说话（演示态）")}
            >
              <Icon name="hand" size={17} />
            </button>
            <Btn variant="primary" disabled={!canSend} onClick={send}>
              发送
            </Btn>
          </div>
        </div>
      </div>
    </div>
  );
}
