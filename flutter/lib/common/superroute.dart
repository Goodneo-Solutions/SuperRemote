// SuperRemote: the sign-in provider in the interface (docs/DESIGN.md §4.2, SRM19).
//
// Signing in with a Superroute account, the machines that account reaches, this machine's
// registration (the pairing code a signed-in account claims), and opening a session with a
// grant: the provider says who may open what, the device checks the grant, and nothing here
// decides anything.

import 'dart:async';
import 'dart:convert';

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:get/get.dart';
import 'package:http/http.dart' as http;

import '../common.dart';
import '../models/platform_model.dart';
import 'superremote_help.dart';

const String kSuperrouteDefaultApi = 'https://api.superroute.ca';
const String _kOptionApi = 'provider-api';
const String _kOptionPairingCode = 'provider-pairing-code';
const String _kOptionBound = 'provider-bound';
const String _kLocalToken = 'provider-token';
const String _kLocalName = 'provider-account-name';
const String _kLocalEmail = 'provider-account-email';
const String _kLocalGrantPrefix = 'provider-grant-';
const String _kLocalShortcuts = 'provider-terminal-shortcuts';
const String kLocalTerminalCommandPrefix = 'provider-terminal-command-';

/// A machine the signed-in account reaches, as the provider lists it.
class SuperrouteDevice {
  final int id;
  final String remoteId;
  final String name;
  final String platform;
  final String? status;
  final bool installed;
  final int? customerId;
  final bool? clientAccessAllowed;
  final bool passwordAccessAllowed;

  SuperrouteDevice.fromJson(Map<String, dynamic> j)
      : id = (j['id'] as num).toInt(),
        remoteId = (j['remote_id'] ?? '').toString(),
        name = (j['name'] ?? '').toString(),
        platform = (j['platform'] ?? '').toString(),
        status = j['status']?.toString(),
        installed = j['installed'] != false,
        customerId = (j['customer_id'] as num?)?.toInt(),
        clientAccessAllowed = j['client_access_allowed'] as bool?,
        passwordAccessAllowed = j['password_access_allowed'] == true;

  /// A session can be opened only once the device has announced its ID.
  bool get reachable => remoteId.isNotEmpty;
}

/// A command a terminal session starts with, for example "Claude Code" → `claude`.
class TerminalShortcut {
  final String name;
  final String command;
  const TerminalShortcut(this.name, this.command);

  Map<String, String> toJson() => {'name': name, 'command': command};

  static const List<TerminalShortcut> defaults = [
    TerminalShortcut('Claude Code', 'claude'),
  ];

  static List<TerminalShortcut> load() {
    final raw = bind.mainGetLocalOption(key: _kLocalShortcuts);
    if (raw.isEmpty) return defaults;
    try {
      return (jsonDecode(raw) as List)
          .map((e) => TerminalShortcut(
              (e['name'] ?? '').toString(), (e['command'] ?? '').toString()))
          .where((s) => s.name.isNotEmpty && s.command.isNotEmpty)
          .toList();
    } catch (_) {
      return defaults;
    }
  }

  static Future<void> save(List<TerminalShortcut> shortcuts) =>
      bind.mainSetLocalOption(
          key: _kLocalShortcuts,
          value: jsonEncode(shortcuts.map((s) => s.toJson()).toList()));
}

/// A help request the signed-in person may answer (docs/DESIGN.md §3.8, the provider's
/// `GET /api/v1/remote-help/requests`).
class HelpRequest {
  final String id;
  final String visitor;
  final String status;
  final String level;
  final String openedAt;

  /// The visitor's device has claimed full control: Connect can ask for a help grant.
  final bool claimed;

  HelpRequest.fromJson(Map<String, dynamic> j)
      : id = (j['request'] ?? j['public_id'] ?? j['id'] ?? '').toString(),
        visitor = (j['visitor_name'] ?? j['name'] ?? '').toString(),
        status = (j['status'] ?? '').toString(),
        level = (j['level'] ?? '').toString(),
        openedAt = (j['opened_at'] ?? '').toString(),
        claimed = j['control_ready'] == true ||
            j['claimed'] == true ||
            j['device_claimed'] == true;
}

/// What the provider answered: a body, or the refusal to show.
class SuperrouteResult {
  final Map<String, dynamic>? body;
  final String? error;
  const SuperrouteResult.ok(this.body) : error = null;
  const SuperrouteResult.refused(this.error) : body = null;
  bool get ok => error == null;
}

