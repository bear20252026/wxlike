/// 扫码登录「发起端」页面（PKCE 流，契约 docs/plan/identity.md §7）。
///
/// 状态机（全部真发 HTTP，失败不假装成功）：
///
///   idle → creating(建票 create → bind(secret,verifier)) → waiting(轮询) ──poll=scanned──▶ waiting
///                                   │
///                                   ├── poll=approved → exchanging → onSignedIn
///                                   ├── poll=rejected → rejected（可重新生成）
///                                   ├── poll=expired/consumed → expired（可重新生成）
///                                   ├── 连续 5 次网络错误 → pollFailed（可重试）
///                                   ├── 429 QR_RATE_LIMITED → rateLimited（可重新生成）
///                                   └── 其它 QR_* / 401 → fatal（可重新生成）
///
/// 发起端未登录，只走 create→bind(secret)→poll→exchange；**不放 approve/reject 按钮**
/// （那是已登录手机的 Bearer 动作，未登录必 401）。bind 同 secret+verifier 幂等返回
/// `already_bound:true` 时直接进入轮询；`QR_SECRET_INVALID`/`QR_BIND_CONFLICT` 走 fatal。
///
/// 轮询用 `Timer` 递归调度，**页面 dispose 即取消**，不做无限轮询；网络错误指数退避
/// （base×2^n，上限 30s），连续 5 次停下交回用户。approved 后自动 exchange；
/// exchange 失败停在 exchangeFailed，**绝不回退成假登录**。
///
/// 诚实缺口：当前壳没有集成 QR 图像渲染依赖（无 SDK 跑 pub get/analyze），这里不伪造
/// 可扫二维码图片，而是展示一次性 `secret`/`qr_id` 文本并提供复制；真机接入
/// `qr_flutter` 后可把同一载荷渲染成二维码。该 secret 走 `POST /api/qr/login/scan`
/// （PKCE 流），与既有 `qr_approval/` 的 `/api/qr/tickets/*` secret 流不是同一条。
library;

import 'dart:async';
import 'dart:convert';
import 'dart:io' show Platform;
import 'dart:math';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../../../platform/platform_ports.dart';
import '../../../shell/theme.dart';
import '../../../shell/widgets.dart';
import '../../../src/service.dart';

/// 发起端 QR 登录页。
///
/// [service] 必须是实现了 `qrLogin*` 的 [WxlikeService]（组合根传 `_SwitchingService`）；
/// [onSignedIn] 在 exchange 成功、Rust 已写本地 token 后回调，与短信登录同一入口。
class QrLoginPage extends StatefulWidget {
  const QrLoginPage({
    super.key,
    required this.service,
    required this.onSignedIn,
    required this.secrets,
    this.deviceId,
    this.platform,
    this.userAgent,
  });

  final WxlikeService service;
  final ValueChanged<SessionInfo> onSignedIn;
  final SecretStore secrets;

  /// 可选：覆盖持久化设备标识（8–64 位 `[A-Za-z0-9-_]`）。缺省用 SecretStore 里的稳定 id。
  final String? deviceId;
  final String? platform;
  final String? userAgent;

  @override
  State<QrLoginPage> createState() => _QrLoginPageState();
}

enum _QrPhase {
  idle,
  creating,
  waiting,
  exchanging,
  rejected,
  expired,
  rateLimited,
  pollFailed,
  exchangeFailed,
  fatal,
}

class _QrLoginPageState extends State<QrLoginPage> {
  static const String _deviceIdKey = 'wxlike.qr.device_id';
  static const int _maxNetworkFailures = 5;
  static const Duration _maxBackoff = Duration(seconds: 30);

  final Random _random = Random.secure();

  _QrPhase _phase = _QrPhase.idle;
  String? _errorMessage;
  FfiQrTicket? _ticket;
  String? _verifier;
  String? _deviceId;
  String _pollState = '';
  int _networkFailures = 0;
  int _pollGeneration = 0;
  Timer? _pollTimer;
  bool _disposed = false;

  @override
  void initState() {
    super.initState();
    // 进页面即建票；失败停在 fatal 态给重试，不转圈假装成功。
    WidgetsBinding.instance.addPostFrameCallback((_) => _start());
  }

  @override
  void dispose() {
    _disposed = true;
    _pollGeneration++;
    _pollTimer?.cancel();
    super.dispose();
  }

  // ---------------------------------------------------------------- 设备/PKCE

