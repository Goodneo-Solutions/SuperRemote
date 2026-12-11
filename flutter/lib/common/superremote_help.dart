// SuperRemote: help sessions in the app (docs/DESIGN.md §3.8, SRM35, phase 3).
//
// The visitor: a provider's page hands over `superremote://help/<request>?code=…&host=…`. After
// the person allows it, the app exchanges the one-time code with the provider at that host for
// a help grant naming this device, and the device runs one attended help session (the device's
// rules are in src/help.rs). Nothing of it is kept.
//
// Staff signed in with a provider that offers it: the open help requests, a message to the
// visitor, and Connect once the visitor's device has claimed full control.

import 'dart:async';
import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:get/get.dart';
import 'package:http/http.dart' as http;

import '../common.dart';
import '../models/platform_model.dart';
import 'help_control_link.dart';
import 'superroute.dart';

/// Full control of a help request from a staff app (`superremote://help-control/…`): signed in to
/// the same provider, the app asks for the help grant and connects, as Connect in its help list.
Future<void> openHelpControlLink(String link) async {
  final parsed = parseHelpControlLink(link);
  if (parsed == null) {
    showToast(translate('help-link-invalid-tip'));
    return;
  }
  final account = SuperrouteAccount.instance;
  if (!account.signedIn.value) {
    showToast(translate('help-control-sign-in-tip'));
    showSuperrouteDialog();
    return;
  }
  if (!helpControlHostMatches(parsed.host, account.api)) {
    showToast(translate('help-control-other-host-tip'));
    return;
  }
  final context = globalKey.currentContext;
  if (context == null) return;
  final error = await account.connectHelp(
      context, HelpRequest.fromJson({'request': parsed.request}));
  if (error != null) showToast(error);
}

/// Opens a help link. Called for `superremote://help/…` before any other handling of the link.
void openHelpLink(String link) {
  Map<String, dynamic> parsed = {};
  try {
    parsed = jsonDecode(bind.mainHelpParseLink(link: link));
  } catch (_) {}
  if (parsed['error'] != null || parsed['request'] == null) {
    showToast(translate('help-link-invalid-tip'));
    return;
  }
  final host = parsed['host'].toString();
  if (isIOS || isWeb) {
    // An iPhone or iPad cannot be controlled: help goes on in the browser.
    gFFI.dialogManager.show((setState, close, context) => CustomAlertDialog(
          title: Text(translate('Help session')),
          content: Text(translate('help-ios-tip')),
          actions: [dialogButton('OK', onPressed: close)],
          onSubmit: close,
          onCancel: close,
        ));
    return;
  }
  String message = '';
  bool busy = false;
  gFFI.dialogManager.show((setState, close, context) {
    Future<void> allow() async {
      setState(() {
        busy = true;
        message = '';
      });
      final result = await _claim(parsed);
      if (result.error != null) {
        setState(() {
          busy = false;
          message = result.error!;
        });
        return;
      }
      close();
      _showRunning(host, result.staff);
    }

    return CustomAlertDialog(
      title: Text(translate('Help session')),
      content: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(translate('help-allow-tip')),
          const SizedBox(height: 8),
          Text(host, style: const TextStyle(fontWeight: FontWeight.w600)),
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
        dialogButton('Allow', onPressed: busy ? null : allow),
        dialogButton('Cancel', isOutline: true, onPressed: busy ? null : close),
      ],
      onSubmit: busy ? null : allow,
      onCancel: close,
    );
  });
}

class _Claimed {
  final String? error;
  final List<String> staff;
  const _Claimed(this.error, [this.staff = const []]);
}

Map<String, dynamic> _decode(http.Response r) {
  try {
    final v = jsonDecode(utf8.decode(r.bodyBytes));
    if (v is Map<String, dynamic>) {
      final data = v['data'];
      if (data is Map<String, dynamic>) return {...v, ...data};
      return v;
    }
  } catch (_) {}
  return {};
}