class SuperrouteAccount {
  SuperrouteAccount._();
  static final SuperrouteAccount instance = SuperrouteAccount._();

  final RxString name = ''.obs;
  final RxString email = ''.obs;
  final RxBool signedIn = false.obs;
  final RxList<SuperrouteDevice> devices = <SuperrouteDevice>[].obs;
  final RxBool loading = false.obs;

  /// SuperRemote (SRM35): the provider answers the help list for this person. The list is shown
  /// only then.
  final RxBool helpOffered = false.obs;
  final RxList<HelpRequest> helpRequests = <HelpRequest>[].obs;

  // A sign-in that is not remembered lives here only: nothing of it is written to this
  // machine, and it ends when the app is closed.
  String _sessionToken = '';
  String _sessionName = '';
  String _sessionEmail = '';

  String get _token => _sessionToken.isNotEmpty
      ? _sessionToken
      : bind.mainGetLocalOption(key: _kLocalToken);

  String get api {
    final configured = bind.mainGetOptionSync(key: _kOptionApi);
    final base = configured.isEmpty ? kSuperrouteDefaultApi : configured;
    return base.endsWith('/') ? base.substring(0, base.length - 1) : base;
  }

  /// This machine's registration, as its service reports it.
  static String get pairingCode =>
      bind.mainGetOptionSync(key: _kOptionPairingCode);
  static bool get bound => bind.mainGetOptionSync(key: _kOptionBound) == 'Y';

  void restore() {
    signedIn.value = _token.isNotEmpty;
    if (_sessionToken.isNotEmpty) {
      name.value = _sessionName;
      email.value = _sessionEmail;
      return;
    }
    name.value = bind.mainGetLocalOption(key: _kLocalName);
    email.value = bind.mainGetLocalOption(key: _kLocalEmail);
  }

  Future<SuperrouteResult> _call(String method, String path,
      {Map<String, dynamic>? body, bool authorized = true}) async {
    final headers = <String, String>{
      'Accept': 'application/json',
      'Content-Type': 'application/json',
      if (authorized) 'Authorization': 'Bearer $_token',
    };
    try {
      final request = http.Request(method, Uri.parse('$api$path'))
        ..headers.addAll(headers);
      if (body != null) request.body = jsonEncode(body);
      final response = await http.Response.fromStream(
          await request.send().timeout(const Duration(seconds: 20)));
      Map<String, dynamic> decoded = {};
      try {
        final parsed = jsonDecode(utf8.decode(response.bodyBytes));
        if (parsed is Map<String, dynamic>) decoded = parsed;
      } catch (_) {}
      if (response.statusCode == 401 && authorized) {
        await signOut();
        return SuperrouteResult.refused(translate('Please sign in again'));
      }
      if (response.statusCode >= 200 &&
          response.statusCode < 300 &&
          decoded['result'] != false) {
        return SuperrouteResult.ok(decoded);
      }
      final message = (decoded['message'] ?? '').toString();
      return SuperrouteResult.refused(message.isNotEmpty
          ? message
          : '${translate('Failed')} (${response.statusCode})');
    } on TimeoutException {
      return SuperrouteResult.refused(translate('Timeout'));
    } catch (e) {
      return SuperrouteResult.refused(e.toString());
    }
  }

  /// `remember` keeps the sign-in on this machine until Sign out; without it the sign-in ends
  /// when the app is closed.
  Future<String?> signIn(String emailText, String password,
      {bool remember = true}) async {
    final result = await _call('POST', '/api/v1/user/login',
        authorized: false,
        body: {
          'email': emailText.trim(),
          'password': password,
          // Superroute signs this app's token with ML-DSA-65.
          'token_alg': 'ML-DSA-65',
        });
    final token = result.body?['access_token']?.toString() ?? '';
    if (!result.ok || token.isEmpty) {
      return result.error ?? translate('Wrong credentials');
    }
    final accountName = (result.body?['name'] ?? '').toString();
    final accountEmail = (result.body?['email'] ?? emailText.trim()).toString();
    _sessionToken = remember ? '' : token;
    _sessionName = remember ? '' : accountName;
    _sessionEmail = remember ? '' : accountEmail;
    await bind.mainSetLocalOption(
        key: _kLocalToken, value: remember ? token : '');
    await bind.mainSetLocalOption(
        key: _kLocalName, value: remember ? accountName : '');
    await bind.mainSetLocalOption(
        key: _kLocalEmail, value: remember ? accountEmail : '');
    restore();
    return null;
  }