  Future<String> _ensureDeviceId() async {
    final override = widget.deviceId?.trim() ?? '';
    if (override.isNotEmpty) return override;
    final stored = (await widget.secrets.read(_deviceIdKey))?.trim() ?? '';
    if (stored.length >= 8 && stored.length <= 64) return stored;
    // `d-` + 32 hex = 34 字符，落在服务端 device_id 规则内。
    final generated = 'd-${_randomBytesHex(16)}';
    await widget.secrets.write(_deviceIdKey, generated);
    return generated;
  }

  String _platformName() {
    final override = widget.platform?.trim() ?? '';
    if (override.isNotEmpty) return override;
    if (Platform.isAndroid) return 'android';
    if (Platform.isIOS) return 'ios';
    return 'web';
  }

  String _userAgent() {
    final override = widget.userAgent?.trim() ?? '';
    if (override.isNotEmpty) return override;
    return 'wxlike-mobile/0.10 (${Platform.operatingSystem}; ${Platform.operatingSystemVersion})';
  }

  /// RFC 7636 verifier：32 随机字节 → base64url 去填充 = 43 字符（合法字符集子集）。
  String _generateVerifier() {
    final bytes = List<int>.generate(32, (_) => _random.nextInt(256));
    return base64Url.encode(bytes).replaceAll('=', '');
  }

  String _randomBytesHex(int length) =>
      List<int>.generate(length, (_) => _random.nextInt(256))
          .map((b) => b.toRadixString(16).padLeft(2, '0'))
          .join();

  // ---------------------------------------------------------------- 建票 + 绑定

  Future<void> _start() async {
    if (_phase == _QrPhase.creating || _phase == _QrPhase.exchanging) return;
    _pollGeneration++;
    _pollTimer?.cancel();
    if (!mounted) return;
    setState(() {
      _phase = _QrPhase.creating;
      _errorMessage = null;
      _ticket = null;
      _verifier = null;
      _pollState = '';
      _networkFailures = 0;
    });

    try {
      final deviceId = await _ensureDeviceId();
      final verifier = _generateVerifier();
      final platform = _platformName();
      final ticket = await widget.service.qrLoginCreate(deviceId, platform, 'wxlike-mobile');
      // bind 是 PKCE 流的必要一步（poll/exchange 都要 verifier 匹配 pkce_hash）。
      // 新契约（§7 鉴权总表）：bind 公开，但必须同时出示建票返回的一次性 secret 与
      // 本地 PKCE verifier；secret 缺失时本地直接报错，不发必然 401 的请求。
      final secret = ticket.secret.trim();
      if (secret.isEmpty) {
        if (!mounted) return;
        setState(() {
          _phase = _QrPhase.fatal;
          _errorMessage = 'QR_SECRET_REQUIRED：建票响应缺少一次性 secret，无法发起绑定（未发送请求）。';
        });
        return;
      }
      final bind = await widget.service.qrLoginBind(
        ticket.qrId,
        secret,
        verifier,
        deviceId,
        platform,
        'wxlike-mobile',
      );
      // 同 secret+verifier 重复 bind 幂等返回 already_bound=true：直接进入轮询，不报错。
      // （异 verifier 会以 409 QR_BIND_CONFLICT 抛出，走 _handleStartError。）
      if (bind.alreadyBound) {
        // 幂等重绑：票据已绑定当前 verifier，继续等待手机扫码/确认。
      }
      if (_disposed || !mounted) return;
      setState(() {
        _deviceId = deviceId;
        _verifier = verifier;
        _ticket = ticket;
        _pollState = 'pending';
        _networkFailures = 0;
        _phase = _QrPhase.waiting;
      });
      _schedulePoll(Duration(milliseconds: ticket.pollIntervalMs.clamp(1000, 10000).toInt()));
    } catch (error) {
      if (_disposed || !mounted) return;
      _handleStartError(error);
    }
  }

