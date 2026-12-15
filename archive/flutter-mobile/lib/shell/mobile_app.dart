/// G12 的组合根：把 Rust 端口接到产品壳上，决定登录页与会话页的切换。
///
/// 它不判断业务规则：会话能不能发、未读是多少、离线显示什么，全由 Rust
/// 返回的记录决定。这里只做生命周期、导航与"上游未接线时明确显示原因"。
library;

import 'dart:async';

import 'package:flutter/material.dart';

import '../features/auth/auth_ports.dart';
import '../features/auth/challenge/login_page.dart';
import '../features/auth/qr_approval/qr_approval_page.dart';
import '../features/auth/qr_approval/qr_scan_login_page.dart';
import '../features/chat/composer/composer_ports.dart';
import '../features/chat/composer/draft_store.dart';
import '../features/chat/composer/ffi_attachment_port.dart';
import '../features/chat/timeline/conversations_controller.dart';
import '../features/chat/timeline/conversations_page.dart';
import '../features/chat/timeline/messaging_ports.dart';
import '../features/chat/timeline/timeline_controller.dart';
import '../features/chat/timeline/timeline_page.dart';
import '../features/contacts/contacts_controller.dart';
import '../features/contacts/contacts_page.dart';
import '../features/contacts/group_page.dart';
import '../features/contacts/profile_page.dart';
import '../features/contacts/relations_ports.dart';
import '../platform/platform_ports.dart';
import '../src/service.dart';
import 'account_page.dart';
import 'app_lock.dart';
import 'contracts.dart';
import 'deep_link.dart';
import 'app_shell.dart';
import 'theme.dart';
import 'widgets.dart';

class WxlikeMobileApp extends StatefulWidget {
  const WxlikeMobileApp({
    super.key,
    required this.account,
    required this.session,
    required this.messaging,
    required this.platform,
    required this.push,
    required this.lifecycle,
    required this.secrets,
    this.identity = const UnavailableIdentityPort(),
    this.attachments = const UnavailableAttachmentPort(),
    this.mediaView = const UnavailableMediaViewPort(),
    this.redPackets = const UnavailableRedPacketComposerPort(),
    this.entries = const UnavailableComposerEntryPort(),
    this.actions = const UnavailableMessageActionsPort(),
    this.relations = const UnavailableRelationsPort(),
    this.deepLinks,
    this.discoverBuilder,
    this.contactsBuilder,
    this.onSwitchServer,
    this.qrLoginService,
  });

  final AccountPort account;
  final SessionInfo session;
  final MessagingPort messaging;
  final PlatformPort platform;
  final PushPort push;
  final LifecyclePort lifecycle;
  final SecretStore secrets;
  final IdentityPort identity;
  final AttachmentPort attachments;

  /// 已接收图片消息的读取端口；默认明确未接线，不渲染假图。
  final MediaViewPort mediaView;
  final RedPacketComposerPort redPackets;
  final ComposerEntryPort entries;
  final MessageActionsPort actions;
  final RelationsPort relations;
  final Stream<Uri>? deepLinks;
  final WidgetBuilder? discoverBuilder;

  /// G12-04 接入前由调用方注入；为空时显示明确的阻塞原因。
  final WidgetBuilder? contactsBuilder;
  final Future<AccountPort> Function(String base)? onSwitchServer;

  /// PKCE 发起端扫码登录的 FFI 服务；为空时登录页不显示"扫码登录"入口。
  final WxlikeService? qrLoginService;

  @override
  State<WxlikeMobileApp> createState() => _WxlikeMobileAppState();
}

class _WxlikeMobileAppState extends State<WxlikeMobileApp> {
  final _shellKey = GlobalKey<AppShellState>();
  final _messengerKey = GlobalKey<ScaffoldMessengerState>();
  final _drafts = DraftStore();

  late AppLockController _lock;
  StreamSubscription<Uri>? _linkSub;
  SessionInfo? _session;
  ConversationsController? _conversations;
  late final ContactsController _contacts = ContactsController(port: widget.relations);
  Uri? _pendingLink;
  bool _pushSynced = false;
  bool _lockReady = false;

  @override
  void initState() {
    super.initState();
    _drafts.load();
    _linkSub = widget.deepLinks?.listen((uri) {
      final shell = _shellKey.currentState;
      if (shell != null) {
        shell.handleDeepLink(uri);
      } else {
        _onDeepLinkBeforeLogin(uri);
      }
    });
    _session = widget.session.signedIn ? widget.session : null;
    _lock = AppLockController(secrets: widget.secrets);
    _lock.addListener(_onLockChanged);
    // H-24：先恢复应用锁，再决定是否挂会话/联网。旧实现这里直接
    // `..restore()`（不 await）并立刻 `_mountConversations()`，Keystore 慢时
    // 会在锁状态未知前把缓存消息和轮询放出去。
    _restoreLock();
  }