  Future<void> signOut() async {
    _sessionToken = '';
    _sessionName = '';
    _sessionEmail = '';
    for (final key in [_kLocalToken, _kLocalName, _kLocalEmail]) {
      await bind.mainSetLocalOption(key: key, value: '');
    }
    devices.clear();
    helpOffered.value = false;
    helpRequests.clear();
    restore();
  }

  Future<String?> loadDevices() async {
    loading.value = true;
    final result = await _call('GET', '/api/v1/remote-devices');
    loading.value = false;
    if (!result.ok) return result.error;
    devices.value = ((result.body?['devices'] as List?) ?? [])
        .whereType<Map<String, dynamic>>()
        .map(SuperrouteDevice.fromJson)
        .toList();
    unawaited(loadHelpRequests());
    return null;
  }

  static Map<String, dynamic> _data(Map<String, dynamic>? body) {
    final data = body?['data'];
    return data is Map<String, dynamic> ? data : (body ?? {});
  }

  /// SuperRemote (SRM35): the open help requests this person may answer. A provider that does not
  /// answer the call offers no help list: nothing of it is shown, and nothing is said.
  Future<String?> loadHelpRequests() async {
    if (!signedIn.value) return null;
    final result = await _call('GET', '/api/v1/remote-help/requests');
    if (!result.ok) {
      helpOffered.value = false;
      helpRequests.clear();
      return result.error;
    }
    final data = _data(result.body);
    final list = data['requests'] ?? result.body?['requests'] ?? result.body?['data'];
    helpRequests.value = ((list is List) ? list : [])
        .whereType<Map<String, dynamic>>()
        .map(HelpRequest.fromJson)
        .where((r) => r.id.isNotEmpty)
        .toList();
    helpOffered.value = true;
    return null;
  }

  /// Joins a help request as this person (the provider counts them in it).
  Future<String?> joinHelp(HelpRequest request) async {
    final result = await _call(
        'POST', '/api/v1/remote-help/requests/${Uri.encodeComponent(request.id)}/join');
    return result.ok ? null : result.error;
  }

  /// Sends a message to the visitor through the provider (it keeps it with the request).
  Future<String?> sendHelpMessage(HelpRequest request, String text) async {
    final id =
        '${DateTime.now().microsecondsSinceEpoch.toRadixString(36)}-${request.id.hashCode.toRadixString(36)}';
    final result = await _call('POST',
        '/api/v1/remote-help/requests/${Uri.encodeComponent(request.id)}/messages',
        body: {'id': id, 'text': text});
    return result.ok ? null : result.error;
  }

  /// Asks the provider for a help grant for the visitor's device and opens an ordinary session
  /// with it. The device still accepts it by hand.
  Future<String?> connectHelp(BuildContext context, HelpRequest request) async {
    final result = await _call('POST',
        '/api/v1/remote-help/requests/${Uri.encodeComponent(request.id)}/control');
    if (!result.ok) return result.error;
    final data = _data(result.body);
    final grant = (data['grant'] ?? '').toString();
    if (grant.isEmpty) return translate('help-not-claimed-tip');
    var remoteId = (data['remote_id'] ?? '').toString();
    if (remoteId.isEmpty) {
      remoteId = bind.mainHelpGrantRemoteId(grant: grant);
    }
    if (remoteId.isEmpty) return translate('Failed');
    await bind.mainSetLocalOption(
        key: '$_kLocalGrantPrefix$remoteId', value: grant);
    if (context.mounted) connect(context, remoteId);
    return null;
  }

  /// Binds the machine that shows `code` to the signed-in account's business.
  Future<String?> claim(String code) async {
    final result = await _call('POST', '/api/v1/remote-devices/claim',
        body: {'pairing_code': code.trim()});
    if (!result.ok) return result.error;
    await loadDevices();
    return null;
  }

  /// The drives mounted now: remote ID to where the drive is on this machine.
  final ValueNotifier<Map<String, String>> drives = ValueNotifier({});