  void _handleStartError(Object error) {
    final code = _qrCodeOf(error);
    if (code == 'QR_RATE_LIMITED') {
      setState(() {
        _phase = _QrPhase.rateLimited;
        _errorMessage = '建票被限流（QR_RATE_LIMITED）：请稍后再试，或换网络后重新生成。';
      });
      return;
    }
    // 建票 + bind 阶段的确定性错误：给出可操作文案，不假装绑定成功。
    final bindMessage = switch (code) {
      'QR_SECRET_REQUIRED' => 'QR_SECRET_REQUIRED：缺少一次性 secret，未发送绑定请求。',
      'QR_SECRET_INVALID' => '扫码凭据无效（QR_SECRET_INVALID）：请重新生成二维码。',
      'QR_BIND_CONFLICT' => '该票已绑定其它校验串（QR_BIND_CONFLICT）：请重新生成二维码，勿复用旧票。',
      'QR_VERIFIER_INVALID' => 'PKCE 校验失败（QR_VERIFIER_INVALID）：请重新生成二维码。',
      'QR_NOT_FOUND' => '扫码票不存在（QR_NOT_FOUND）：请重新生成。',
      'QR_ALREADY_CONSUMED' => '该票已被兑换（QR_ALREADY_CONSUMED）：请重新生成。',
      'QR_EXPIRED' => '二维码已过期（QR_EXPIRED）：请重新生成。',
      _ => '',
    };
    setState(() {
      _phase = _QrPhase.fatal;
      _errorMessage = bindMessage.isNotEmpty
          ? bindMessage
          : '无法创建/绑定扫码登录票：${describeError(error)}';
    });
  }

  // ---------------------------------------------------------------- 轮询

  void _schedulePoll(Duration delay) {
    _pollTimer?.cancel();
    final generation = _pollGeneration;
    _pollTimer = Timer(delay, () {
      if (!_disposed && generation == _pollGeneration) _pollOnce();
    });
  }

  Future<void> _pollOnce() async {
    final ticket = _ticket;
    final verifier = _verifier;
    if (ticket == null || verifier == null || _disposed) return;
    final generation = _pollGeneration;
    try {
      final poll = await widget.service.qrLoginPoll(ticket.qrId, verifier);
      if (_disposed || generation != _pollGeneration || !mounted) return;
      _networkFailures = 0;
      switch (poll.state) {
        case 'pending':
          setState(() => _pollState = 'pending');
          _schedulePoll(Duration(milliseconds: ticket.pollIntervalMs.clamp(1000, 10000).toInt()));
          break;
        case 'scanned':
          setState(() => _pollState = 'scanned');
          _schedulePoll(Duration(milliseconds: ticket.pollIntervalMs.clamp(1000, 10000).toInt()));
          break;
        case 'approved':
          _pollTimer?.cancel();
          setState(() => _phase = _QrPhase.exchanging);
          await _exchange();
          break;
        case 'rejected':
          _pollTimer?.cancel();
          setState(() {
            _pollState = 'rejected';
            _phase = _QrPhase.rejected;
          });
          break;
        case 'expired':
        case 'consumed':
          _pollTimer?.cancel();
          setState(() {
            _pollState = poll.state;
            _phase = _QrPhase.expired;
            _errorMessage = poll.state == 'consumed'
                ? '该扫码票已被兑换，不能重复使用。'
                : '二维码已过期，请重新生成。';
          });
          break;
        default:
          // 服务端返回了未知状态：不臆造为"等待中"，停在 fatal 让用户重试。
          _pollTimer?.cancel();
          setState(() {
            _phase = _QrPhase.fatal;
            _errorMessage = '轮询返回未知状态：${poll.state}';
          });
      }
    } catch (error) {
      if (_disposed || generation != _pollGeneration || !mounted) return;
      _handlePollError(error, ticket);
    }
  }

