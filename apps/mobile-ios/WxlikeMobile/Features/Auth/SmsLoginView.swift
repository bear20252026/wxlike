import SwiftUI

/// 短信验证码登录。501 SMS_CHANNEL_NOT_CONFIGURED 时展示服务端原文与改用二维码的提示。
struct SmsLoginView: View {
    @ObservedObject var vm: AuthViewModel

    var body: some View {
        Form {
            Section("手机号") {
                TextField("如 13800138000", text: $vm.phone)
                    .keyboardType(.phonePad)
                    .textContentType(.telephoneNumber)
                    .autocorrectionDisabled()
                HStack {
                    Button(vm.smsChallenge == nil ? "获取验证码" : "重新发送") {
                        Task { await vm.sendSmsCode() }
                    }
                    .disabled(vm.smsBusy || !vm.resendRemaining.isZero)
                    if vm.resendRemaining > 0 {
                        Text("\(vm.resendRemaining)s").foregroundStyle(.secondary)
                    }
                }
            }

            if let challenge = vm.smsChallenge {
                Section("验证码（发送至 \(challenge.maskedPhone)）") {
                    TextField("6 位验证码", text: $vm.code)
                        .keyboardType(.numberPad)
                        .textContentType(.oneTimeCode)
                    Button("登录") { Task { await vm.verifySms() } }
                        .disabled(vm.smsBusy)
                    if challenge.delivery == "unavailable" || challenge.delivery == "rate_limited" {
                        Text("短信通道状态：\(challenge.delivery)（服务端未实际下发时请改用二维码登录）")
                            .font(.footnote).foregroundStyle(.orange)
                    }
                }
            }

            if vm.smsBusy {
                HStack { ProgressView(); Text("请稍候…") }.font(.footnote)
            }

            if let error = vm.smsError {
                Section {
                    VStack(alignment: .leading, spacing: 6) {
                        Label("登录失败", systemImage: "xmark.octagon")
                            .font(.subheadline.weight(.semibold))
                        Text(error).font(.footnote)
                        if vm.smsChannelUnconfigured {
                            Text("服务端短信通道未配置（501 SMS_CHANNEL_NOT_CONFIGURED）。请改用「二维码登录」，或联系管理员开通短信通道。")
                                .font(.footnote)
                                .foregroundStyle(.orange)
                        }
                    }
                }
            }
        }
    }
}