  /// Reads the mounted drives again. A drive goes away by itself when its session ends.
  void loadDrives() {
    final found = <String, String>{};
    try {
      for (final drive in jsonDecode(bind.mainDriveList()) as List) {
        found[drive['id'].toString()] = drive['place'].toString();
      }
    } catch (_) {}
    if (!mapEquals(found, drives.value)) drives.value = found;
    final offered = <String, String>{};
    try {
      for (final offer in jsonDecode(bind.mainDriveOffers()) as List) {
        offered[offer['id'].toString()] = offer['folder'].toString();
      }
    } catch (_) {}
    if (!mapEquals(offered, offers.value)) offers.value = offered;
  }

  /// The folders of this machine offered to devices now: remote ID to the folder. An offer
  /// goes away by itself when its session ends.
  final ValueNotifier<Map<String, String>> offers = ValueNotifier({});

  /// Offers a folder of this machine to a device, which mounts it as a drive of its own. The
  /// session behind it is opened with a grant, as a desktop is.
  Future<String?> offerFolder(
      SuperrouteDevice device, String folder, bool readOnly) async {
    final result = await _call(
        'POST', '/api/v1/remote-devices/${device.id}/grants',
        body: {'purpose': 'desktop'});
    final grant = result.body?['grant']?.toString() ?? '';
    if (!result.ok || grant.isEmpty) {
      return result.error ?? translate('Failed');
    }
    await bind.mainSetLocalOption(
        key: '$_kLocalGrantPrefix${device.remoteId}', value: grant);
    Map answer = {};
    try {
      answer = jsonDecode(await bind.mainDriveOffer(
          id: device.remoteId, folder: folder, readOnly: readOnly)) as Map;
    } catch (_) {}
    loadDrives();
    if ((answer['place']?.toString() ?? '').isEmpty) {
      return translate(answer['error']?.toString() ?? 'Failed');
    }
    return null;
  }

  Future<String?> withdrawFolder(SuperrouteDevice device) async {
    await bind.mainDriveWithdraw(id: device.remoteId);
    loadDrives();
    return null;
  }

  /// Mounts a device's files as a drive of this machine and shows it. The session behind the
  /// drive is opened with a grant, as a desktop is.
  Future<String?> mapDrive(SuperrouteDevice device) async {
    final result = await _call(
        'POST', '/api/v1/remote-devices/${device.id}/grants',
        body: {'purpose': 'desktop'});
    final grant = result.body?['grant']?.toString() ?? '';
    if (!result.ok || grant.isEmpty) {
      return result.error ?? translate('Failed');
    }
    await bind.mainSetLocalOption(
        key: '$_kLocalGrantPrefix${device.remoteId}', value: grant);
    Map answer = {};
    try {
      answer = jsonDecode(await bind.mainDriveMap(id: device.remoteId)) as Map;
    } catch (_) {}
    loadDrives();
    final place = answer['place']?.toString() ?? '';
    if (place.isEmpty) {
      return translate(answer['error']?.toString() ?? 'Failed');
    }
    await showDrive(device, place);
    return null;
  }

  /// The same for a device reached by its ID, with no account: the session logs in with the
  /// password this machine remembers for the device, or waits for the person at the device.
  Future<String?> mapDriveById(String id) async {
    Map answer = {};
    try {
      answer = jsonDecode(await bind.mainDriveMap(id: id)) as Map;
    } catch (_) {}
    loadDrives();
    final place = answer['place']?.toString() ?? '';
    if (place.isEmpty) {
      return translate(answer['error']?.toString() ?? 'Failed');
    }
    if (isAndroid) {
      final shown = await gFFI.invokeMethod('drive_show', id);
      if (!shown) showToast(translate('drive-files-app-tip'));
    } else {
      await bind.mainDriveShow(place: place);
    }
    return null;
  }

  Future<void> unmapDriveById(String id) async {
    await bind.mainDriveUnmap(id: id);
    if (isAndroid) await gFFI.invokeMethod('drive_roots_changed');
    loadDrives();
  }

  Future<String?> offerFolderById(String id, String folder, bool readOnly) async {
    Map answer = {};
    try {
      answer = jsonDecode(await bind.mainDriveOffer(
          id: id, folder: folder, readOnly: readOnly)) as Map;
    } catch (_) {}
    loadDrives();
    if ((answer['place']?.toString() ?? '').isEmpty) {
      return translate(answer['error']?.toString() ?? 'Failed');
    }
    return null;
  }

