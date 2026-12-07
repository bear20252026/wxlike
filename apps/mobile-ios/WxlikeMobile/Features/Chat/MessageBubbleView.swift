import SwiftUI

/// 单条消息气泡：文本 / 图片；我方消息显示发送状态与失败重试。
struct MessageBubbleView: View {
    let message: ChatViewModel.Message
    let vm: ChatViewModel

    var body: some View {
        HStack(alignment: .bottom, spacing: 8) {
            if message.mine { Spacer(minLength: 40) }
            VStack(alignment: message.mine ? .trailing : .leading, spacing: 4) {
                if !message.mine {
                    Text(message.sender)
                        .font(.caption2)
                        .foregroundStyle(.secondary)
                }
                bubble
                statusRow
            }
            if !message.mine { Spacer(minLength: 40) }
        }
    }

    @ViewBuilder private var bubble: some View {
        if message.kind == "image" && !message.mediaId.isEmpty {
            ImageMessageView(mediaId: message.mediaId, vm: vm)
        } else {
            Text(message.text)
                .font(.subheadline)
                .padding(.horizontal, 12)
                .padding(.vertical, 8)
                .background(message.mine ? Color.accentColor : Color(.systemGray5),
                            in: RoundedRectangle(cornerRadius: 14))
                .foregroundStyle(message.mine ? .white : .primary)
        }
    }

    @ViewBuilder private var statusRow: some View {
        if message.mine {
            switch message.state {
            case .sending:
                HStack(spacing: 4) {
                    ProgressView().controlSize(.mini)
                    Text("发送中…").font(.caption2).foregroundStyle(.secondary)
                }
            case .sent:
                Label("已发送", systemImage: "checkmark")
                    .font(.caption2).foregroundStyle(.secondary)
            case .failed(let reason):
                HStack(spacing: 6) {
                    Label("失败", systemImage: "exclamationmark.circle")
                        .font(.caption2).foregroundStyle(.red)
                    if let taskId = message.taskId {
                        Button("重试") { Task { await vm.retry(taskId: taskId) } }
                            .font(.caption2)
                    }
                    Text(reason).font(.caption2).foregroundStyle(.red).lineLimit(2)
                }
            }
        }
    }
}
