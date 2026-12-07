import SwiftUI

/// 登录容器：短信验证码 / 二维码登录两个 Tab。
struct AuthView: View {
    let client: WxlikeClientGateway
    @StateObject private var vm: AuthViewModel

    init(client: WxlikeClientGateway, onSignedIn: @escaping () -> Void) {
        self.client = client
        _vm = StateObject(wrappedValue: AuthViewModel(client: client, onSignedIn: onSignedIn))
    }

    var body: some View {
        NavigationStack {
            VStack(spacing: 0) {
                Picker("登录方式", selection: $vm.mode) {
                    ForEach(AuthViewModel.Mode.allCases, id: \.self) { mode in
                        Text(mode.rawValue).tag(mode)
                    }
                }
                .pickerStyle(.segmented)
                .padding()

                switch vm.mode {
                case .sms:
                    SmsLoginView(vm: vm)
                case .qr:
                    QrLoginView(vm: vm)
                }
            }
            .navigationTitle("登录 Wxlike")
        }
    }
}