  Future<void> withdrawFolderById(String id) async {
    await bind.mainDriveWithdraw(id: id);
    loadDrives();
  }

  /// Shows a mounted drive in the system's file browser. Android mounts nothing: the device
  /// is a place in its Files app, which is opened there.
  Future<void> showDrive(SuperrouteDevice device, String place) async {
    if (isAndroid) {
      final shown = await gFFI.invokeMethod('drive_show', device.remoteId);
      if (!shown) showToast(translate('drive-files-app-tip'));
    } else {
      await bind.mainDriveShow(place: place);
    }
  }

  Future<String?> unmapDrive(SuperrouteDevice device) async {
    await bind.mainDriveUnmap(id: device.remoteId);
    if (isAndroid) await gFFI.invokeMethod('drive_roots_changed');
    loadDrives();
    return null;
  }

  /// A grant for one more desktop session to a device that has a session open already (a
  /// session of one of its windows). A grant opens one session, so the new session needs its
  /// own; it is asked for as [open] asks, and left where the new session's login picks it up.
  ///
  /// Null when the grant is there, and also when none is to be asked for: nobody is signed
  /// in, or the device is not one of the account's - such a session opens as any other does,
  /// with a password or accepted at the device. The provider's refusal otherwise.
  Future<String?> grantForSession(String remoteId) async {
    if (!signedIn.value || remoteId.isEmpty) return null;
    SuperrouteDevice? find() {
      for (final d in devices) {
        if (d.remoteId == remoteId) return d;
      }
      return null;
    }

    var device = find();
    if (device == null && devices.isEmpty) {
      await loadDevices();
      device = find();
    }
    if (device == null) return null;
    final result = await _call(
        'POST', '/api/v1/remote-devices/${device.id}/grants',
        body: {'purpose': 'desktop'});
    final grant = result.body?['grant']?.toString() ?? '';
    if (!result.ok || grant.isEmpty) {
      return result.error ?? translate('Failed');
    }
    await bind.mainSetLocalOption(
        key: '$_kLocalGrantPrefix${device.remoteId}', value: grant);
    return null;
  }

  /// Asks the provider for a grant and opens the session with it. The grant is left where the
  /// session's login request picks it up, once.
  Future<String?> open(BuildContext context, SuperrouteDevice device,
      {TerminalShortcut? shortcut, bool terminal = false}) async {
    final isTerminal = terminal || shortcut != null;
    final result = await _call(
        'POST', '/api/v1/remote-devices/${device.id}/grants',
        body: {'purpose': isTerminal ? 'terminal' : 'desktop'});
    final grant = result.body?['grant']?.toString() ?? '';
    if (!result.ok || grant.isEmpty) {
      return result.error ?? translate('Failed');
    }
    await bind.mainSetLocalOption(
        key: '$_kLocalGrantPrefix${device.remoteId}', value: grant);
    await bind.mainSetLocalOption(
        key: '$kLocalTerminalCommandPrefix${device.remoteId}',
        value: shortcut?.command ?? '');
    if (context.mounted) {
      connect(context, device.remoteId, isTerminal: isTerminal);
    }
    return null;
  }
}

/// The sign-in form's choice to stay signed in after the app is closed.
class SuperrouteRememberBox extends StatelessWidget {
  final bool value;
  final ValueChanged<bool> onChanged;
  const SuperrouteRememberBox(
      {Key? key, required this.value, required this.onChanged})
      : super(key: key);

  @override
  Widget build(BuildContext context) {
    return InkWell(
      borderRadius: BorderRadius.circular(6),
      onTap: () => onChanged(!value),
      child: Padding(
        padding: const EdgeInsets.symmetric(vertical: 4),
        child: Row(
          children: [
            SizedBox(
              width: 24,
              height: 24,
              child: Checkbox(
                value: value,
                activeColor: const Color(0xFF1A55C6),
                onChanged: (v) => onChanged(v ?? false),
              ),
            ),
            const SizedBox(width: 8),
            Flexible(
              child: Text(translate('Stay signed in'),
                  style: const TextStyle(fontSize: 13)),
            ),
          ],
        ),
      ),
    );
  }
}