String _refusal(http.Response r, Map<String, dynamic> body) {
  final text = (body['error_description'] ?? body['message'] ?? '').toString();
  return text.isNotEmpty ? text : '${translate('Failed')} (${r.statusCode})';
}

/// Exchanges the link's one-time code with the provider, then hands the answer to the part of
/// the app that answers connections, which checks the grant itself.
Future<_Claimed> _claim(Map<String, dynamic> link) async {
  final api = link['api'].toString();
  final device = jsonDecode(bind.mainHelpDevice()) as Map<String, dynamic>;
  try {
    final keyResponse = await http
        .get(Uri.parse('$api/api/v1/remote-devices/grant-key'),
            headers: {'Accept': 'application/json'})
        .timeout(const Duration(seconds: 20));
    final keyBody = _decode(keyResponse);
    final grantKey = (keyBody['public_key'] ?? '').toString();
    if (keyResponse.statusCode != 200 || grantKey.isEmpty) {
      return _Claimed(_refusal(keyResponse, keyBody));
    }
    final claimResponse = await http
        .post(Uri.parse('$api/api/v1/remote-help/control/claim'),
            headers: {
              'Accept': 'application/json',
              'Content-Type': 'application/json',
            },
            body: jsonEncode({
              'request': link['request'],
              'code': link['code'],
              'device_id': device['device_id'],
              'public_key': device['public_key'],
            }))
        .timeout(const Duration(seconds: 20));
    final claim = _decode(claimResponse);
    final grant = (claim['grant'] ?? '').toString();
    if (claimResponse.statusCode < 200 ||
        claimResponse.statusCode >= 300 ||
        claim['result'] == false ||
        grant.isEmpty) {
      return _Claimed(_refusal(claimResponse, claim));
    }
    final staff = ((claim['staff'] as List?) ?? [])
        .map((s) => s is Map ? (s['name'] ?? '').toString() : s.toString())
        .where((s) => s.isNotEmpty)
        .toList();
    final error = await bind.mainHelpStart(
        answer: jsonEncode({
      'request': link['request'],
      // The provider the link named, and whose key signs the grants: never another host.
      'host': link['host'],
      'grant_key': grantKey,
      'grant': grant,
      'staff': staff,
    }));
    if (error.isNotEmpty) {
      debugPrint('help session not started: $error');
      return _Claimed(translate('help-start-failed-tip'));
    }
    return _Claimed(null, staff);
  } on TimeoutException {
    return _Claimed(translate('Timeout'));
  } catch (e) {
    return _Claimed(e.toString());
  }
}

void _showRunning(String host, List<String> staff) {
  gFFI.dialogManager.show((setState, close, context) {
    void end() {
      bind.mainHelpEnd();
      close();
    }

    return CustomAlertDialog(
      title: Text(translate('Help session')),
      content: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(translate('help-waiting-tip')),
          const SizedBox(height: 8),
          Text(host, style: const TextStyle(fontWeight: FontWeight.w600)),
          if (staff.isNotEmpty) Text(staff.join(', ')),
        ],
      ),
      actions: [
        dialogButton('OK', onPressed: close),
        dialogButton('End help', isOutline: true, onPressed: end),
      ],
      onSubmit: close,
      onCancel: close,
    );
  });
}

/// The open help requests of the signed-in person, for the desktop's page and the phone's
/// dialog. Read again every 10 seconds while shown.
class HelpRequestsView extends StatefulWidget {
  final bool dense;
  const HelpRequestsView({Key? key, this.dense = false}) : super(key: key);

  @override
  State<HelpRequestsView> createState() => _HelpRequestsViewState();
}

class _HelpRequestsViewState extends State<HelpRequestsView> {
  final _account = SuperrouteAccount.instance;
  Timer? _timer;
  String _message = '';
  String _busy = '';

  @override
  void initState() {
    super.initState();
    _account.loadHelpRequests();
    _timer = Timer.periodic(
        const Duration(seconds: 10), (_) => _account.loadHelpRequests());
  }

