// SuperRemote: single-window sessions (docs/DESIGN.md 3.6) - the list of a device's windows in
// a desktop session, and opening one of them as a session of its own.
import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/common/sr_style.dart';
import 'package:flutter_hbb/common/superroute.dart';
import 'package:flutter_hbb/common/window_drag.dart';
import 'package:flutter_hbb/common/window_session.dart';
import 'package:flutter_hbb/consts.dart';
import 'package:flutter_hbb/mobile/widgets/window_switch.dart';
import 'package:flutter_hbb/models/model.dart';
import 'package:flutter_hbb/models/platform_model.dart';
import 'package:flutter_hbb/models/window_drag_out.dart';
import 'package:flutter_hbb/utils/multi_window_manager.dart';

/// How long the device has to answer a request for its windows.
const kRemoteWindowListTimeout = Duration(seconds: 5);

/// Whether the device of this desktop session can show single windows, and this session may
/// ask for them: the device answers only a session that has the keyboard and mouse.
///
/// On a phone a window session lists them too: there a window replaces the session on the
/// screen, so another window is chosen from the window session (docs/DESIGN.md 3.6a).
bool canListRemoteWindows(FFI ffi) =>
    (isDesktop || isMobile) &&
    ffi.connType == ConnType.defaultConn &&
    (isMobile || !ffi.isWindowSession) &&
    ffi.ffiModel.pi.platformAdditions['sr_window_sessions'] == true &&
    ffi.ffiModel.keyboard;

/// Runs in the main window: opens one window of a device as a session of its own. [args] is
/// what [showRemoteWindowsDialog] sends. Answers an empty text, or why it was not opened.
///
/// How the new session gets in: with the desktop session's own way in when it has one to pass
/// on (`connToken`: the password it logged in with); else, for a device of the signed-in
/// account, with a grant of its own from the provider; else as any new session to that
/// device, with the remembered password, a password asked for, or accepted at the device.
Future<String> openRemoteWindowFromMain(Map<dynamic, dynamic> args) async =>
    (await openDraggedRemoteWindowFromMain(args))['refused'] as String;

/// Runs in the main window, as [openRemoteWindowFromMain]; the answer also names the window of
/// the app that shows the session (`window`), and `left` / `top` in [args] is where that
/// window starts - under the pointer that dragged the remote window out of its desktop
/// (docs/DESIGN.md 3.6b).
Future<Map<String, dynamic>> openDraggedRemoteWindowFromMain(
    Map<dynamic, dynamic> args) async {
  final id = args['id']?.toString() ?? '';
  final remoteWindowId = args['window_id']?.toString() ?? '';
  if (id.isEmpty || remoteWindowId.isEmpty) {
    return {'refused': translate('Failed')};
  }
  final connToken = args['connToken']?.toString();
  if (connToken == null || connToken.isEmpty) {
    final refused = await SuperrouteAccount.instance.grantForSession(id);
    if (refused != null) return {'refused': refused};
  }
  final left = (args['left'] as num?)?.toDouble();
  final top = (args['top'] as num?)?.toDouble();
  final width = (args['width'] as num?)?.toInt() ?? 0;
  final height = (args['height'] as num?)?.toInt() ?? 0;
  final picture = windowPictureLogicalSize(
      width, height, (args['scale'] as num?)?.toDouble());
  final opened = await rustDeskWinManager.newRemoteWindow(
    id,
    remoteWindowId,
    position: (left != null && top != null) ? Offset(left, top) : null,
    title: args['title']?.toString() ?? '',
    connToken: (connToken == null || connToken.isEmpty) ? null : connToken,
    forceRelay: args['forceRelay'] == true,
    // Where the window starts; the session gives it the picture's exact size.
    size: (width > 0 && height > 0)
        ? Size(picture.width, picture.height + kDesktopRemoteTabBarHeight)
        : null,
  );
  return {'refused': '', 'window': opened.windowId};
}

