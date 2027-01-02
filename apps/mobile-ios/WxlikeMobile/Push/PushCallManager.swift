import Foundation
import SwiftUI
import UIKit
import UserNotifications
import PushKit
import CallKit
import AVFoundation

/// APNs + PushKit VoIP + CallKit 的系统接线。
///
/// 边界（诚实说明）：
/// * APNs token 注册为 `ios`，PushKit VoIP token 注册为 `ios_voip`，均经 Rust
///   `registerPushToken` 写 `POST /api/devices`。
/// * 收到 VoIP 推送时按 CallKit 要求立即 `reportNewIncomingCall`，否则 iOS 会终止应用。
/// * 来电 UI 可接听/挂断；真正的 LiveKit 媒体加入由 App 后续在 `onAnswerCall` 闭包中完成。
///   未设置 `onAnswerCall` 时接听动作明确 `fail()`（不假装已接通），挂断正常 `fulfill()`。
final class PushCallManager: NSObject, ObservableObject, PKPushRegistryDelegate, CXProviderDelegate {
    static let shared = PushCallManager()

    @Published private(set) var apnsTokenRegistered = false
    @Published private(set) var voipTokenRegistered = false
    @Published private(set) var lastError: String?
    @Published private(set) var activeCallConvId: String?

    private var client: WxlikeClientGateway?
    private var pendingApnsToken: String?
    private var pendingVoipToken: String?
    private var voipRegistry: PKPushRegistry?
    private var provider: CXProvider?
    private var calls: [UUID: String] = [:]

    /// 媒体/信令层在 App 就绪后设置：参数为 `conv_id`。设置前接听会明确失败。
    var onAnswerCall: ((String) -> Void)?
    var onEndCall: ((String) -> Void)?

    private override init() {
        super.init()
    }

    private func ensureProvider() -> CXProvider {
        if let provider { return provider }
        let config = CXProviderConfiguration(localizedName: "WxLike")
        config.supportsVideo = true
        config.maximumCallGroups = 1
        config.maximumCallsPerCallGroup = 1
        config.supportedHandleTypes = [.generic]
        config.includesCallsInRecents = false
        let provider = CXProvider(configuration: config)
        provider.setDelegate(self, queue: .main)
        self.provider = provider
        return provider
    }

    /// 登录后挂接 FFI 客户端并请求通知权限、注册 APNs 与 PushKit VoIP。
    func attach(client: WxlikeClientGateway) {
        self.client = client
        requestRegistration()
        if let token = pendingApnsToken { register(platform: "ios", token: token, isVoip: false) }
        if let token = pendingVoipToken { register(platform: "ios_voip", token: token, isVoip: true) }
    }

    /// 退出登录后停止上报；系统 token 保留在内存，下次登录会重新注册。
    func detach() {
        client = nil
        apnsTokenRegistered = false
        voipTokenRegistered = false
    }

