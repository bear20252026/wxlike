import { useState } from "react";
import { MessageCircle } from "lucide-react";
import type { Conversation } from "../../shell/models";
import { useAppState } from "../../shell/store";
import { navigate } from "../../shell/router";
import { EmptyState } from "../../shell/ui";
import { ConversationList } from "./conversation-list";
import { ChatView } from "./chat-view";

export function ChatsPage({ convId }: { convId?: string }) {
  const state = useAppState();
  const conv = convId ? state.conversations.find((row) => row.conv_id === convId) ?? null : null;
  // 本地历史搜索命中的跳转目标；切会话后由 ChatView 消费并清除。
  const [jump, setJump] = useState<{ convId: string; seq: number } | null>(null);

  const select = (next: Conversation) => navigate({ id: "chat", convId: next.conv_id });

  const handleJump = (targetConvId: string, seq: number) => {
    if (targetConvId !== convId) navigate({ id: "chat", convId: targetConvId });
    setJump({ convId: targetConvId, seq });
  };

  return (
    <div className="flex min-h-0 flex-1">
      <ConversationList activeConvId={conv?.conv_id} onSelect={select} onJump={handleJump} />
      {conv ? (
        <ChatView
          key={conv.conv_id}
          conv={conv}
          jumpSeq={jump?.convId === conv.conv_id ? jump.seq : null}
          onJumpConsumed={() => setJump(null)}
        />
      ) : (
        <section className="flex min-h-0 min-w-0 flex-1 items-center justify-center bg-[var(--surface)]">
          <EmptyState
            icon={<MessageCircle size={20} />}
            title={convId ? "会话不存在或已失效" : "选择一个会话"}
            description={
              convId
                ? "核心返回的会话列表里没有这个 ID；可能是已退群、已归档或权限已变更。"
                : "消息、草稿、未读与发送状态都由 Rust 核心投影；界面不会先伪造一份本地真相。"
            }
          />
        </section>
      )}
    </div>
  );
}
