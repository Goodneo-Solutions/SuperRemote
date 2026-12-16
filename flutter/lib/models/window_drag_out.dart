// SuperRemote: a window dragged out of a desktop session into a session of its own, and dropped
// back into it (docs/DESIGN.md 3.6b) - the desktop session's part.
import 'dart:async';
import 'dart:convert';

import 'package:desktop_multi_window/desktop_multi_window.dart';
import 'package:flutter/gestures.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_hbb/common.dart';
import 'package:flutter_hbb/common/window_drag.dart';
import 'package:flutter_hbb/consts.dart';
import 'package:flutter_hbb/main.dart';
import 'package:flutter_hbb/models/input_model.dart';
import 'package:flutter_hbb/models/model.dart';
import 'package:flutter_hbb/models/platform_model.dart';
import 'package:flutter_hbb/utils/multi_window_manager.dart';

enum _Stage {
  /// No press that could take a window.
  idle,

  /// The left button is held; the pointer has not left the picture.
  armed,

  /// The device was asked which window the pointer holds.
  asked,

  /// The device gave a window: it is shown in a window of its own that follows the pointer.
  taken,
}

/// Whether windows may be dragged out of this session's desktop: a desktop session of the
/// desktop app with the keyboard and mouse, on a device that says it can.
bool canDragWindowsOut(FFI ffi) =>
    isDesktop &&
    !isWeb &&
    ffi.connType == ConnType.defaultConn &&
    !ffi.isWindowSession &&
    ffi.ffiModel.pi.platformAdditions['sr_window_drag'] == true &&
    ffi.ffiModel.keyboard &&
    !ffi.ffiModel.viewOnly;

class WindowDragOut {
  WindowDragOut(this.input);

  final InputModel input;

  _Stage _stage = _Stage.idle;

  /// How far outside the picture the pointer has been since the press, for the log.
  double _farthest = 0;
  Timer? _giveUp;

  /// Runs out while the pointer rests against an edge it cannot pass.
  Timer? _atEdge;
  DraggedWindow? _window;

  /// The app's window that shows the dragged window, once it is there.
  int? _localWindow;

  /// This window on the screen, read at the press.
  Rect? _frame;

  /// The pointer in this window's view, as last seen.
  Offset _pointer = Offset.zero;
  bool _released = false;
  bool _moving = false;
  Offset? _nextCorner;

  FFI? get _ffi => input.parent.target;

  /// Frame units to a logical pixel: window frames are in physical pixels on Windows.
  double get _frameScale => isWindows ? input.devicePixelRatio : 1.0;

  bool get _enabled {
    final ffi = _ffi;
    return ffi != null &&
        kWindowId != null &&
        canDragWindowsOut(ffi) &&
        !input.relativeMouseMode.value &&
        bind.mainGetLocalOption(key: kOptionWindowDragOut) != 'N';
  }

  void _reset() {
    _giveUp?.cancel();
    _giveUp = null;
    _atEdge?.cancel();
    _atEdge = null;
    _stage = _Stage.idle;
    _farthest = 0;
    _window = null;
    _localWindow = null;
    _released = false;
    _nextCorner = null;
  }

  void dispose() => _reset();

  /// Why a press of the left button cannot take a window, or null when it can.
  String? get _whyNot {
    final ffi = _ffi;
    if (ffi == null) return 'no session';
    if (kWindowId == null) return 'not a session window';
    if (!isDesktop || isWeb) return 'not the desktop app';
    if (ffi.connType != ConnType.defaultConn) return 'not a desktop session';
    if (ffi.isWindowSession) return 'a window session';
    if (ffi.ffiModel.pi.platformAdditions['sr_window_drag'] != true) {
      return 'the device does not offer it';
    }
    if (!ffi.ffiModel.keyboard) return 'no keyboard and mouse permission';
    if (ffi.ffiModel.viewOnly) return 'view only';
    if (input.relativeMouseMode.value) return 'relative mouse mode';
    if (bind.mainGetLocalOption(key: kOptionWindowDragOut) == 'N') {
      return 'turned off in the settings';
    }
    return null;
  }

  void _trace(String what) => bind.mainSrTrace(line: 'window drag: $what');

  void onDown(PointerDownEvent e) {
    _reset();
    if (e.kind != PointerDeviceKind.mouse ||
        e.buttons != kPrimaryMouseButton) {
      return;
    }
    if (!_enabled) {
      _trace('press not armed: $_whyNot');
      return;
    }
    _trace('press armed at ${e.position}');
    _stage = _Stage.armed;
    _pointer = e.position;
    _frame = null;
    () async {
      try {
        _frame = await WindowController.fromWindowId(kWindowId!).getFrame();
      } catch (_) {
        // Without its place on the screen the new window opens where the system puts it.
      }
    }();
  }

