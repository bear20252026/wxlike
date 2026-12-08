import { useEffect, useState } from "react";
import { Icon } from "../../icons";
import { Btn, IconButton, useToast } from "../../ui";
import { isMac } from "../../platform";
import { hostOpenFiles } from "../../macos/host";
import { showMacToast } from "../../macos/toast";
import {
  addAttachments,
  clearAttachments,
  getAttachments,
  removeAttachment,
  subscribeAttachments,
  type MacAttachment,
} from "../../macos/dnd";

/** Boxed message composer: emoji / folder / scissors / mic + voice + send.
 *  Send stays disabled until there is non-whitespace text. */
export function Composer({ onSend }: { onSend: (text: string) => void }) {
  const [text, setText] = useState("");
  const [attachments, setAttachments] = useState<MacAttachment[]>([]);
  const toast = useToast();
  const canSend = text.trim().length > 0;

  useEffect(() => subscribeAttachments(() => setAttachments(getAttachments())), []);

  const send = () => {
    if (!canSend) return;
    onSend(text.trim());
    setText("");
    if (isMac) clearAttachments();
  };

  const pickFiles = async () => {
    if (!isMac) {
      toast("选择文件（演示态）");
      return;
    }
    const paths = await hostOpenFiles();
    if (paths === null) {
      showMacToast("仅在桌面端可用");
      return;
    }
    if (paths.length) addAttachments(paths);
  };

  return (
    <div className="wx-c2-composer">
      <div className="wx-c2-composer__box">
        {isMac && attachments.length > 0 && (
          <div className="wx-mac-attach-bar" aria-label="附件列表">
            {attachments.map((a) => (
              <span key={a.id} className="wx-mac-attach-chip">
                <Icon name="file" size={13} />
                <span className="wx-mac-attach-chip__name" title={a.path ?? a.name}>
                  {a.name}
                </span>
                <button
                  type="button"
                  className="wx-mac-attach-chip__x"
                  aria-label={`移除附件 ${a.name}`}
                  title="移除附件"
                  onClick={() => removeAttachment(a.id)}
                >
                  <Icon name="close" size={11} />
                </button>
              </span>
            ))}
          </div>
        )}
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
          <IconButton icon="folder" label="发送文件" onClick={() => void pickFiles()} />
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
