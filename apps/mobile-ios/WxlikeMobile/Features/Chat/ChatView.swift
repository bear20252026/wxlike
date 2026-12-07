import SwiftUI

/// 聊天页：历史分页、文本、图片、发送状态/重试、上传进度。
struct ChatView: View {
    let client: WxlikeClientGateway
    let conv: String
    let title: String

    @StateObject private var vm: ChatViewModel
    @State private var draft: String = ""
    @State private var pickedImage: PickedImage?
    @State private var scrollToBottom = false

    init(client: WxlikeClientGateway, conv: String, title: String) {
        self.client = client
        self.conv = conv
        self.title = title
        _vm = StateObject(wrappedValue: ChatViewModel(client: client, conv: conv, title: title))
    }

    var body: some View {
        VStack(spacing: 0) {
            if vm.isLoadingHistory && vm.messages.isEmpty {
                ProgressView("加载历史…")
            } else if let error = vm.historyError, vm.messages.isEmpty {
                ErrorRetryView(message: error) { Task { await vm.loadInitial() } }
            } else {
                messageList
            }

            if let progress = vm.uploadProgress {
                VStack(spacing: 4) {
                    ProgressView(value: progress)
                    if let status = vm.uploadStatusText {
                        Text(status).font(.caption2).foregroundStyle(.secondary)
                    }
                }
                .padding(.horizontal)
                .padding(.top, 6)
            }

            if let sendError = vm.sendError {
                Text(sendError)
                    .font(.caption)
                    .foregroundStyle(.red)
                    .padding(.horizontal)
                    .padding(.top, 4)
            }

            inputBar
        }
        .navigationTitle(title.isEmpty ? conv : title)
        .navigationBarTitleDisplayMode(.inline)
        .task { await vm.loadInitial() }
        .onChange(of: pickedImage) { image in
            guard let image else { return }
            Task {
                await vm.sendImage(image)
                pickedImage = nil
            }
        }
        .onChange(of: vm.messages.count) { _ in scrollToBottom = true }
    }

    private var messageList: some View {
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(spacing: 10) {
                    if vm.hasMore {
                        Button("加载更早消息") { Task { await vm.loadOlder() } }
                            .font(.footnote)
                            .disabled(vm.isLoadingMore)
                    }
                    ForEach(vm.messages) { message in
                        MessageBubbleView(message: message, vm: vm)
                            .id(message.id)
                    }
                    Color.clear.frame(height: 1).id("bottom")
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 10)
            }
            .onChange(of: scrollToBottom) { should in
                guard should else { return }
                withAnimation { proxy.scrollTo("bottom", anchor: .bottom) }
                scrollToBottom = false
            }
        }
    }

    private var inputBar: some View {
        HStack(spacing: 8) {
            PhotosPickerButton(picked: $pickedImage, label: "图片")
                .disabled(vm.isSending)

            TextField("输入消息", text: $draft, axis: .vertical)
                .lineLimit(1...4)
                .textFieldStyle(.roundedBorder)

            Button {
                let text = draft
                draft = ""
                Task { await vm.sendText(text) }
            } label: {
                Image(systemName: "paperplane.fill")
            }
            .disabled(draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || vm.isSending)
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 8)
        .background(.bar)
    }
}