  /// Whether the move is this drag's own and is not sent to the device.
  bool onMove(PointerMoveEvent e) {
    if (_stage == _Stage.idle) return false;
    _pointer = e.position;
    if (_stage == _Stage.armed) {
      final outside = _outside(e.position);
      if (outside > _farthest) _farthest = outside;
      if (outside > kWindowDragOutDistance) {
        _ask('the pointer left the picture');
      } else if (_pinned(e.position)) {
        _atEdge ??= Timer(kWindowDragOutEdgeRest, () {
          _atEdge = null;
          if (_stage == _Stage.armed && _pinned(_pointer)) {
            _ask('the pointer rested against the edge of the screen');
          }
        });
      } else {
        _atEdge?.cancel();
        _atEdge = null;
      }
      return false;
    }
    if (_stage == _Stage.taken) {
      _follow();
      return true;
    }
    return false;
  }

  /// Whether letting go is this drag's own and is not sent to the device (the device let the
  /// button go when it gave the window).
  bool onUp(PointerUpEvent e) {
    _pointer = e.position;
    switch (_stage) {
      case _Stage.idle:
        return false;
      case _Stage.armed:
        _trace('let go inside the picture, at most ${_farthest.toStringAsFixed(0)} outside it');
        _reset();
        return false;
      case _Stage.asked:
        // The answer is still on its way; a window it gives is opened where the pointer is.
        _released = true;
        return false;
      case _Stage.taken:
        _released = true;
        _finish();
        return true;
    }
  }

  /// The device's answer (`window_drag`).
  void onAnswer(String? window) {
    if (_stage != _Stage.asked) return;
    _giveUp?.cancel();
    _giveUp = null;
    final w = DraggedWindow.parse(window);
    if (w == null) {
      _reset();
      return;
    }
    _window = w;
    _stage = _Stage.taken;
    _open(w);
  }

  void _ask(String why) {
    _atEdge?.cancel();
    _atEdge = null;
    _trace(why);
    _stage = _Stage.asked;
    bind.sessionWindowDragTake(sessionId: input.sessionId);
    _giveUp = Timer(kWindowDragOutAnswerTimeout, () {
      if (_stage == _Stage.asked) _reset();
    });
  }

  /// Whether the pointer is held at the picture's edge where it cannot go on: at an edge of this
  /// window's view, which is then the edge of the screen.
  bool _pinned(Offset position) {
    final view = WidgetsBinding.instance.platformDispatcher.views.first;
    final size = view.physicalSize / view.devicePixelRatio;
    if (!atViewEdge(size, position)) return false;
    final ffi = _ffi;
    final rect = ffi?.ffiModel.rect;
    final remote = input.remotePositionOf(position);
    if (ffi == null || rect == null || remote == null) return false;
    return distanceInside(rect, remote) * ffi.canvasModel.scale <=
        kWindowDragOutPictureEdge;
  }

  /// How far the pointer is outside the picture, in logical pixels; 0 inside.
  double _outside(Offset position) {
    final ffi = _ffi;
    final rect = ffi?.ffiModel.rect;
    final remote = input.remotePositionOf(position);
    if (ffi == null || rect == null || remote == null) return 0;
    return distanceOutside(rect, remote) * ffi.canvasModel.scale;
  }

  /// The pointer on the screen, in frame units.
  Offset? get _pointerOnScreen {
    final frame = _frame;
    if (frame == null) return null;
    return frame.topLeft + _pointer * _frameScale;
  }

  Offset? _corner(DraggedWindow w) {
    final pointer = _pointerOnScreen;
    if (pointer == null) return null;
    return followFrameCorner(
      pointer: pointer,
      grab: w.localGrab,
      barHeight: kDesktopRemoteTabBarHeight,
      frameScale: _frameScale,
    );
  }

