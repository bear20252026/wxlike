/// 短信验证码登录的真实 FFI 端口：把 `IdentityPort` 的短信四个动作接到
/// `WxlikeService` 的 `identity.login.challenge/verify/resend`（Rust 侧
/// `crates/ffi` 已导出）。
///
/// 与 [HttpQrIdentityPort] 同一层定位：控制器/页面只认 [IdentityPort]，
/// 换实现只动组合根（`lib/main.dart`）。
///
/// 诚实口径（硬性）：
/// * challenge/verify/resend 都走真实 FFI → Rust 发真实 HTTP；服务端路由未挂载时
///   运行时得到真实 404/405/网络错误，经 `asG12Failure` 显示，**不返回假
///   challenge_id、不写死登录成功**。
/// * 短信之外的入口（协议文档、挑战恢复、扫码授权）本轮没有对应 FFI 导出，
///   委托给组合根注入的 `fallback`（生产是 `HttpQrIdentityPort`，其短信半边再退到
///   `UnavailableIdentityPort`），不在本类伪造。
/// * 倒计时只做本地 UI 兜底：服务端没给 `expires_at_ms/resend_after_ms` 时用保守
///   默认值驱动倒计时，真正的重发/过期裁定仍在服务端（429/410 会如实落到界面）。
library;

import 'dart:convert';

import '../../shell/contracts.dart';
import '../../src/service.dart';
import 'auth_models.dart';
import 'auth_ports.dart';

class FfiIdentityPort implements IdentityPort {
  FfiIdentityPort(this._service, {IdentityPort? fallback})
      : _fallback = fallback ?? const UnavailableIdentityPort();

  final WxlikeService _service;
  final IdentityPort _fallback;

  // ---------------------------------------------------------------- 短信验证码

  @override
  Future<PhoneChallenge> requestSmsCode({
    required String dialCode,
    required String nationalNumber,
    required String idempotencyKey,
  }) async {
    // 契约 challenge.phone 是 E.164 形态；default_cc 单独给国家码。
    final phone = '+$dialCode$nationalNumber';
    final challenge = await _service.identityLoginChallenge(
      phone,
      'login',
      '', // device_id 本轮无设备指纹来源，留空（契约可选）
      '+$dialCode',
    );
    return _toChallenge(challenge);
  }

  @override
  Future<PhoneChallenge> resendSmsCode(
    String challengeId, {
    required String idempotencyKey,
  }) async {
    // 契约 identity-v1 无独立 resend 命令；Rust 侧按"同 purpose 重新 challenge
    // 并带原 challenge_id 关联"实现。phone 重发时控制器未保留，留空由服务端关联。
    final challenge = await _service.identityLoginResend(
      challengeId,
      '',
      'login',
      '',
      '',
    );
    return _toChallenge(challenge);
  }

  @override
  Future<SessionInfo> verifySmsCode(
    String challengeId,
    String code, {
    required List<ConsentAcceptance> consents,
    required String idempotencyKey,
  }) async {
    final consentsJson =
        jsonEncode(consents.map((c) => c.toJson()).toList(growable: false));
    // Rust verify 成功后已把 access_token 写入本地凭据并返回 SessionInfo。
    return _service.identityLoginVerify(
      challengeId,
      code,
      consentsJson,
      idempotencyKey,
    );
  }

  PhoneChallenge _toChallenge(FfiSmsChallenge challenge) {
    if (challenge.challengeId.isEmpty) {
      // Rust 侧已拦一道；这里再保一次，绝不让空 id 进入控制器持久化。
      throw const G12Failure(
        G12FailureKind.unavailable,
        'SMS_CHALLENGE_EMPTY',
        '短信挑战响应缺少 challenge_id，不伪造挑战',
      );
    }
    final now = DateTime.now().toUtc();
    final resendMs = challenge.resendAfterMs > 0 ? challenge.resendAfterMs : 60000;
    final expiresMs = challenge.expiresAtMs > 0 ? challenge.expiresAtMs : 300000;
    final delivery = switch (challenge.delivery) {
      'rate_limited' => SmsDelivery.rateLimited,
      'unavailable' => SmsDelivery.unavailable,
      _ => SmsDelivery.sms,
    };
    return PhoneChallenge(
      id: challenge.challengeId,
      maskedPhone: challenge.maskedPhone,
      delivery: delivery,
      resendAtUtc: now.add(Duration(milliseconds: resendMs)),
      expiresAtUtc: now.add(Duration(milliseconds: expiresMs)),
      attemptsLeft: challenge.attemptsLeft > 0 ? challenge.attemptsLeft : 3,
    );
  }

  // ---------------------------------------------------------------- 其余入口委托

  @override
  Future<List<ConsentDocument>> consentDocuments({String locale = 'zh'}) =>
      _fallback.consentDocuments(locale: locale);

  @override
  Future<PhoneChallenge> challenge(String challengeId) =>
      _fallback.challenge(challengeId);

  @override
  Future<QrLoginChallenge> qrChallenge(String challengeId) =>
      _fallback.qrChallenge(challengeId);

  @override
  Future<QrLoginChallenge> scanQr(String challengeId, {required String secret}) =>
      _fallback.scanQr(challengeId, secret: secret);

  @override
  Future<QrLoginChallenge> approveQr(String challengeId, {required String idempotencyKey}) =>
      _fallback.approveQr(challengeId, idempotencyKey: idempotencyKey);

  @override
  Future<QrLoginChallenge> rejectQr(String challengeId, {required String idempotencyKey}) =>
      _fallback.rejectQr(challengeId, idempotencyKey: idempotencyKey);
}
