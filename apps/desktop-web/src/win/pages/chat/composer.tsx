import { useEffect, useRef, useState } from "react";
import { Icon } from "../../icons";
import { Btn, IconButton, useToast } from "../../ui";
import { isMac } from "../../platform";
import { hostOpenFiles } from "../../macos/host";
import { showMacToast } from "../../macos/toast";
import {
  addAttachments,
  getAttachments,
  removeAttachment,
  subscribeAttachments,
  type MacAttachment,
} from "../../macos/dnd";
import { isDemoMode } from "../../demo";
import { useDesktopAppService } from "../../service";
import { useChatConvId } from "./use-chat-route";
import { describeError, uploadAttachment, type UploadProgress } from "./media-api";
import { buildSendBody, sendKindBlockedReason } from "./message-kind";

/* ========================================================================== */
/* 演示态：保留 Wave 1 基线 DOM/class（含 macOS 附件条）。                      */
/* 唯一行为修正：演示态点发送给出明确提示，绝不假装“已发送”。                    */
/* ========================================================================== */

function DemoComposer(_props: { onSend: (text: string) => void }) {
  const [text, setText] = useState("");
  const [attachments, setAttachments] = useState<MacAttachment[]>([]);
  const toast = useToast();
  const canSend = text.trim().length > 0;

  useEffect(() => subscribeAttachments(() => setAttachments(getAttachments())), []);

  const send = () => {
    if (!canSend) return;
    // 演示态没有真实会话/服务端：明确提示，不调用 onSend、不伪造成功。
    toast("演示态不可发送");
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

/* ========================================================================== */
/* 真实态：message.send 乐观 PENDING→SENT/FAILED；附件先上传再 send。          */
/* 失败只反映快照（FAILED 气泡 + 重试），不在 catch 里标成功、不 toast 已发送。  */
/* ========================================================================== */

interface UploadItem {
  id: string;
  name: string;
  size: number;
  progress: number;
  status: "uploading" | "done" | "error";
  error?: string;
}

function RealComposer() {
  const convId = useChatConvId();
  const svc = useDesktopAppService();
  const toast = useToast();
  const [text, setText] = useState("");
  const [sending, setSending] = useState(false);
  const [uploads, setUploads] = useState<UploadItem[]>([]);
  const fileInputRef = useRef<HTMLInputElement>(null);

  const canSend = text.trim().length > 0;

  const sendText = async () => {
    if (!convId) {
      toast("请先选择一个会话");
      return;
    }
    if (!canSend || sending) return;
    setSending(true);
    try {
      // 发送前按服务端 SendBody 契约校验（kind/text）；service 先追加 PENDING，
      // 成功替换 SENT，失败落 FAILED 并抛错。
      const body = buildSendBody({ kind: "text", text: text.trim() });
      await svc.message.send(convId, body);
      setText("");
      // 发送成功后清除该会话草稿（messaging.draft.clear）；清草稿失败不影响已发送消息，
      // 只提示，避免把“消息已发出”误报成失败。
      try {
        await svc.conversation.clearDraft(convId);
      } catch (draftError) {
        toast(`草稿清除失败：${describeError(draftError)}`);
      }
    } catch (e) {
      // 失败已由 service 落 FAILED（气泡红色重试）；这里只提示，绝不清空/假装成功。
      toast(`发送失败：${describeError(e)}`);
    } finally {
      setSending(false);
    }
  };

  const patchUpload = (id: string, patch: Partial<UploadItem>) => {
    setUploads((list) => list.map((u) => (u.id === id ? { ...u, ...patch } : u)));
  };

  const handleFiles = async (files: FileList | null) => {
    if (!files || files.length === 0) return;
    if (!convId) {
      toast("请先选择一个会话");
      return;
    }
    const picked = Array.from(files);
    for (const file of picked) {
      const isImage = file.type.startsWith("image/");
      // 服务端 msg.send 当前仅支持 text/image：非图片文件（kind=file）在发送前
      // 明确禁用并说明缺失层，**不先上传再发一个必被 400 的 kind**，也不伪装成功。
      if (!isImage) {
        toast(sendKindBlockedReason("file") ?? "文件消息暂不支持");
        continue;
      }
      const id = `up-${Date.now()}-${Math.random().toString(36).slice(2)}`;
      setUploads((list) => [
        ...list,
        { id, name: file.name, size: file.size, progress: 0, status: "uploading" },
      ]);
      try {
        // 先上传拿 media_id；上传失败时不调用 send，消息不会落 PENDING。
        const media = await uploadAttachment(file, (p: UploadProgress) => {
          patchUpload(id, { progress: p.total > 0 ? p.loaded / p.total : 0 });
        });
        // 发送前校验 image body（kind/media_id），并保留 name/size/mime 供乐观气泡渲染。
        const body = buildSendBody({ kind: "image", media_id: media.media_id });
        await svc.message.send(convId, {
          ...body,
          name: media.name,
          size: media.size,
          mime: media.mime,
        });
        patchUpload(id, { status: "done", progress: 1 });
      } catch (e) {
        patchUpload(id, { status: "error", error: describeError(e) });
        toast(`图片发送失败：${describeError(e)}`);
      }
    }
  };

  return (
    <div className="wx-c2-composer">
      <div className="wx-c2-composer__box">
        {uploads.length > 0 && (
          <div className="wx-c2-upload-bar" aria-label="附件上传进度">
            {uploads.map((u) => (
              <span key={u.id} className={"wx-c2-upload-chip" + (u.status === "error" ? " is-error" : "")}>
                <Icon name="file" size={13} />
                <span className="wx-c2-upload-chip__name" title={u.name}>
                  {u.name}
                </span>
                {u.status === "uploading" && (
                  <span className="wx-c2-upload-chip__pct">{Math.round(u.progress * 100)}%</span>
                )}
                {u.status === "done" && <span className="wx-c2-upload-chip__ok">已发送</span>}
                {u.status === "error" && (
                  <span className="wx-c2-upload-chip__err" title={u.error}>
                    上传失败
                  </span>
                )}
                <button
                  type="button"
                  className="wx-c2-upload-chip__x"
                  aria-label={`移除附件 ${u.name}`}
                  title="移除"
                  onClick={() => setUploads((list) => list.filter((x) => x.id !== u.id))}
                >
                  <Icon name="close" size={11} />
                </button>
              </span>
            ))}
          </div>
        )}

        <textarea
          className="wx-textarea"
          placeholder={convId ? "" : "请先选择一个会话"}
          aria-label="输入消息"
          value={text}
          onChange={(e) => setText(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Enter" && !e.shiftKey) {
              e.preventDefault();
              void sendText();
            }
          }}
        />
        <div className="wx-c2-composer__tools">
          <IconButton icon="emoji" label="表情" onClick={() => toast("表情面板（暂未接入）")} />
          <IconButton
            icon="folder"
            label="发送图片"
            title="发送图片（文件消息 kind=file 服务端暂未支持）"
            onClick={() => fileInputRef.current?.click()}
          />
          <input
            ref={fileInputRef}
            type="file"
            multiple
            hidden
            accept="image/*"
            onChange={(e) => {
              void handleFiles(e.target.files);
              e.target.value = "";
            }}
          />
          <span className="wx-c2-composer__scissors">
            <IconButton icon="scissors" label="截图" onClick={() => toast("截图（暂未接入）")} />
            <IconButton
              icon="chevronDown"
              label="截图选项"
              size={12}
              onClick={() => toast("截图选项（暂未接入）")}
            />
          </span>
          <IconButton
            icon="mic"
            label="语音消息（暂未支持）"
            title={sendKindBlockedReason("voice") ?? "语音消息暂未支持"}
            onClick={() => toast(sendKindBlockedReason("voice") ?? "语音消息暂未支持")}
          />
          <div className="wx-c2-composer__right">
            <button
              type="button"
              className="wx-c2-voice"
              aria-label="按住说话（暂未支持）"
              title={sendKindBlockedReason("voice") ?? "语音消息暂未支持"}
              aria-disabled="true"
              onClick={() => toast(sendKindBlockedReason("voice") ?? "语音消息暂未支持")}
            >
              <Icon name="hand" size={17} />
            </button>
            <Btn variant="primary" disabled={!canSend || sending || !convId} onClick={() => void sendText()}>
              {sending ? "发送中…" : "发送"}
            </Btn>
          </div>
        </div>
      </div>
    </div>
  );
}

/** Boxed message composer: emoji / folder / scissors / mic + voice + send. */
export function Composer({ onSend }: { onSend: (text: string) => void }) {
  if (isDemoMode()) {
    return <DemoComposer onSend={onSend} />;
  }
  return <RealComposer />;
}
