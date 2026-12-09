// SuperRemote: the local window of a single-window session takes the size of the remote
// window's picture (docs/DESIGN.md 3.6).
import 'package:desktop_multi_window/desktop_multi_window.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/common/window_session.dart';
import 'package:flutter_hbb/models/model.dart';
import 'package:flutter_hbb/models/state_model.dart';
import 'package:get/get.dart';
import 'package:window_size/window_size.dart' as window_size;

/// How long a window takes to report the frame it was given. The session's resizer does not
/// take changes of the content area before this has passed for the person's.
const _kFitSettle = Duration(milliseconds: 400);

/// Sizes this window so that its content area shows the picture of [ffi]'s window session at
/// the remote window's own size, where the screen allows. A window the person has put in full
/// screen or maximized is left as it is.
Future<void> fitWindowSessionWindow(FFI ffi) async {
  final resizer = ffi.windowResizer;
  if (resizer == null || !resizer.hasPicture) return;
  resizer.beginFit();
  var resized = false;
  try {
    if (stateGlobal.fullscreen.isTrue) return;
    final wc = WindowController.fromWindowId(stateGlobal.windowId);
    if (await wc.isMaximized()) return;
    final screen = (await window_size.getWindowInfo()).screen;
    if (screen == null) return;
    final frame = await wc.getFrame();
    final content = ffi.canvasModel.getSize();
    if (content.isEmpty) return;
    final target = windowSessionFrame(
      frame: frame,
      content: content,
      picture: windowPictureLogicalSize(
          resizer.pictureWidth, resizer.pictureHeight, resizer.scale),
      screen: screen.visibleFrame,
      // Windows window frames are in physical pixels; elsewhere they are in the units of the
      // Flutter view.
      frameScale: isWindows ? screen.scaleFactor : 1.0,
    );
    if ((target.width - frame.width).abs() < 0.5 &&
        (target.height - frame.height).abs() < 0.5 &&
        (target.left - frame.left).abs() < 0.5 &&
        (target.top - frame.top).abs() < 0.5) {
      return;
    }
    await wc.setFrame(target);
    stateGlobal.setMaximized(false);
    resized = true;
  } catch (e) {
    debugPrint('Failed to size the window of a window session: $e');
  } finally {
    if (resized) {
      await Future.delayed(_kFitSettle);
    }
    resizer.endFit();
    if (resized) {
      await ffi.canvasModel.updateViewStyle();
    }
  }
}
