import Foundation
import SwiftUI

// MARK: - 登录 ViewModel（短信验证码 + 二维码发起端）
//
// 全部走 WxlikeClient 类型化方法（contracts/mobile/ffi-binding.md §2.3/§6）：
// - 短信：identityLoginChallenge -> identityLoginVerify（失败可 identityLoginResend）
// - 二维码（发起端）：qrLoginCreate -> qrLoginBind -> qrLoginPoll 轮询 -> qrLoginExchange
//
// 不伪造登录成功：verify/exchange 必须返回 SessionInfo 才回调 onSignedIn。
// 服务端短信通道未配置（501 SMS_CHANNEL_NOT_CONFIGURED）时如实展示，不降级为假验证码。

@MainActor
final class AuthViewModel: ObservableObject {
    enum Mode: String, CaseIterable {
        case sms = "短信验证码"
        case qr = "二维码登录"
    }

    @Published var mode: Mode = .sms

    // 短信
    @Published var phone: String = ""
    @Published var code: String = ""
    @Published var smsChallenge: FfiSmsChallenge?
    @Published var smsBusy = false
    @Published var smsError: String?
    @Published var smsChannelUnconfigured = false
    @Published var resendRemaining: Int = 0

    // 二维码
    @Published var qrTicket: FfiQrTicket?
    @Published var qrState: String = ""
    @Published var qrBusy = false
    @Published var qrError: String?
    @Published var qrVerifier: String?

    private let client: WxlikeClientGateway
    private let onSignedIn: () -> Void
    private var qrPollTask: Task<Void, Never>?
    private var resendTask: Task<Void, Never>?

    init(client: WxlikeClientGateway, onSignedIn: @escaping () -> Void) {
        self.client = client
        self.onSignedIn = onSignedIn
    }

    // MARK: 错误归一

    func mapError(_ error: Error) -> CoreFailure {
        if let wx = error as? WxlikeError {
            return CoreFailure.from(wx)
        }
        return .unexpected(error.localizedDescription)
    }

    private func presentSmsError(_ error: Error) {
        let failure = mapError(error)
        smsError = failure.message
        smsChannelUnconfigured = CoreFailure.isSmsChannelNotConfigured(failure.message)
    }

    // MARK: 短信验证码

    func sendSmsCode() async {
        guard !phone.trimmingCharacters(in: .whitespaces).isEmpty else {
            smsError = "请输入手机号"
            return
        }
        smsBusy = true
        smsError = nil
        smsChannelUnconfigured = false
        defer { smsBusy = false }
        do {
            let challenge = try await client.smsChallenge(
                phone: phone.trimmingCharacters(in: .whitespaces),
                deviceId: AppPreferences.shared.deviceId
            )
            smsChallenge = challenge
            code = ""
            startResendCountdown(seconds: max(1, Int(challenge.resendAfterMs / 1000)))
        } catch {
            presentSmsError(error)
        }
    }

    func verifySms() async {
        guard let challenge = smsChallenge else {
            smsError = "请先获取验证码"
            return
        }
        guard code.trimmingCharacters(in: .whitespaces).count >= 4 else {
            smsError = "请输入收到的验证码"
            return
        }
        smsBusy = true
        smsError = nil
        defer { smsBusy = false }
        do {
            let session = try await client.smsVerify(
                challengeId: challenge.challengeId,
                code: code.trimmingCharacters(in: .whitespaces),
                idempotencyKey: UUID().uuidString
            )
            if session.signedIn {
                onSignedIn()
            } else {
                smsError = "登录未完成：服务端返回未登录会话"
            }
        } catch {
            presentSmsError(error)
        }
    }

    func resendSms() async {
        guard let challenge = smsChallenge else { return }
        smsBusy = true
        smsError = nil
        defer { smsBusy = false }
        do {
            let updated = try await client.smsResend(
                challengeId: challenge.challengeId,
                phone: phone.trimmingCharacters(in: .whitespaces),
                deviceId: AppPreferences.shared.deviceId
            )
            smsChallenge = updated
            startResendCountdown(seconds: max(1, Int(updated.resendAfterMs / 1000)))
        } catch {
            presentSmsError(error)
        }
    }