  @override
  void dispose() {
    _timer?.cancel();
    super.dispose();
  }

  Future<void> _run(String id, Future<String?> Function() action) async {
    setState(() {
      _busy = id;
      _message = '';
    });
    final error = await action();
    if (!mounted) return;
    setState(() {
      _busy = '';
      _message = error ?? '';
    });
  }

  void _write(HelpRequest request) {
    final text = TextEditingController();
    gFFI.dialogManager.show((setState, close, context) {
      Future<void> send() async {
        if (text.text.trim().isEmpty) return;
        final error = await _account.sendHelpMessage(request, text.text.trim());
        if (error == null) {
          close();
          showToast(translate('Sent'));
        } else {
          setState(() => _message = error);
          close();
        }
      }

      return CustomAlertDialog(
        title: Text(translate('Message to the visitor')),
        content: TextField(
          controller: text,
          autofocus: true,
          maxLines: 4,
          minLines: 2,
        ),
        actions: [
          dialogButton('Send', onPressed: send),
          dialogButton('Cancel', isOutline: true, onPressed: close),
        ],
        onSubmit: send,
        onCancel: close,
      );
    });
  }

  Widget _row(BuildContext context, HelpRequest r) {
    final muted =
        Theme.of(context).textTheme.bodySmall?.color?.withOpacity(0.6);
    final busy = _busy == r.id;
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 6),
      child: Row(
        children: [
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(r.visitor.isNotEmpty ? r.visitor : translate('Visitor'),
                    overflow: TextOverflow.ellipsis,
                    style: const TextStyle(fontWeight: FontWeight.w600)),
                Text(
                  [
                    r.id,
                    if (r.status.isNotEmpty) r.status,
                    r.claimed
                        ? translate('Full control allowed')
                        : translate('Waiting for full control'),
                  ].join(' · '),
                  overflow: TextOverflow.ellipsis,
                  style: TextStyle(fontSize: 12, color: muted),
                ),
              ],
            ),
          ),
          IconButton(
            tooltip: translate('Message to the visitor'),
            onPressed: busy ? null : () => _write(r),
            icon: const Icon(Icons.chat_bubble_outline_rounded, size: 18),
          ),
          TextButton(
            onPressed: busy || !r.claimed
                ? null
                : () => _run(r.id, () async {
                      final joined = await _account.joinHelp(r);
                      if (joined != null) return joined;
                      if (!context.mounted) return null;
                      return _account.connectHelp(context, r);
                    }),
            child: Text(translate('Connect')),
          ),
        ],
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    return Obx(() {
      final requests = _account.helpRequests.toList();
      return Column(
        mainAxisSize: widget.dense ? MainAxisSize.min : MainAxisSize.max,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (_message.isNotEmpty)
            Padding(
              padding: const EdgeInsets.only(bottom: 6),
              child: Text(_message,
                  style: const TextStyle(color: Color(0xFFFD7E14))),
            ),
          Text(translate('help-requests-tip'),
              style: const TextStyle(fontSize: 12)),
          const SizedBox(height: 6),
          if (requests.isEmpty) Text(translate('No open help requests')),
          widget.dense
              ? ConstrainedBox(
                  constraints: const BoxConstraints(maxHeight: 360),
                  child: SingleChildScrollView(
                      child: Column(
                          children:
                              requests.map((r) => _row(context, r)).toList())),
                )
              : Expanded(
                  child: ListView(
                      children:
                          requests.map((r) => _row(context, r)).toList())),
        ],
      );
    });
  }
}

/// The phone's way to the help list.
void showHelpRequestsDialog() {
  gFFI.dialogManager.show((setState, close, context) => CustomAlertDialog(
        title: Text(translate('Help requests')),
        content: const HelpRequestsView(dense: true),
        actions: [dialogButton('Close', isOutline: true, onPressed: close)],
        onCancel: close,
      ));
}