  Future<void> _restoreLock() async {
    await _lock.restore();
    if (!mounted) return;
    setState(() => _lockReady = true);
    if (_session != null && !_lock.locked) _afterUnlock();
  }

  void _onLockChanged() {
    if (!mounted || !_lockReady) return;
    if (_lock.locked) {
      // 锁上时把 AppShell 从树上拿掉，并释放会话控制器，停掉轮询/订阅。
      final old = _conversations;
      _conversations = null;
      if (old != null) {
        WidgetsBinding.instance.addPostFrameCallback((_) => old.dispose());
      }
      setState(() {});
      return;
    }
    if (_session != null) _afterUnlock();
    setState(() {});
  }

  void _afterUnlock() {
    if (_conversations == null) _mountConversations();
    _syncPush();
  }

  @override
  void dispose() {
    _linkSub?.cancel();
    _conversations?.dispose();
    _contacts.dispose();
    _drafts.dispose();
    _lock.dispose();
    super.dispose();
  }

  void _mountConversations() {
    _conversations?.dispose();
    _conversations = ConversationsController(port: widget.messaging);
  }

  Future<void> _onSignedIn(SessionInfo session) async {
    setState(() {
      _session = session;
      _mountConversations();
    });
    await _syncPush();
    final pending = _pendingLink;
    _pendingLink = null;
    if (pending != null) {
      WidgetsBinding.instance.addPostFrameCallback((_) => _shellKey.currentState?.handleDeepLink(pending));
    }
  }

  Future<void> _onSignOut() async {
    try {
      await widget.push.revoke();
    } catch (_) {
      // 撤销失败不能让退出登录卡住；Rust 侧仍会清掉本机会话。
    }
    await widget.account.logout();
    if (!mounted) return;
    final oldConversations = _conversations;
    setState(() {
      _session = null;
      _conversations = null;
      _pushSynced = false;
    });
    // 页面已不再持有控制器；等壳从树上移除后再释放订阅。
    WidgetsBinding.instance.addPostFrameCallback((_) => oldConversations?.dispose());
  }

  Future<void> _syncPush() async {
    if (_pushSynced) return;
    try {
      final token = await widget.push.token();
      if (token == null) return;
      await widget.account.registerPushToken(token.platform, token.token);
      _pushSynced = true;
    } catch (error) {
      if (!mounted) return;
      _notifyUser('推送登记失败：${asG12Failure(error, operation: '登记推送').displayText}');
    }
  }

  void _onDeepLinkBeforeLogin(Uri uri) {
    // 认得的两类都暂存：`wxlike://…` 与桌面二维码原文 `wxlike-qr://…`。
    // 提示文案不带链接内容——后者里面就是 secret。
    if (!DeepLink.parse(uri).isKnown) return;
    _pendingLink = uri;
    _notifyUser('请先登录后再打开这个登录码');
  }

