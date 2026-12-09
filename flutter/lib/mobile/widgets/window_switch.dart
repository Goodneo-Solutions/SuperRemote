// SuperRemote: single windows on a phone (docs/DESIGN.md 3.6a). The phone shows one session
// at a time, so a window of the device replaces the desktop session on the screen, and the
// desktop session replaces the window session again.
import 'package:flutter/material.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/common/superroute.dart';
import 'package:flutter_hbb/common/window_session.dart';
import 'package:flutter_hbb/mobile/pages/remote_page.dart';
import 'package:flutter_hbb/models/model.dart';
import 'package:flutter_hbb/models/platform_model.dart';

/// Replaces the open session to [id] with a session of the device's window [windowId], or
/// with the desktop session when [windowId] is null. Answers an empty text, or why not.
///
/// The new session gets in as a window session on the desktop does: with the open session's
/// own way in when it has one to pass on (the password it logged in with); else, for a device
/// of the signed-in account, with a grant of its own; else as any new session to the device.
Future<String> switchPhoneSession(
  FFI ffi,
  String id, {
  String? windowId,
  String? windowTitle,
}) async {
  final nav = globalKey.currentState;
  if (nav == null || !nav.canPop()) return translate('Failed');
  final token = bind.sessionGetConnToken(sessionId: ffi.sessionId);
  final connToken = (token == null || token.isEmpty) ? null : token;
  if (connToken == null) {
    final refused = await SuperrouteAccount.instance.grantForSession(id);
    if (refused != null) return refused;
  }
  final loginMethod =
      bind.sessionGetCommonSync(
        sessionId: ffi.sessionId,
        key: 'login_method',
        param: '',
      ) ??
      '';
  RemotePage.expectClose();
  nav.pop();
  // The phone has one session model: the next session starts once this one is closed.
  await RemotePage.closed;
  nav.push(
    MaterialPageRoute(
      builder: (BuildContext context) => RemotePage(
        id: id,
        loginMethod: windowId == null ? loginMethod : '',
        windowId: windowId,
        windowTitle: windowTitle,
        connToken: connToken,
      ),
    ),
  );
  return '';
}

/// The picture size of the window session now, as the device sends it.
({int width, int height})? _pictureSize(FFI ffi) {
  final d = ffi.ffiModel.pi.tryGetDisplayIfNotAllDisplay(display: 0);
  if (d == null || d.width <= 0 || d.height <= 0) return null;
  return (width: d.width, height: d.height);
}

/// Asks the device to give the window the shape and size of the phone's screen, at the
/// device's own scale: its text is then shown on the phone at the size it has on the device.
/// The size it had before is kept for [restoreWindowSize].
void fitWindowToPhone(BuildContext context, FFI ffi) {
  if (!ffi.isWindowSession) return;
  final before = _pictureSize(ffi);
  if (before == null) return;
  final media = MediaQuery.of(context);
  final screen = Size(
    media.size.width - media.padding.horizontal,
    media.size.height - media.padding.vertical,
  );
  final want = windowPictureSizeFor(screen, ffi.ffiModel.pi.scaleOfDisplay(0));
  if (want.width <= 0 || want.height <= 0) return;
  ffi.windowSizeBeforeFit ??= before;
  bind.sessionWindowAction(
    sessionId: ffi.sessionId,
    width: want.width,
    height: want.height,
    focus: true,
  );
}

/// Gives the window back the size it had before [fitWindowToPhone].
void restoreWindowSize(FFI ffi) {
  final before = ffi.windowSizeBeforeFit;
  if (!ffi.isWindowSession || before == null) return;
  ffi.windowSizeBeforeFit = null;
  bind.sessionWindowAction(
    sessionId: ffi.sessionId,
    width: before.width,
    height: before.height,
    focus: true,
  );
}
