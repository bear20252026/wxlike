import SwiftUI
import UIKit

/// 图片消息：只通过 mediaBlobGet 拉取真实字节渲染；加载中/失败均有明确状态，不使用占位假图。
struct ImageMessageView: View {
    let mediaId: String
    let vm: ChatViewModel

    @State private var image: UIImage?
    @State private var failed = false

    var body: some View {
        Group {
            if let image {
                Image(uiImage: image)
                    .resizable()
                    .scaledToFit()
                    .frame(maxWidth: 220, maxHeight: 260)
                    .clipShape(RoundedRectangle(cornerRadius: 12))
            } else if failed {
                VStack(spacing: 6) {
                    Image(systemName: "photo.badge.exclamationmark")
                    Text("图片加载失败").font(.caption2)
                }
                .frame(width: 180, height: 140)
                .background(Color(.systemGray6), in: RoundedRectangle(cornerRadius: 12))
                .foregroundStyle(.secondary)
            } else {
                ProgressView()
                    .frame(width: 180, height: 140)
            }
        }
        .task(id: mediaId) {
            guard image == nil else { return }
            if let data = await vm.loadMedia(mediaId: mediaId), let ui = UIImage(data: data) {
                image = ui
            } else {
                failed = true
            }
        }
    }
}