  Future<void> _open(DraggedWindow w) async {
    final ffi = _ffi;
    if (ffi == null) {
      _reset();
      return;
    }
    final corner = _corner(w);
    final args = <String, dynamic>{
      'id': ffi.id,
      'window_id': w.id,
      'title': w.name,
      'width': w.width,
      'height': w.height,
      'scale': w.scale,
      'connToken': bind.sessionGetConnToken(sessionId: ffi.sessionId),
      if (corner != null) 'left': corner.dx,
      if (corner != null) 'top': corner.dy,
    };
    String refused = '';
    int? localWindow;
    try {
      final res = await rustDeskWinManager.call(
          WindowType.Main, kWindowOpenDraggedRemoteWindow, args);
      final answer = res.result;
      if (answer is Map) {
        refused = answer['refused']?.toString() ?? '';
        final id = answer['window'];
        if (id is int) localWindow = id;
      }
    } catch (e) {
      debugPrint('Failed to open the dragged window: $e');
      refused = translate('Failed');
    }
    if (_window != w) return;
    if (refused.isNotEmpty || localWindow == null) {
      if (refused.isNotEmpty) showToast(refused);
      _reset();
      return;
    }
    _localWindow = localWindow;
    _follow();
    if (_released) _finish();
  }

  /// Keeps the local window under the pointer. One move is on its way at a time; the newest
  /// place asked for meanwhile is the next.
  void _follow() {
    final w = _window;
    final localWindow = _localWindow;
    if (w == null || localWindow == null) return;
    final corner = _corner(w);
    if (corner == null) return;
    _nextCorner = corner;
    if (_moving) return;
    _moving = true;
    () async {
      try {
        while (_nextCorner != null && _localWindow == localWindow) {
          final to = _nextCorner!;
          _nextCorner = null;
          await _moveLocalWindow(localWindow, to);
        }
      } finally {
        _moving = false;
      }
    }();
  }

  static Future<void> _moveLocalWindow(int localWindow, Offset corner) async {
    try {
      await DesktopMultiWindow.invokeMethod(localWindow,
          kWindowEventWindowSessionMoveTo,
          jsonEncode({'left': corner.dx, 'top': corner.dy}));
    } catch (e) {
      debugPrint('Failed to move the dragged window: $e');
    }
  }

  /// The button was let go. Outside the picture the window stays a session of its own; back
  /// inside it, the remote window is put where it was dropped and its session is closed.
  void _finish() {
    final ffi = _ffi;
    final w = _window;
    final localWindow = _localWindow;
    // The window of the app is not there yet: `_open` comes back here.
    if (w == null || localWindow == null) return;
    final corner = _corner(w);
    final outside = _outside(_pointer);
    final rect = ffi?.ffiModel.rect;
    final remote = input.remotePositionOf(_pointer);
    _reset();
    if (ffi == null || outside > 0) {
      if (corner != null) _moveLocalWindow(localWindow, corner);
      return;
    }
    if (rect != null && remote != null) {
      final to = placedWindowCorner(
        remote - Offset(w.grabX.toDouble(), w.grabY.toDouble()),
        Size(w.width.toDouble(), w.height.toDouble()),
        rect,
      );
      bind.sessionWindowDragPlace(
          sessionId: ffi.sessionId,
          windowId: w.id,
          x: to.dx.round(),
          y: to.dy.round());
    }
    DesktopMultiWindow.invokeMethod(
            localWindow,
            kWindowEventCloseWindowSession,
            jsonEncode({'id': ffi.id, 'window_id': w.id}))
        .catchError((e) {
      debugPrint('Failed to close the dragged window: $e');
    });
  }

  /// A window session's window of the app was dropped: [args] names its device and window,
  /// a point of its title bar and its picture's corner on the screen (frame units), and its
  /// picture's size in pixels. When that point lies on this session's picture, the remote
  /// window is put there and brought to the front. Answers whether it was taken.
  Future<bool> takeDropped(Map<dynamic, dynamic> args) async {
    final ffi = _ffi;
    if (ffi == null || !_enabled) return false;
    if (args['id']?.toString() != ffi.id) return false;
    final windowId = args['window_id']?.toString() ?? '';
    if (windowId.isEmpty) return false;
    double number(String key) => (args[key] as num?)?.toDouble() ?? 0;
    Rect frame;
    try {
      frame = await WindowController.fromWindowId(kWindowId!).getFrame();
    } catch (_) {
      return false;
    }
    final point = Offset(number('x'), number('y'));
    if (!frame.contains(point)) return false;
    final rect = ffi.ffiModel.rect;
    if (rect == null) return false;
    Offset? remoteOf(Offset onScreen) =>
        input.remotePositionOf((onScreen - frame.topLeft) / _frameScale);
    final held = remoteOf(point);
    if (held == null || !rect.contains(held)) return false;
    final corner = remoteOf(Offset(number('left'), number('top')));
    if (corner == null) return false;
    final to = placedWindowCorner(
        corner, Size(number('width'), number('height')), rect);
    bind.sessionWindowDragPlace(
        sessionId: ffi.sessionId,
        windowId: windowId,
        x: to.dx.round(),
        y: to.dy.round());
    return true;
  }
}
