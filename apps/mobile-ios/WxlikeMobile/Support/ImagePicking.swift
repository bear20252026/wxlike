import SwiftUI
import PhotosUI
import UIKit
import UniformTypeIdentifiers

// MARK: - 图片选择（PhotosPicker / PHPicker）
//
// 选中后只回传真实字节 Data + mime + 文件名；ChatViewModel 对字节算 SHA-256
// 并走 media.upload.* 链路。不生成占位图、不伪造 media_id。

public struct PickedImage: Identifiable, Sendable {
    public let id = UUID()
    public let data: Data
    public let mime: String
    public let fileName: String

    public init(data: Data, mime: String, fileName: String) {
        self.data = data
        self.mime = mime
        self.fileName = fileName
    }
}

/// SwiftUI 原生 PhotosPicker（iOS 16+）。
@MainActor
public struct PhotosPickerButton: View {
    @Binding public var picked: PickedImage?
    public var label: String
    @State private var item: PhotosPickerItem?

    public init(picked: Binding<PickedImage?>, label: String = "选择图片") {
        self._picked = picked
        self.label = label
    }

    public var body: some View {
        PhotosPicker(selection: $item, matching: .images, photoLibrary: .shared()) {
            Label(label, systemImage: "photo.on.rectangle")
        }
        .onChange(of: item) { newItem in
            Task { await load(newItem) }
        }
    }

    private func load(_ item: PhotosPickerItem?) async {
        guard let item else { return }
        do {
            if let data = try await item.loadTransferable(type: Data.self) {
                let mime = item.supportedContentTypes.first?.preferredMIMEType ?? "image/jpeg"
                let ext = UTType(mime)?.preferredFilenameExtension ?? "jpg"
                picked = PickedImage(data: data, mime: mime, fileName: "image.\(ext)")
            }
        } catch {
            // 选择/读取失败不伪造图片；错误由调用方通过 picked 为 nil + 日志/提示处理。
            NSLog("[ImagePicking] 读取选中图片失败：\(error)")
        }
    }
}

/// PHPickerViewController 包装（与 PhotosPicker 二选一，供需要旧 API 或
/// 自定义配置时使用）。回调同样只给真实字节。
public struct PHPickerImagePicker: UIViewControllerRepresentable {
    @Binding public var picked: PickedImage?

    public init(picked: Binding<PickedImage?>) {
        self._picked = picked
    }

    public func makeUIViewController(context: Context) -> PHPickerViewController {
        var configuration = PHPickerConfiguration(photoLibrary: .shared())
        configuration.filter = .images
        configuration.selectionLimit = 1
        let picker = PHPickerViewController(configuration: configuration)
        picker.delegate = context.coordinator
        return picker
    }

    public func updateUIViewController(_ uiViewController: PHPickerViewController, context: Context) {}

    public func makeCoordinator() -> Coordinator { Coordinator(parent: self) }

    public final class Coordinator: NSObject, PHPickerViewControllerDelegate {
        private let parent: PHPickerImagePicker

        init(parent: PHPickerImagePicker) {
            self.parent = parent
        }

        public func picker(_ picker: PHPickerViewController, didFinishPicking results: [PHPickerResult]) {
            picker.dismiss(animated: true)
            guard let result = results.first else { return }
            let provider = result.itemProvider
            guard provider.canLoadObject(ofClass: UIImage.self) else { return }
            provider.loadObject(ofClass: UIImage.self) { object, _ in
                guard let image = object as? UIImage,
                      let data = image.jpegData(compressionQuality: 0.9) else { return }
                DispatchQueue.main.async {
                    self.parent.picked = PickedImage(data: data, mime: "image/jpeg", fileName: "image.jpg")
                }
            }
        }
    }
}