Future<String> _openRemoteWindow(
    String id, FFI ffi, RemoteWindowEntry window) async {
  if (isMobile) {
    if (ffi.windowId == window.id) return '';
    return switchPhoneSession(ffi, id,
        windowId: window.id, windowTitle: window.name);
  }
  final pi = ffi.ffiModel.pi;
  final args = <String, dynamic>{
    'id': id,
    'window_id': window.id,
    'title': window.name,
    'width': window.width,
    'height': window.height,
    // The list does not say a window's scale; the display in front is a fair first guess.
    'scale': pi.scaleOfDisplay(
        pi.currentDisplay == kAllDisplayValue ? 0 : pi.currentDisplay),
    'connToken': bind.sessionGetConnToken(sessionId: ffi.sessionId),
  };
  if (desktopType == DesktopType.main) {
    return openRemoteWindowFromMain(args);
  }
  final res = await rustDeskWinManager.call(
      WindowType.Main, kWindowOpenRemoteWindow, args);
  final answer = res.result;
  return answer is String ? answer : '';
}

/// The device's windows, in a desktop session: choosing one opens it as a session of its own.
void showRemoteWindowsDialog(String id, FFI ffi) {
  var loading = true;
  var noAnswer = false;
  var supported = true;
  var windows = <RemoteWindowEntry>[];
  var closed = false;
  String? opening;
  String? error;
  Timer? timer;
  void Function(VoidCallback)? redraw;
  final search = TextEditingController();

  void update(VoidCallback change) {
    if (closed) return;
    final setState = redraw;
    if (setState == null) {
      change();
      return;
    }
    try {
      setState(change);
    } catch (_) {
      // The dialog is gone.
    }
  }

  void request() {
    timer?.cancel();
    timer = Timer(kRemoteWindowListTimeout, () {
      update(() {
        loading = false;
        noAnswer = true;
      });
    });
    ffi.onWindowList = (isSupported, list) {
      timer?.cancel();
      update(() {
        loading = false;
        noAnswer = false;
        supported = isSupported;
        windows = list;
      });
    };
    update(() {
      loading = true;
      noAnswer = false;
      error = null;
    });
    bind.sessionRequestWindowList(sessionId: ffi.sessionId);
  }

  request();
  ffi.dialogManager.show((setState, close, context) {
    redraw = setState;

    void done() {
      if (closed) return;
      closed = true;
      timer?.cancel();
      ffi.onWindowList = null;
      close();
    }

    Future<void> open(RemoteWindowEntry window) async {
      if (opening != null) return;
      if (isMobile) {
        // The page under the list is replaced; the list goes first.
        done();
        String refused;
        try {
          refused = await _openRemoteWindow(id, ffi, window);
        } catch (e) {
          debugPrint('Failed to open the remote window: $e');
          refused = translate('Failed');
        }
        if (refused.isNotEmpty) showToast(refused);
        return;
      }
      update(() {
        opening = window.id;
        error = null;
      });
      String refused;
      try {
        refused = await _openRemoteWindow(id, ffi, window);
      } catch (e) {
        debugPrint('Failed to open the remote window: $e');
        refused = translate('Failed');
      }
      if (refused.isEmpty) {
        done();
      } else {
        update(() {
          opening = null;
          error = refused;
        });
      }
    }

    // Every window the list shows that is not minimized, one after the other, each in a
    // window of its own. It stops at the first one the device refuses.
    Future<void> openAll() async {
      if (opening != null) return;
      final all = filterRemoteWindows(windows, search.text)
          .where((w) => !w.minimized)
          .take(kRemoteWindowsOpenAllMax)
          .toList();
      if (all.isEmpty) return;
      for (final window in all) {
        update(() {
          opening = window.id;
          error = null;
        });
        String refused;
        try {
          refused = await _openRemoteWindow(id, ffi, window);
        } catch (e) {
          debugPrint('Failed to open the remote window: $e');
          refused = translate('Failed');
        }
        if (refused.isNotEmpty) {
          update(() {
            opening = null;
            error = refused;
          });
          return;
        }
      }
      done();
    }

    Widget line(String text) => Padding(
          padding: const EdgeInsets.symmetric(vertical: 28),
          child: Center(
            child: Text(text,
                textAlign: TextAlign.center,
                style: TextStyle(fontSize: 13, color: srMuted(context))),
          ),
        );

    Widget row(RemoteWindowEntry w) {
      final app = w.app.trim().isEmpty ? w.title.trim() : w.app.trim();
      final title = w.app.trim().isEmpty ? '' : w.title.trim();
      final notes = [
        if (w.width > 0 && w.height > 0) '${w.width} × ${w.height}',
        if (w.minimized) translate('Minimized'),
      ].join(' · ');
      return InkWell(
        borderRadius: BorderRadius.circular(8),
        onTap: opening == null ? () => open(w) : null,
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 8),
          child: Row(
            children: [
              Icon(Icons.web_asset_rounded, size: 20, color: srAccent(context)),
              const SizedBox(width: 12),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(app,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: const TextStyle(
                            fontSize: 14, fontWeight: FontWeight.w700)),
                    if (title.isNotEmpty)
                      Text(title,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: TextStyle(
                              fontSize: 12, color: srMuted(context))),
                  ],
                ),
              ),
              const SizedBox(width: 12),
              if (isMobile && ffi.windowId == w.id)
                Icon(Icons.check_rounded, size: 18, color: srAccent(context))
              else if (opening == w.id)
                const SizedBox(
                    width: 16,
                    height: 16,
                    child: CircularProgressIndicator(strokeWidth: 2))
              else
                Text(notes,
                    style: TextStyle(fontSize: 12, color: srMuted(context))),
            ],
          ),
        ),
      );
    }

    Widget body() {
      if (loading) {
        return const Padding(
          padding: EdgeInsets.symmetric(vertical: 28),
          child: Center(
              child: SizedBox(
                  width: 22,
                  height: 22,
                  child: CircularProgressIndicator(strokeWidth: 2))),
        );
      }
      if (noAnswer) return line(translate('remote-windows-no-answer-tip'));
      if (!supported) return line(translate('remote-windows-unsupported-tip'));
      if (windows.isEmpty) return line(translate('remote-windows-empty-tip'));
      final shown = filterRemoteWindows(windows, search.text);
      if (shown.isEmpty) return line(translate('remote-windows-no-match-tip'));
      return ConstrainedBox(
        constraints: const BoxConstraints(maxHeight: 360),
        child: ListView.builder(
          shrinkWrap: true,
          itemCount: shown.length,
          itemBuilder: (context, i) => row(shown[i]),
        ),
      );
    }

    return CustomAlertDialog(
      title: SrDialogTitle(Icons.web_asset_rounded, translate('Remote windows')),
      contentBoxConstraints: isMobile
          ? const BoxConstraints(maxWidth: 520)
          : const BoxConstraints(minWidth: 520, maxWidth: 520),
      content: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Row(
            children: [
              Expanded(
                child: TextField(
                  controller: search,
                  autofocus: !isMobile,
                  onChanged: (_) => update(() {}),
                  decoration: InputDecoration(
                    isDense: true,
                    prefixIcon: const Icon(Icons.search_rounded, size: 18),
                    hintText: translate('Search'),
                  ),
                ),
              ),
              const SizedBox(width: 8),
              SrIconAction(
                Icons.refresh_rounded,
                tooltip: translate('Refresh'),
                onTap: loading ? null : request,
              ),
            ],
          ),
          const SizedBox(height: 8),
          if (error != null) ...[
            SrNotice(error!, icon: Icons.error_outline_rounded),
            const SizedBox(height: 8),
          ],
          body(),
          // A window can also be dragged out of the desktop (docs/DESIGN.md 3.6b); kept on
          // this machine for every device.
          if (canDragWindowsOut(ffi))
            InkWell(
              borderRadius: BorderRadius.circular(8),
              onTap: () {
                final on =
                    bind.mainGetLocalOption(key: kOptionWindowDragOut) != 'N';
                bind
                    .mainSetLocalOption(
                        key: kOptionWindowDragOut, value: on ? 'N' : '')
                    .then((_) => update(() {}));
              },
              child: Padding(
                padding: const EdgeInsets.fromLTRB(4, 8, 10, 4),
                child: Row(
                  children: [
                    IgnorePointer(
                      child: Checkbox(
                        value: bind.mainGetLocalOption(
                                key: kOptionWindowDragOut) !=
                            'N',
                        onChanged: (_) {},
                      ),
                    ),
                    const SizedBox(width: 4),
                    Expanded(
                      child: Text(translate('window-drag-out-option'),
                          style: const TextStyle(fontSize: 13)),
                    ),
                  ],
                ),
              ),
            ),
        ],
      ),
      actions: [
        // A phone shows one window at a time.
        if (!isMobile &&
            !loading &&
            !noAnswer &&
            supported &&
            windows.isNotEmpty)
          dialogButton(
            'Open all',
            icon: const Icon(Icons.select_all_rounded),
            onPressed: opening == null ? openAll : null,
          ),
        dialogButton(
          'Close',
          icon: const Icon(Icons.close_rounded),
          onPressed: done,
          isOutline: true,
        ),
      ],
      onCancel: done,
    );
  });
}