/// The command a terminal session to `peerId` starts with, once. Empty: none.
String takeTerminalStartCommand(String peerId) {
  final key = '$kLocalTerminalCommandPrefix$peerId';
  final command = bind.mainGetLocalOption(key: key);
  if (command.isNotEmpty) {
    bind.mainSetLocalOption(key: key, value: '');
  }
  return command;
}

/// This machine's registration and the way to the account's machines, for the home page.
class SuperrouteCard extends StatefulWidget {
  const SuperrouteCard({Key? key}) : super(key: key);

  @override
  State<SuperrouteCard> createState() => _SuperrouteCardState();
}

class _SuperrouteCardState extends State<SuperrouteCard> {
  Timer? _timer;
  String _code = '';
  bool _bound = false;

  @override
  void initState() {
    super.initState();
    SuperrouteAccount.instance.restore();
    _read();
    // The registration is the service's; it is read, as the one-time password is.
    _timer = Timer.periodic(const Duration(seconds: 3), (_) => _read());
  }

  void _read() {
    final code = SuperrouteAccount.pairingCode;
    final bound = SuperrouteAccount.bound;
    if (code != _code || bound != _bound) {
      setState(() {
        _code = code;
        _bound = bound;
      });
    }
  }

  @override
  void dispose() {
    _timer?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final textColor = Theme.of(context).textTheme.titleLarge?.color;
    final account = SuperrouteAccount.instance;
    return Container(
      margin: const EdgeInsets.only(left: 20, right: 16, top: 6, bottom: 13),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Container(width: 2, height: 62, color: const Color(0xFF1A55C6)),
          Expanded(
            child: Padding(
              padding: const EdgeInsets.only(left: 7),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text('Superroute',
                      style: TextStyle(
                          fontSize: 14, color: textColor?.withOpacity(0.5))),
                  const SizedBox(height: 2),
                  if (_bound)
                    Text(translate('This device is registered'),
                        style: const TextStyle(fontSize: 13))
                  else if (_code.isNotEmpty)
                    GestureDetector(
                      onDoubleTap: () {
                        Clipboard.setData(ClipboardData(text: _code));
                        showToast(translate('Copied'));
                      },
                      child: Tooltip(
                        message: translate('Pairing code'),
                        child: Text(
                            '${_code.substring(0, _code.length ~/ 2)}-${_code.substring(_code.length ~/ 2)}',
                            style: const TextStyle(
                                fontSize: 18, letterSpacing: 1.5)),
                      ),
                    )
                  else
                    Text(translate('Not registered'),
                        style: const TextStyle(fontSize: 13)),
                  const SizedBox(height: 4),
                  Obx(() => InkWell(
                        onTap: () => showSuperrouteDialog(),
                        child: Text(
                          account.signedIn.value
                              ? translate('My machines')
                              : translate('Sign in'),
                          style: const TextStyle(
                              fontSize: 13,
                              color: Color(0xFF1A55C6),
                              decoration: TextDecoration.underline),
                        ),
                      )),
                ],
              ),
            ),
          ),
        ],
      ),
    );
  }
}