  /// 弹全局 snackbar。MaterialApp 首帧之前（冷启动带着会话直奔 [_syncPush]）
  /// messenger 还不存在：等一帧再弹，别把提示静默吞掉。
  void _notifyUser(String message) {
    final messenger = _messengerKey.currentState;
    if (messenger != null) {
      messenger.showSnackBar(SnackBar(content: Text(message)));
      return;
    }
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted) return;
      _messengerKey.currentState?.showSnackBar(SnackBar(content: Text(message)));
    });
  }

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      title: 'wxlike',
      debugShowCheckedModeBanner: false,
      scaffoldMessengerKey: _messengerKey,
      theme: WxTheme.light(),
      darkTheme: WxTheme.dark(),
      themeMode: ThemeMode.system,
      home: _home(_session),
    );
  }

  Widget _home(SessionInfo? session) {
    if (!_lockReady) {
      return const Scaffold(body: Center(child: CircularProgressIndicator()));
    }
    if (session == null) return _login();
    if (_lock.locked) {
      return Scaffold(body: AppLockScreen(lock: _lock, onSignOut: _onSignOut));
    }
    return _shell(session);
  }

  Widget _login() {
    return LoginPage(
      identity: widget.identity,
      account: widget.account,
      secrets: widget.secrets,
      onSignedIn: _onSignedIn,
      onSwitchServer: widget.onSwitchServer,
      qrInitiator: widget.qrLoginService,
      onOpenQrApproval: (challengeId) => _onDeepLinkBeforeLogin(
        Uri.parse('wxlike://qr/$challengeId'),
      ),
    );
  }

  Widget _shell(SessionInfo session) {
    final conversations = _conversations!;
    return AppShell(
      key: _shellKey,
      lock: _lock,
      lifecycle: widget.lifecycle,
      onSignOut: _onSignOut,
      deepLinks: null,
      onResumed: () => conversations.setForeground(true),
      onPaused: () {
        conversations.setForeground(false);
        _drafts.flush();
      },
      chatPageBuilder: (context, conv) => _timeline(conv),
      qrApprovalPageBuilder: (context, qrTarget) => QrApprovalPage(
        identity: widget.identity,
        challengeId: qrTarget.challengeId,
        secret: qrTarget.secret,
        session: session,
      ),
      tabs: [
        ShellTabSpec(
          label: '微信',
          icon: Icons.chat_bubble_outline,
          selectedIcon: Icons.chat_bubble,
          builder: (context) => ConversationsPage(
            controller: conversations,
            drafts: _drafts,
            onOpenChat: (row) => Navigator.of(context).push(
              MaterialPageRoute<void>(builder: (_) => _timeline(row.conv, title: row.title, isGroup: row.kind == 'group')),
            ),
            onOpenScan: () => Navigator.of(context).push(
              // 手机端的扫码入口就是"扫码登录"：载荷解析通过后才会进确认页，
              // 而确认页用的正是组合根注入进来的 [IdentityPort]（见 ProductionRoot）。
              MaterialPageRoute<void>(
                builder: (_) => QrScanLoginPage(identity: widget.identity, session: session),
              ),
            ),
          ),
        ),
        ShellTabSpec(
          label: '通讯录',
          icon: Icons.contacts_outlined,
          selectedIcon: Icons.contacts,
          builder: widget.contactsBuilder ??
          (context) => ContactsPage(
                controller: _contacts,
                onOpenProfile: (userId) => Navigator.of(context).push(
                  MaterialPageRoute<void>(
                    builder: (_) => ContactProfilePage(port: widget.relations, userId: userId),
                  ),
                ),
                onOpenGroup: (groupId) => Navigator.of(context).push(
                  MaterialPageRoute<void>(
                    builder: (_) => GroupPage(port: widget.relations, groupId: groupId),
                  ),
                ),
                onOpenChat: (contact) => Navigator.of(context).push(
                  MaterialPageRoute<void>(
                    builder: (_) => _timeline(contact.userId, title: contact.title),
                  ),
                ),
              ),
        ),
        ShellTabSpec(
          label: '发现',
          icon: Icons.explore_outlined,
          selectedIcon: Icons.explore,
          builder: widget.discoverBuilder ?? _blockedDiscover,
        ),
        ShellTabSpec(
          label: '我',
          icon: Icons.person_outline,
          selectedIcon: Icons.person,
          builder: (context) => AccountPage(
            account: widget.account,
            session: session,
            lock: _lock,
            push: widget.push,
            onSignOut: _onSignOut,
          ),
        ),
      ],
    );
  }

  Widget _timeline(String conv, {String title = '会话', bool isGroup = false}) {
    // TimelineController 必须每个路由只建一次：路由 builder 每次重建都会
    // 重新执行，直接在 builder 里 new 一个控制器会丢消息状态、漏掉订阅，
    // 还把旧控制器变成没人 dispose 的死对象。
    return _TimelineScreen(
      port: widget.messaging,
      conv: conv,
      pageBuilder: (controller) => TimelinePage(
        controller: controller,
        drafts: _drafts,
        platform: widget.platform,
        attachments: widget.attachments,
        mediaView: widget.mediaView,
        redPackets: widget.redPackets,
        entries: widget.entries,
        actions: widget.actions,
        lifecycle: widget.lifecycle,
        networkStatus: widget.platform.networkStatus(),
        title: title,
        isGroup: isGroup,
      ),
    );
  }

  Widget _blockedDiscover(BuildContext context) {
    return const G12BlockedState(
      title: '发现',
      reason: '朋友圈、视频与小程序页由 G13 提供，本壳只负责路由槽位。',
    );
  }
}

/// 让 [TimelineController] 的生命周期对齐路由（而不是对齐某一次 build）：
/// 控制器在 initState 里创建一次，由 [TimelinePage] 负责释放。
class _TimelineScreen extends StatefulWidget {
  const _TimelineScreen({
    required this.port,
    required this.conv,
    required this.pageBuilder,
  });

  final MessagingPort port;
  final String conv;
  final TimelinePage Function(TimelineController controller) pageBuilder;

  @override
  State<_TimelineScreen> createState() => _TimelineScreenState();
}

class _TimelineScreenState extends State<_TimelineScreen> {
  late final TimelineController _controller = TimelineController(
    port: widget.port,
    conv: widget.conv,
  );

  @override
  Widget build(BuildContext context) => widget.pageBuilder(_controller);
}