  void _handlePollError(Object error, FfiQrTicket ticket) {
    final code = _qrCodeOf(error);
    if (code == 'QR_RATE_LIMITED') {
      _pollTimer?.cancel();
      setState(() {
        _phase = _QrPhase.rateLimited;
        _errorMessage = '轮询被限流（QR_RATE_LIMITED）：请稍后重新生成。';
      });
      return;
    }
    if (code == 'QR_NOT_FOUND' || code == 'QR_EXPIRED' || code == 'QR_ALREADY_CONSUMED') {
      _pollTimer?.cancel();
      setState(() {
        _phase = _QrPhase.expired;
        _errorMessage = switch (code) {
          'QR_NOT_FOUND' => '扫码票不存在或已失效（QR_NOT_FOUND）。',
          'QR_EXPIRED' => '二维码已过期（QR_EXPIRED），请重新生成。',
          _ => '该扫码票已被消费（QR_ALREADY_CONSUMED），请重新生成。',
        };
      });
      return;
    }
    if (code == 'QR_VERIFIER_INVALID') {
      _pollTimer?.cancel();
      setState(() {
        _phase = _QrPhase.fatal;
        _errorMessage = 'PKCE 校验失败（QR_VERIFIER_INVALID）：请重新生成二维码。';
      });
      return;
    }
    if (_isNetworkError(error)) {
      _networkFailures++;
      if (_networkFailures >= _maxNetworkFailures) {
        _pollTimer?.cancel();
        setState(() {
          _phase = _QrPhase.pollFailed;
          _errorMessage = '连续 $_maxNetworkFailures 次网络错误，已停止轮询。请检查网络后重试。';
        });
        return;
      }
      final base = ticket.pollIntervalMs.clamp(1000, 10000).toInt();
      final backoffMs =
          (base * (1 << (_networkFailures - 1))).clamp(base, _maxBackoff.inMilliseconds).toInt();
      _schedulePoll(Duration(milliseconds: backoffMs));
      return;
    }
    // 401/403/409 等其它错误：不无限重试，停在 fatal 交回用户。
    _pollTimer?.cancel();
    setState(() {
      _phase = _QrPhase.fatal;
      _errorMessage = '轮询失败：${describeError(error)}';
    });
  }

  /// 连续网络错误停下后，用户点"继续轮询"：从当前票恢复，不重新建票。
  void _resumePolling() {
    final ticket = _ticket;
    if (ticket == null || _verifier == null) {
      _start();
      return;
    }
    setState(() {
      _networkFailures = 0;
      _phase = _QrPhase.waiting;
      _errorMessage = null;
    });
    _schedulePoll(Duration.zero);
  }

  // ---------------------------------------------------------------- 兑换

  Future<void> _exchange() async {
    final ticket = _ticket;
    final verifier = _verifier;
    final deviceId = _deviceId;
    if (ticket == null || verifier == null || deviceId == null) {
      setState(() {
        _phase = _QrPhase.exchangeFailed;
        _errorMessage = '缺少扫码票或 PKCE 凭据，无法兑换。';
      });
      return;
    }
    try {
      final result = await widget.service.qrLoginExchange(
        ticket.qrId,
        verifier,
        deviceId,
        _platformName(),
        _userAgent(),
      );
      if (_disposed || !mounted) return;
      // Rust 侧已把 access_token 写入与短信 verify 同一条存储；这里只负责进会话。
      widget.onSignedIn(result.session);
      if (mounted) {
        Navigator.of(context).popUntil((route) => route.isFirst);
      }
    } catch (error) {
      if (_disposed || !mounted) return;
      final code = _qrCodeOf(error);
      setState(() {
        _phase = _QrPhase.exchangeFailed;
        _errorMessage = switch (code) {
          'QR_ALREADY_CONSUMED' => '该票已被兑换（QR_ALREADY_CONSUMED），不能重复登录。',
          'QR_EXPIRED' => '二维码已过期（QR_EXPIRED），请重新生成。',
          'QR_NOT_CONFIRMED' => '手机尚未确认登录（QR_NOT_CONFIRMED），请重新扫码并确认。',
          'QR_DEVICE_CONFLICT' => '设备标识已属于其它账号（QR_DEVICE_CONFLICT），请更换设备标识后重试。',
          'QR_VERIFIER_INVALID' => 'PKCE 校验失败（QR_VERIFIER_INVALID），请重新生成。',
          _ => '兑换登录态失败：${describeError(error)}',
        };
      });
    }
  }

  // ---------------------------------------------------------------- 工具

  bool _isNetworkError(Object error) => error is WxlikeErrorExceptionNetwork;

  /// 从异常文本里提取服务端稳定错误码（classify 保留 `QR_* (状态码)` 原文）。
  String _qrCodeOf(Object error) {
    final text = '$error';
    const codes = [
      'QR_RATE_LIMITED',
      'QR_NOT_FOUND',
      'QR_EXPIRED',
      'QR_NOT_CONFIRMED',
      'QR_ALREADY_CONSUMED',
      'QR_VERIFIER_INVALID',
      'QR_SECRET_INVALID',
      'QR_SECRET_REQUIRED',
      'QR_BIND_CONFLICT',
      'QR_DEVICE_CONFLICT',
      'SESSION_ISSUANCE_FAILED',
      'RATE_LIMIT_UNAVAILABLE',
      'BAD_INPUT',
    ];
    for (final code in codes) {
      if (text.contains(code)) return code;
    }
    return '';
  }