/// Signing in, and then the account's machines.
void showSuperrouteDialog() {
  final account = SuperrouteAccount.instance;
  account.restore();
  final emailController = TextEditingController(text: account.email.value);
  final passwordController = TextEditingController();
  final codeController = TextEditingController();
  String message = '';
  bool busy = false;
  bool asked = false;
  bool remember = true;

  gFFI.dialogManager.show((setState, close, context) {
    Future<void> run(Future<String?> Function() action) async {
      setState(() {
        busy = true;
        message = '';
      });
      final error = await action();
      setState(() {
        busy = false;
        message = error ?? '';
      });
    }

    if (account.signedIn.value && !asked) {
      asked = true;
      Future.microtask(() => run(account.loadDevices));
    }

    Widget signInForm() => Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            TextField(
              controller: emailController,
              keyboardType: TextInputType.emailAddress,
              autofocus: emailController.text.isEmpty,
              decoration: InputDecoration(labelText: translate('Email')),
            ),
            const SizedBox(height: 8),
            TextField(
              controller: passwordController,
              obscureText: true,
              autofocus: emailController.text.isNotEmpty,
              decoration: InputDecoration(labelText: translate('Password')),
            ),
            const SizedBox(height: 8),
            SuperrouteRememberBox(
                value: remember,
                onChanged: (v) => setState(() => remember = v)),
          ],
        );

    Widget deviceRow(SuperrouteDevice device) {
      final shortcuts = TerminalShortcut.load();
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: 4),
        child: Row(
          children: [
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(device.name, overflow: TextOverflow.ellipsis),
                  Text(
                    [
                      if (device.remoteId.isNotEmpty) device.remoteId,
                      if (device.platform.isNotEmpty) device.platform,
                      if (device.status != null) device.status!,
                    ].join(' · '),
                    style: TextStyle(
                        fontSize: 12,
                        color: Theme.of(context)
                            .textTheme
                            .bodySmall
                            ?.color
                            ?.withOpacity(0.6)),
                  ),
                ],
              ),
            ),
            TextButton(
              onPressed: busy || !device.reachable
                  ? null
                  : () => run(() async {
                        final error = await account.open(context, device);
                        if (error == null) close();
                        return error;
                      }),
              child: Text(translate('Connect')),
            ),
            PopupMenuButton<TerminalShortcut?>(
              enabled: !busy && device.reachable,
              tooltip: translate('Terminal'),
              icon: const Icon(Icons.terminal, size: 18),
              itemBuilder: (_) => [
                PopupMenuItem<TerminalShortcut?>(
                    value: null, child: Text(translate('Terminal'))),
                ...shortcuts.map((s) => PopupMenuItem<TerminalShortcut?>(
                    value: s, child: Text(s.name))),
              ],
              onSelected: (shortcut) => run(() async {
                final error = await account.open(context, device,
                    shortcut: shortcut, terminal: true);
                if (error == null) close();
                return error;
              }),
            ),
          ],
        ),
      );
    }

    Widget machines() => Obx(() => Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text('${account.name.value}  ${account.email.value}',
                style: const TextStyle(fontSize: 12)),
            const SizedBox(height: 8),
            if (account.devices.isEmpty && !busy)
              Text(translate('No machines')),
            ConstrainedBox(
              constraints: const BoxConstraints(maxHeight: 320),
              child: SingleChildScrollView(
                child: Column(
                    children: account.devices.map(deviceRow).toList()),
              ),
            ),
            // SuperRemote (SRM35): only while the provider answers the help list.
            if (account.helpOffered.value)
              TextButton.icon(
                onPressed: () {
                  close();
                  showHelpRequestsDialog();
                },
                icon: const Icon(Icons.support_agent_rounded, size: 18),
                label: Text(
                    '${translate('Help requests')} (${account.helpRequests.length})'),
              ),
            const Divider(),
            Row(
              children: [
                Expanded(
                  child: TextField(
                    controller: codeController,
                    decoration: InputDecoration(
                        labelText: translate('Pairing code'), isDense: true),
                  ),
                ),
                TextButton(
                  onPressed: busy
                      ? null
                      : () => run(() async {
                            final error =
                                await account.claim(codeController.text);
                            if (error == null) codeController.clear();
                            return error;
                          }),
                  child: Text(translate('Register')),
                ),
              ],
            ),
          ],
        ));

    return CustomAlertDialog(
      title: const Text('Superroute'),
      content: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Obx(() => account.signedIn.value ? machines() : signInForm()),
          if (message.isNotEmpty)
            Padding(
              padding: const EdgeInsets.only(top: 8),
              child: Text(message,
                  style: const TextStyle(color: Color(0xFFFD7E14))),
            ),
          if (busy) const LinearProgressIndicator().marginOnly(top: 8),
        ],
      ),
      actions: [
        Obx(() => account.signedIn.value
            ? dialogButton('Refresh',
                onPressed: busy ? null : () => run(account.loadDevices))
            : dialogButton('Sign in',
                onPressed: busy
                    ? null
                    : () => run(() => account
                            .signIn(emailController.text,
                                passwordController.text,
                                remember: remember)
                            .then((error) {
                          if (error == null) {
                            passwordController.clear();
                            return account.loadDevices();
                          }
                          return error;
                        })))),
        Obx(() => account.signedIn.value
            ? dialogButton('Sign out',
                isOutline: true,
                onPressed: busy
                    ? null
                    : () async {
                        await account.signOut();
                        setState(() => message = '');
                      })
            : const SizedBox.shrink()),
        dialogButton('Close', isOutline: true, onPressed: close),
      ],
      onCancel: close,
    );
  });
}