    private func startResendCountdown(seconds: Int) {
        resendTask?.cancel()
        resendRemaining = seconds
        resendTask = Task { [weak self] in
            for _ in 0..<seconds {
                try? await Task.sleep(nanoseconds: 1_000_000_000)
                if Task.isCancelled { return }
                await MainActor.run { self?.resendRemaining -= 1 }
            }
        }
    }

    // MARK: 二维码登录（发起端）

    func startQrLogin() async {
        qrBusy = true
        qrError = nil
        qrState = "creating"
        defer { qrBusy = false }
        do {
            let ticket = try await client.qrCreate(
                deviceId: AppPreferences.shared.deviceId,
                platform: "ios",
                label: "Wxlike iOS"
            )
            let verifier = Hash.pkceVerifier()
            qrTicket = ticket
            qrVerifier = verifier

            let decision = try await client.qrBind(
                qrId: ticket.qrId,
                secret: ticket.secret,
                verifier: verifier,
                deviceId: AppPreferences.shared.deviceId,
                platform: "ios",
                label: "Wxlike iOS"
            )
            if !decision.ok {
                qrError = decision.alreadyBound
                    ? "该二维码已绑定其他设备（alreadyBound），请重新生成"
                    : "二维码绑定失败：\(decision.rawJson)"
                qrState = "failed"
                return
            }
            qrState = "waiting"
            startQrPolling(ticket: ticket, verifier: verifier)
        } catch {
            let failure = mapError(error)
            qrError = failure.message
            qrState = "failed"
        }
    }

    func cancelQrLogin() {
        qrPollTask?.cancel()
        qrPollTask = nil
        qrTicket = nil
        qrVerifier = nil
        qrState = ""
        qrError = nil
    }

    private func startQrPolling(ticket: FfiQrTicket, verifier: String) {
        qrPollTask?.cancel()
        qrPollTask = Task { [weak self] in
            let intervalMs = max(1000, ticket.pollIntervalMs)
            let deadline = Date(timeIntervalSince1970: TimeInterval(ticket.expiresAt) / 1000.0)
            while !Task.isCancelled {
                if Date() > deadline {
                    await MainActor.run {
                        self?.qrState = "expired"
                        self?.qrError = "二维码已过期，请重新生成"
                    }
                    return
                }
                do {
                    let poll = try await self?.client.qrPoll(qrId: ticket.qrId, verifier: verifier)
                    guard let poll else { return }
                    await MainActor.run { self?.qrState = poll.state }

                    switch poll.state.lowercased() {
                    case "approved":
                        try await self?.exchangeQr(ticket: ticket, verifier: verifier)
                        return
                    case "rejected", "expired", "canceled", "cancelled":
                        await MainActor.run {
                            self?.qrError = "二维码登录被拒绝或已失效（\(poll.state)）"
                        }
                        return
                    default:
                        // pending / scanned / waiting 等：继续轮询；状态词以服务端为准。
                        break
                    }
                } catch {
                    await MainActor.run {
                        self?.qrError = self?.mapError(error).message
                    }
                    // 网络类错误退避后继续，避免一次抖动就放弃；其余错误终止。
                    if let failure = error as? WxlikeError,
                       case .network = failure {
                        try? await Task.sleep(nanoseconds: 2_000_000_000)
                        continue
                    }
                    return
                }
                try? await Task.sleep(nanoseconds: UInt64(intervalMs) * 1_000_000)
            }
        }
    }

    private func exchangeQr(ticket: FfiQrTicket, verifier: String) async throws {
        qrBusy = true
        defer { qrBusy = false }
        let session = try await client.qrExchange(
            qrId: ticket.qrId,
            verifier: verifier,
            deviceId: AppPreferences.shared.deviceId,
            platform: "ios",
            userAgent: "WxlikeMobile/0.1 (iOS)"
        )
        if session.signedIn {
            qrState = "approved"
            onSignedIn()
        } else {
            qrError = "二维码交换未完成：服务端返回未登录会话"
        }
    }
}