  Future<void> _copySecret() async {
    final secret = _ticket?.secret ?? '';
    if (secret.isEmpty) return;
    await Clipboard.setData(ClipboardData(text: secret));
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      const SnackBar(content: Text('扫码凭据已复制（secret 仅本次显示，请勿外泄）')),
    );
  }

  // ---------------------------------------------------------------- UI

  @override
  Widget build(BuildContext context) {
    final dark = Theme.of(context).brightness == Brightness.dark;
    final textColor = dark ? WxColors.darkText : WxColors.text;
    final subtle = dark ? WxColors.darkTextSecondary : WxColors.textSecondary;
    return Scaffold(
      backgroundColor: dark ? WxColors.darkBg : Colors.white,
      appBar: AppBar(
        title: const Text('扫码登录'),
        leading: IconButton(
          icon: const Icon(Icons.close),
          onPressed: () => Navigator.of(context).pop(),
        ),
      ),
      body: SafeArea(
        child: ListView(
          padding: const EdgeInsets.fromLTRB(24, 12, 24, 32),
          children: [
            Text('发起端扫码登录', style: TextStyle(fontSize: 20, fontWeight: FontWeight.w700, color: textColor)),
            const SizedBox(height: 6),
            Text(
              '本机生成登录票与 PKCE 校验串，由另一台已登录的手机扫码确认；'
              '确认后本机自动兑换登录态。',
              style: TextStyle(fontSize: 13, color: subtle, height: 1.5),
            ),
            const SizedBox(height: 20),
            ..._buildBody(context, textColor, subtle),
          ],
        ),
      ),
    );
  }

  List<Widget> _buildBody(BuildContext context, Color textColor, Color subtle) {
    switch (_phase) {
      case _QrPhase.idle:
      case _QrPhase.creating:
        return [
          const SizedBox(height: 40),
          const Center(child: CircularProgressIndicator()),
          const SizedBox(height: 16),
          Center(child: Text('正在创建扫码登录票…', style: TextStyle(color: subtle))),
        ];

      case _QrPhase.waiting:
        return _waitingBody(context, textColor, subtle);

      case _QrPhase.exchanging:
        return [
          const SizedBox(height: 48),
          const Center(child: CircularProgressIndicator()),
          const SizedBox(height: 16),
          Center(child: Text('手机已确认，正在兑换登录态…', style: TextStyle(color: subtle))),
        ];

      case _QrPhase.rejected:
        return _terminalBody(
          context,
          icon: Icons.cancel_outlined,
          title: '登录已被拒绝',
          hint: '手机端拒绝了本次登录。可重新生成二维码再试。',
          actionLabel: '重新生成二维码',
          onAction: _start,
        );

      case _QrPhase.expired:
        return _terminalBody(
          context,
          icon: Icons.timer_off_outlined,
          title: '二维码已失效',
          hint: _errorMessage ?? '二维码已过期或已被使用，请重新生成。',
          actionLabel: '重新生成二维码',
          onAction: _start,
        );

      case _QrPhase.rateLimited:
        return [
          G12ErrorBanner(message: _errorMessage ?? '请求过于频繁（QR_RATE_LIMITED）。', onRetry: _start),
          const SizedBox(height: 12),
          _primaryButton('重新生成', _start),
        ];

      case _QrPhase.pollFailed:
        return [
          G12ErrorBanner(message: _errorMessage ?? '轮询失败。', onRetry: _resumePolling),
          const SizedBox(height: 12),
          _primaryButton('继续轮询', _resumePolling),
          const SizedBox(height: 8),
          _ghostButton('重新生成二维码', _start),
        ];

      case _QrPhase.exchangeFailed:
        return [
          G12ErrorBanner(message: _errorMessage ?? '兑换登录态失败。', onRetry: _exchange),
          const SizedBox(height: 12),
          _primaryButton('重试兑换', _exchange),
          const SizedBox(height: 8),
          _ghostButton('重新生成二维码', _start),
        ];

      case _QrPhase.fatal:
        return [
          G12ErrorBanner(message: _errorMessage ?? '扫码登录失败。', onRetry: _start),
          const SizedBox(height: 12),
          _primaryButton('重新生成', _start),
        ];
    }
  }

  List<Widget> _waitingBody(BuildContext context, Color textColor, Color subtle) {
    final ticket = _ticket;
    final scanned = _pollState == 'scanned';
    return [
      // 占位"二维码"：无 QR 图像依赖，不伪造可扫图；展示可复制凭据。
      Container(
        height: 188,
        decoration: BoxDecoration(
          color: Theme.of(context).colorScheme.surfaceContainerHighest.withValues(alpha: 0.5),
          borderRadius: BorderRadius.circular(16),
          border: Border.all(color: WxColors.brand.withValues(alpha: 0.35)),
        ),
        child: Column(
          mainAxisAlignment: MainAxisAlignment.center,
          children: [
            Icon(Icons.qr_code_2, size: 56, color: WxColors.brand),
            const SizedBox(height: 10),
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 20),
              child: Text(
                '当前壳未集成二维码图像渲染，\n请复制下方扫码凭据交给已登录手机端',
                textAlign: TextAlign.center,
                style: TextStyle(fontSize: 12, color: subtle, height: 1.5),
              ),
            ),
          ],
        ),
      ),
      const SizedBox(height: 14),
      G12StateChip(
        state: _pollState,
        label: scanned ? '已扫码，等待手机确认…' : '等待扫码…',
      ),
      const SizedBox(height: 14),
      _credentialCard('qr_id', ticket?.qrId ?? '', textColor, subtle),
      const SizedBox(height: 8),
      _credentialCard('secret（扫码凭据）', ticket?.secret ?? '', textColor, subtle,
          copyable: true),
      const SizedBox(height: 14),
      Text(
        '轮询间隔 ${ticket?.pollIntervalMs ?? 2000}ms；页面离开即停止轮询。\n'
        '本机是未登录发起端，只走 create→bind(secret)→poll→exchange，'
        '不提供批准/拒绝按钮；approve/reject 由另一台已登录手机完成（必须 Bearer，'
        '未登录会真实 401），手机扫码走 POST /api/qr/login/scan（凭一次性 secret）。',
        style: TextStyle(fontSize: 11, color: subtle, height: 1.5),
      ),
      const SizedBox(height: 16),
      _ghostButton('取消并返回', () => Navigator.of(context).pop()),
    ];
  }

  Widget _credentialCard(String label, String value, Color textColor, Color subtle,
      {bool copyable = false}) {
    return Container(
      width: double.infinity,
      padding: const EdgeInsets.fromLTRB(12, 10, 8, 10),
      decoration: BoxDecoration(
        borderRadius: BorderRadius.circular(12),
        border: Border.all(color: subtle.withValues(alpha: 0.3)),
      ),
      child: Row(
        children: [
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(label, style: TextStyle(fontSize: 11, color: subtle)),
                const SizedBox(height: 4),
                SelectableText(
                  value,
                  style: TextStyle(fontSize: 13, color: textColor, fontFamily: 'monospace'),
                ),
              ],
            ),
          ),
          if (copyable)
            IconButton(
              tooltip: '复制',
              icon: const Icon(Icons.copy, size: 18),
              onPressed: _copySecret,
            ),
        ],
      ),
    );
  }

  List<Widget> _terminalBody(
    BuildContext context, {
    required IconData icon,
    required String title,
    required String hint,
    required String actionLabel,
    required VoidCallback onAction,
  }) {
    return [
      const SizedBox(height: 36),
      Center(child: Icon(icon, size: 52, color: WxColors.danger)),
      const SizedBox(height: 14),
      Center(child: Text(title, style: const TextStyle(fontSize: 17, fontWeight: FontWeight.w700))),
      const SizedBox(height: 8),
      Padding(
        padding: const EdgeInsets.symmetric(horizontal: 12),
        child: Text(hint, textAlign: TextAlign.center, style: TextStyle(fontSize: 13, color: WxColors.textSecondary, height: 1.5)),
      ),
      const SizedBox(height: 22),
      _primaryButton(actionLabel, onAction),
      const SizedBox(height: 8),
      _ghostButton('返回短信登录', () => Navigator.of(context).pop()),
    ];
  }

  Widget _primaryButton(String label, VoidCallback onPressed) => SizedBox(
        width: double.infinity,
        child: FilledButton(onPressed: onPressed, child: Text(label)),
      );

  Widget _ghostButton(String label, VoidCallback onPressed) => SizedBox(
        width: double.infinity,
        child: TextButton(onPressed: onPressed, child: Text(label)),
      );
}
