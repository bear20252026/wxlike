import SwiftUI
import UIKit
import CoreImage.CIFilterBuiltins

/// 二维码登录（发起端）：create -> bind -> poll -> exchange。
/// 二维码内容优先使用服务端返回的 bindEndpoint；若为空则不臆造扫码载荷，
/// 仅展示 qrId/secret 与“以服务端 bind_endpoint 为准”的说明。
struct QrLoginView: View {
    @ObservedObject var vm: AuthViewModel

    var body: some View {
        ScrollView {
            VStack(spacing: 16) {
                if let ticket = vm.qrTicket {
                    QRCodeImage(text: ticket.bindEndpoint.isEmpty ? ticket.qrId : ticket.bindEndpoint)
                        .frame(width: 220, height: 220)
                        .padding()
                        .background(Color.white)
                        .clipShape(RoundedRectangle(cornerRadius: 12))

                    Text(qrStateText(vm.qrState))
                        .font(.subheadline)
                        .foregroundStyle(stateColor(vm.qrState))

                    if !ticket.bindEndpoint.isEmpty {
                        Text("扫码内容：\(ticket.bindEndpoint)")
                            .font(.caption2).foregroundStyle(.secondary)
                            .multilineTextAlignment(.center)
                    } else {
                        Text("服务端未返回可编码的 bindEndpoint；下方为 qrId 原文，实际扫码载荷以服务端契约为准。")
                            .font(.caption2).foregroundStyle(.orange)
                            .multilineTextAlignment(.center)
                    }

                    HStack(spacing: 12) {
                        Button("重新生成") { Task { await vm.startQrLogin() } }
                        Button("取消", role: .cancel) { vm.cancelQrLogin() }
                    }
                } else {
                    Image(systemName: "qrcode")
                        .font(.system(size: 72))
                        .foregroundStyle(.secondary)
                    Text("点击下方按钮生成登录二维码")
                        .font(.footnote).foregroundStyle(.secondary)
                    Button("生成二维码") { Task { await vm.startQrLogin() } }
                        .buttonStyle(.borderedProminent)
                        .disabled(vm.qrBusy)
                }

                if vm.qrBusy { ProgressView("正在与服务端交互…") }

                if let error = vm.qrError {
                    Label(error, systemImage: "exclamationmark.triangle")
                        .font(.footnote)
                        .foregroundStyle(.red)
                        .multilineTextAlignment(.leading)
                        .padding(.horizontal)
                }
            }
            .padding()
        }
    }

    private func qrStateText(_ state: String) -> String {
        switch state.lowercased() {
        case "creating": return "正在创建二维码…"
        case "waiting", "pending": return "等待扫码确认…"
        case "scanned": return "已扫码，请在手机上确认"
        case "approved": return "已确认，正在完成登录…"
        case "rejected": return "已被拒绝"
        case "expired": return "二维码已过期"
        case "failed": return "生成失败"
        default: return state.isEmpty ? "—" : "状态：\(state)（以服务端为准）"
        }
    }

    private func stateColor(_ state: String) -> Color {
        switch state.lowercased() {
        case "approved": return .green
        case "rejected", "expired", "failed": return .red
        case "scanned": return .blue
        default: return .secondary
        }
    }
}

/// 用 CoreImage 把真实字符串编码为二维码图片（无第三方依赖）。
struct QRCodeImage: View {
    let text: String

    var body: some View {
        if let image = Self.generate(text) {
            Image(uiImage: image)
                .interpolation(.none)
                .resizable()
                .scaledToFit()
        } else {
            RoundedRectangle(cornerRadius: 8)
                .fill(Color(.systemGray5))
                .overlay(Text("无法编码").font(.caption))
        }
    }

    static func generate(_ string: String) -> UIImage? {
        guard !string.isEmpty else { return nil }
        let context = CIContext()
        let filter = CIFilter.qrCodeGenerator()
        filter.message = Data(string.utf8)
        filter.correctionLevel = "M"
        guard let output = filter.outputImage else { return nil }
        let transform = CGAffineTransform(scaleX: 10, y: 10)
        let scaled = output.transformed(by: transform)
        guard let cgImage = context.createCGImage(scaled, from: scaled.extent) else { return nil }
        return UIImage(cgImage: cgImage)
    }
}
