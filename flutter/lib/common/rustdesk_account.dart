// SuperRemote: the RustDesk account sign-in, used ONLY for RustDesk's public network. RustDesk's
// public server takes a controller only from a signed-in RustDesk account; the core sends the
// token with `<id>@rustdesk` sessions and to RustDesk's servers alone (src/client.rs). The rest
// of the upstream account (address book, groups, notes, sync) stays off: `isDisableAccount()`
// is still true and none of this goes through `UserModel`.
//
// Every request here goes to RustDesk's account server (`mainRustdeskAccountServer`), never to
// the API server derived from the settings, which may be SuperRemote's own server.
//
// One state for the whole window: the Connect by ID page and the settings (a tab of the same
// main window on desktop, the same isolate on phones) both read `RustDeskAccount.state`.

import 'dart:async';
import 'dart:convert';

import 'package:flutter/material.dart';
import 'package:get/get.dart';

import '../common.dart';
import '../models/platform_model.dart';
import '../utils/http_service.dart' as http;
import 'rustdesk_account_state.dart';
import 'sr_style.dart';
import 'widgets/login.dart';

export 'rustdesk_account_state.dart';

const _kAccessToken = 'access_token';
const _kUserInfo = 'user_info';

class RustDeskAccount {
  static final Rx<RustDeskAccountState> state =
      RustDeskAccountState.signedOut.obs;
  static bool _loaded = false;
  static bool _checked = false;
  static final RxBool busy = false.obs;

  /// The browser build has no core to sign in with; RustDesk's network is not offered there.
  static bool get supported => !isWeb;

  static String get server => bind.mainRustdeskAccountServer();

  /// Reads the stored account once; [reload] after anything changed it.
  static void load() {
    if (_loaded) return;
    _loaded = true;
    reload();
  }

  static void reload() {
    state.value = RustDeskAccountState.fromLocal(
        bind.mainGetLocalOption(key: _kAccessToken),
        bind.mainGetLocalOption(key: _kUserInfo));
  }

  static Future<void> signIn() async {
    if (busy.value) return;
    final res = await rustDeskAccountLoginDialog();
    reload();
    if (res == true) _checked = true;
  }

  /// Tells RustDesk the token is done with, as upstream does, and clears it here whatever
  /// RustDesk answers.
  static Future<void> signOut() async {
    if (busy.value) return;
    busy.value = true;
    final token = bind.mainGetLocalOption(key: _kAccessToken);
    try {
      if (token.isNotEmpty) {
        await http
            .post(Uri.parse('$server/api/logout'),
                headers: {
                  'Content-Type': 'application/json',
                  'Authorization': 'Bearer $token',
                },
                body: jsonEncode({
                  'id': await bind.mainGetMyId(),
                  'uuid': await bind.mainGetUuid(),
                }))
            .timeout(const Duration(seconds: 5));
      }
    } catch (e) {
      debugPrint('RustDesk account logout failed: $e');
    } finally {
      await _clear();
      busy.value = false;
    }
  }

  /// Once a run, where the account is shown: asks RustDesk whether the token still holds. A
  /// token RustDesk rejects is cleared, so the account shows as not signed in; the name is
  /// refreshed otherwise. Network failures change nothing. No polling.
  static Future<void> checkOnce() async {
    load();
    if (_checked || !state.value.signedIn) return;
    _checked = true;
    final token = bind.mainGetLocalOption(key: _kAccessToken);
    if (token.isEmpty) return;
    try {
      final resp = await http.post(Uri.parse('$server/api/currentUser'),
          headers: {
            'Content-Type': 'application/json',
            'Authorization': 'Bearer $token',
          },
          body: jsonEncode({
            'id': await bind.mainGetMyId(),
            'uuid': await bind.mainGetUuid(),
          }));
      // Signed out or in again meanwhile: this answer is about another token.
      if (bind.mainGetLocalOption(key: _kAccessToken) != token) return;
      // As upstream's refreshCurrentUser: both mean the token no longer holds.
      if (resp.statusCode == 401 || resp.statusCode == 400) {
        await _clear();
        return;
      }
      if (resp.statusCode != 200) return;
      final data = jsonDecode(decode_http_response(resp));
      if (data is! Map || data['error'] != null || data['name'] == null) return;
      await bind.mainSetLocalOption(
          key: _kUserInfo,
          value: jsonEncode({
            'name': data['name'],
            'display_name': data['display_name'],
            'avatar': data['avatar'],
            'status': data['status'],
          }));
      reload();
    } catch (e) {
      debugPrint('RustDesk account check failed: $e');
    }
  }

  static Future<void> _clear() async {
    await bind.mainSetLocalOption(key: _kAccessToken, value: '');
    await bind.mainSetLocalOption(key: _kUserInfo, value: '');
    reload();
  }
}

/// The account line: not signed in → a sign-in button; signed in → the name and Sign out.
/// Under the RustDesk notice on the Connect by ID page, in the settings on desktop.
class RustDeskAccountLine extends StatefulWidget {
  const RustDeskAccountLine({Key? key}) : super(key: key);

  @override
  State<RustDeskAccountLine> createState() => _RustDeskAccountLineState();
}

class _RustDeskAccountLineState extends State<RustDeskAccountLine> {
  @override
  void initState() {
    super.initState();
    RustDeskAccount.load();
    unawaited(RustDeskAccount.checkOnce());
  }

  @override
  Widget build(BuildContext context) {
    return Obx(() {
      final s = RustDeskAccount.state.value;
      final busy = RustDeskAccount.busy.value;
      final compact = const EdgeInsets.symmetric(horizontal: 14, vertical: 9);
      if (!s.signedIn) {
        return Align(
          alignment: Alignment.centerLeft,
          child: FilledButton.icon(
            style: srPrimaryButtonStyle(padding: compact),
            onPressed: busy ? null : RustDeskAccount.signIn,
            icon: const Icon(Icons.login_rounded, size: 18),
            label: Text(translate('Sign in to a RustDesk account')),
          ),
        );
      }
      return Row(
        children: [
          SrIconBadge(Icons.account_circle_outlined, size: 30),
          const SizedBox(width: 10),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              mainAxisSize: MainAxisSize.min,
              children: [
                Text(translate('RustDesk account'),
                    style: TextStyle(fontSize: 12, color: srMuted(context))),
                Text(s.name.isEmpty ? translate('Signed in') : s.name,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: const TextStyle(
                        fontSize: 14, fontWeight: FontWeight.w600)),
              ],
            ),
          ),
          const SizedBox(width: 8),
          OutlinedButton(
            style: srOutlineButtonStyle(context, padding: compact),
            onPressed: busy ? null : RustDeskAccount.signOut,
            child: Text(translate('Sign out')),
          ),
        ],
      );
    });
  }
}