    func requestRegistration() {
        UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound, .badge]) { [weak self] granted, error in
            if let error {
                self?.setError("通知权限申请失败：\(error.localizedDescription)")
            }
            guard granted else {
                self?.setError("通知权限未授予；APNs 注册跳过")
                return
            }
            DispatchQueue.main.async {
                UIApplication.shared.registerForRemoteNotifications()
            }
        }
        if voipRegistry == nil {
            let registry = PKPushRegistry(queue: .main)
            registry.delegate = self
            registry.desiredPushTypes = [.voIP]
            voipRegistry = registry
        }
    }

    func receiveAPNsToken(_ token: String) {
        pendingApnsToken = token
        register(platform: "ios", token: token, isVoip: false)
    }

    func receiveRegistrationFailure(_ reason: String) {
        lastError = "APNs 注册失败：\(reason)"
    }

    private func setError(_ message: String) {
        DispatchQueue.main.async { self.lastError = message }
    }

    private func register(platform: String, token: String, isVoip: Bool) {
        guard let client else { return }
        Task {
            do {
                try await client.registerPushToken(platform: platform, token: token)
                await MainActor.run {
                    if isVoip { self.voipTokenRegistered = true } else { self.apnsTokenRegistered = true }
                    self.lastError = nil
                }
            } catch {
                await MainActor.run {
                    self.lastError = "推送 token 上报失败（\(platform)）：\(error.localizedDescription)"
                }
            }
        }
    }

    // MARK: - PushKit

    func pushRegistry(_ registry: PKPushRegistry, didUpdate credentials: PKPushCredentials, for type: PKPushType) {
        let token = credentials.token.map { String(format: "%02x", $0) }.joined()
        pendingVoipToken = token
        register(platform: "ios_voip", token: token, isVoip: true)
    }

    func pushRegistry(_ registry: PKPushRegistry, didInvalidatePushTokenFor type: PKPushType) {
        DispatchQueue.main.async { self.voipTokenRegistered = false }
    }

    func pushRegistry(
        _ registry: PKPushRegistry,
        didReceiveIncomingPushWith payload: PKPushPayload,
        for type: PKPushType,
        completion: @escaping () -> Void
    ) {
        let dict = payload.dictionaryPayload
        let convId = dict["conv_id"] as? String ?? ""
        let fromUser = dict["from_user"] as? String ?? "未知来电"
        DispatchQueue.main.async {
            self.reportIncomingCall(convId: convId, fromUser: fromUser)
            completion()
        }
    }

    private func reportIncomingCall(convId: String, fromUser: String) {
        let provider = ensureProvider()
        let uuid = UUID()
        calls[uuid] = convId
        if convId.isEmpty {
            lastError = "来电 VoIP 推送缺少 conv_id；已报告来电但不伪造会话"
        }
        let update = CXCallUpdate()
        update.remoteHandle = CXHandle(type: .generic, value: fromUser)
        update.localizedCallerName = fromUser
        update.hasVideo = true
        update.supportsHolding = false
        update.supportsGrouping = false
        update.supportsUngrouping = false
        update.supportsDTMF = false
        provider.reportNewIncomingCall(with: uuid, update: update) { error in
            if let error {
                DispatchQueue.main.async {
                    self.calls.removeValue(forKey: uuid)
                    self.lastError = "CallKit 上报来电失败：\(error.localizedDescription)"
                }
            }
        }
    }

    // MARK: - CXProviderDelegate

    func providerDidReset(_ provider: CXProvider) {
        calls.removeAll()
        activeCallConvId = nil
    }

    func provider(_ provider: CXProvider, perform action: CXAnswerCallAction) {
        guard let convId = calls[action.callUUID], !convId.isEmpty else {
            // 没有会话/媒体接入时明确失败，绝不显示“已接通”却没有音频。
            action.fail()
            return
        }
        guard let onAnswerCall else {
            action.fail()
            return
        }
        activeCallConvId = convId
        onAnswerCall(convId)
        action.fulfill()
    }

    func provider(_ provider: CXProvider, perform action: CXEndCallAction) {
        if let convId = calls[action.callUUID] {
            onEndCall?(convId)
            if activeCallConvId == convId { activeCallConvId = nil }
        }
        calls.removeValue(forKey: action.callUUID)
        action.fulfill()
    }

    func provider(_ provider: CXProvider, perform action: CXSetMutedCallAction) {
        action.fulfill()
    }

    func provider(_ provider: CXProvider, perform action: CXSetHeldCallAction) {
        action.fulfill()
    }

    func provider(_ provider: CXProvider, didActivate audioSession: AVAudioSession) {
        // LiveKit 媒体层接管音频会话后由 SDK 激活；此处不伪造启用。
    }

    func provider(_ provider: CXProvider, didDeactivate audioSession: AVAudioSession) {
        try? AVAudioSession.sharedInstance().setActive(false)
    }
}
