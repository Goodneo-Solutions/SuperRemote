// SuperRemote (SRM29): the logic of the phone's "Scroll mode", free of the
// session and of the widgets so that it can be tested alone.
//
// The interaction follows OpenUU's mobile touch workspace (MIT): one finger
// scrolls the remote content with inertia, a long press drags, two fingers zoom
// and pan the local view, three fingers reach the keyboard and the bars.

import 'dart:math';
import 'dart:ui';

/// Inertia of a one-finger scroll.
///
/// Distances are remote pixels, times are seconds.
class ScrollInertia {
  /// Samples older than this are not part of the release speed.
  static const double sampleWindow = 0.105;

  /// A finger resting longer than this before it lifts starts no glide.
  static const double maxRestBeforeRelease = 0.068;

  /// A swipe this many times stronger on one axis glides on that axis only.
  static const double axisLockRatio = 2.6;

  /// Slower than this at release (pixels a second), no glide starts.
  static const double minStartSpeed = 175.0;

  /// The release speed is capped at this (pixels a second).
  static const double maxSpeed = 4200.0;

  /// The speed kept after each 1/60 s.
  static const double decayPerFrame = 0.95;

  /// The glide ends below this speed (pixels a second).
  static const double stopSpeed = 26.0;

  final List<_ScrollSample> _samples = [];
  Offset _velocity = Offset.zero;

  bool get isGliding => _velocity != Offset.zero;
  Offset get velocity => _velocity;

  /// Forget the samples and stop a glide.
  void reset() {
    _samples.clear();
    _velocity = Offset.zero;
  }

  /// Record a scroll of [delta] made at [time].
  void addSample(double time, Offset delta) {
    _samples.add(_ScrollSample(time, delta));
    if (_samples.length > 4) {
      final cutoff = time - 0.12;
      _samples.removeWhere((s) => s.time < cutoff);
    }
  }

  /// The finger lifted at [time]: start a glide when the swipe was fast enough.
  /// Returns whether a glide started.
  bool release(double time) {
    _velocity = Offset.zero;
    final samples = List<_ScrollSample>.of(_samples);
    _samples.clear();
    if (samples.isEmpty || time - samples.last.time > maxRestBeforeRelease) {
      return false;
    }
    final recent = samples.where((s) => time - s.time <= sampleWindow).toList();
    if (recent.isEmpty) return false;
    final span = max(time - recent.first.time, 0.016);
    var sum = Offset.zero;
    for (final s in recent) {
      sum += s.delta;
    }
    var vx = sum.dx / span;
    var vy = sum.dy / span;
    if (vy.abs() > vx.abs() * axisLockRatio) {
      vx = 0;
    } else if (vx.abs() > vy.abs() * axisLockRatio) {
      vy = 0;
    }
    final speed = sqrt(vx * vx + vy * vy);
    if (speed < minStartSpeed) return false;
    if (speed > maxSpeed) {
      final ratio = maxSpeed / speed;
      vx *= ratio;
      vy *= ratio;
    }
    _velocity = Offset(vx, vy);
    return true;
  }

  /// Advance the glide by [dt] seconds. Returns the distance to scroll, or null
  /// when the glide has ended.
  Offset? step(double dt) {
    if (!isGliding) return null;
    dt = dt.clamp(1.0 / 240.0, 0.05).toDouble();
    _velocity *= pow(decayPerFrame, dt * 60.0).toDouble();
    if (_velocity.distance < stopSpeed) {
      _velocity = Offset.zero;
      return null;
    }
    return _velocity * dt;
  }
}

class _ScrollSample {
  final double time;
  final Offset delta;
  _ScrollSample(this.time, this.delta);
}

/// Turns fractional scroll distances into the whole numbers the session sends,
/// keeping what is left for the next call.
class ScrollRemainder {
  double _x = 0;
  double _y = 0;

  void reset() {
    _x = 0;
    _y = 0;
  }

  /// Returns the whole part of the distance collected so far.
  Point<int> take(double dx, double dy) {
    _x += dx;
    _y += dy;
    final x = _x.truncate();
    final y = _y.truncate();
    _x -= x;
    _y -= y;
    return Point(x, y);
  }
}

/// Where the picture is drawn: its scale and the offset of its top left corner.
class CanvasPlacement {
  final double scale;
  final double x;
  final double y;
  const CanvasPlacement(this.scale, this.x, this.y);
}

/// Zoom the picture by [factor] around [focal], move it by [pan], keep the scale
/// within [minScale] and [maxScale] and keep the picture on the screen: a
/// picture smaller than the view is centred, a larger one never leaves a gap.
CanvasPlacement zoomPanWithin({
  required CanvasPlacement from,
  required double factor,
  required Offset focal,
  required Offset pan,
  required double minScale,
  required double maxScale,
  required Size view,
  required Size image,
}) {
  if (from.scale <= 0 || minScale <= 0 || maxScale < minScale) return from;
  final scale = (from.scale * factor).clamp(minScale, maxScale).toDouble();
  var x = focal.dx - (focal.dx - from.x) / from.scale * scale + pan.dx;
  var y = focal.dy - (focal.dy - from.y) / from.scale * scale + pan.dy;
  double place(double offset, double viewLength, double imageLength) {
    if (imageLength <= viewLength) return (viewLength - imageLength) / 2;
    return offset.clamp(viewLength - imageLength, 0.0).toDouble();
  }

  x = place(x, view.width, image.width * scale);
  y = place(y, view.height, image.height * scale);
  return CanvasPlacement(scale, x, y);
}

/// What the gestures of the scroll mode do. Positions are in the coordinates
/// the pointer events were given in.
abstract class ScrollTouchActions {
  /// Start / stop the timer that calls [ScrollTouchMachine.longPressElapsed]
  /// after [ScrollTouchMachine.longPressDuration].
  void armLongPress();
  void disarmLongPress();

  bool get isGliding;
  void stopGlide();

  void leftClick(Offset position);
  void rightClick(Offset position);
  void haptic();

  void scrollStart(Offset position);
  void scrollBy(Offset delta, double time);

  /// The scrolling finger lifted, or was joined by another finger ([glide] false).
  void scrollEnd(double time, {required bool glide});

  void dragStart(Offset position);
  void dragMove(Offset position);
  void dragEnd();

  void zoomPan(double factor, Offset focal, Offset pan);

  void toggleKeyboard();
  void showBars(bool show);
}

enum _Phase { idle, pending, scrolling, pressed, dragging, multi, ignore }

/// The gestures of the scroll mode, from raw pointer events.
///
/// - tap: left click; a second tap close to the first clicks the same spot
/// - one finger moving: scroll, with a glide after the finger lifts; a touch
///   during the glide stops it and is not a click
/// - long press, then move: left button held and dragged; long press and
///   release: right click
/// - two fingers: tap for a right click, pinch and move to zoom and pan the view
/// - three fingers: tap for the keyboard, swipe up / down for the bars
class ScrollTouchMachine {
  ScrollTouchMachine(this.actions);

  final ScrollTouchActions actions;

  static const Duration longPressDuration = Duration(milliseconds: 300);

  /// A finger that stays within this distance has not moved.
  static const double moveSlop = 10.0;

  /// After a long press, moving this far starts the drag.
  static const double dragSlop = 6.0;

  /// Fingers down longer than this are not a two- or three-finger tap.
  static const double multiTapMaxTime = 0.4;

  /// A second tap this soon and this close clicks the spot of the first.
  static const double doubleTapMaxTime = 0.3;
  static const double doubleTapSlop = 40.0;

  /// Three fingers moving this far up or down is a swipe.
  static const double swipeDistance = 48.0;

  final Map<int, Offset> _pointers = {};
  final Map<int, Offset> _downPositions = {};
  _Phase _phase = _Phase.idle;
  int _primary = -1;
  Offset _start = Offset.zero;
  double _downTime = 0;
  bool _braked = false;

  int _maxCount = 0;
  bool _multiMoved = false;
  bool _swipeDone = false;
  Offset _multiStartCentroid = Offset.zero;
  double _multiStartSpan = 0;
  Offset _lastCentroid = Offset.zero;
  double _lastSpan = 0;

  Offset? _lastTapPosition;
  double _lastTapTime = 0;

  bool get isIdle => _phase == _Phase.idle;

  Offset get _centroid {
    var sum = Offset.zero;
    for (final p in _pointers.values) {
      sum += p;
    }
    return sum / _pointers.length.toDouble();
  }

  double get _span {
    if (_pointers.length < 2) return 0;
    final c = _centroid;
    var sum = 0.0;
    for (final p in _pointers.values) {
      sum += (p - c).distance;
    }
    return sum / _pointers.length * 2;
  }

  void _rebaseMulti() {
    if (_pointers.isEmpty) return;
    _multiStartCentroid = _lastCentroid = _centroid;
    _multiStartSpan = _lastSpan = _span;
  }

  void pointerDown(int pointer, Offset position, double time) {
    if (_pointers.containsKey(pointer)) return;
    if (_pointers.isEmpty) {
      _pointers[pointer] = position;
      _downPositions
        ..clear()
        ..[pointer] = position;
      _braked = actions.isGliding;
      if (_braked) actions.stopGlide();
      _phase = _Phase.pending;
      _primary = pointer;
      _start = position;
      _downTime = time;
      _maxCount = 1;
      _multiMoved = false;
      _swipeDone = false;
      actions.armLongPress();
      return;
    }
    _pointers[pointer] = position;
    _downPositions[pointer] = position;
    switch (_phase) {
      case _Phase.dragging:
      case _Phase.ignore:
        // The drag stays with its finger; other fingers do nothing.
        return;
      case _Phase.scrolling:
        actions.scrollEnd(time, glide: false);
        break;
      case _Phase.pending:
      case _Phase.pressed:
        actions.disarmLongPress();
        break;
      default:
        break;
    }
    _phase = _Phase.multi;
    _maxCount = max(_maxCount, _pointers.length);
    _rebaseMulti();
  }

  void pointerMove(int pointer, Offset position, double time) {
    final last = _pointers[pointer];
    if (last == null) return;
    _pointers[pointer] = position;
    switch (_phase) {
      case _Phase.pending:
        if ((position - _start).distance > moveSlop) {
          actions.disarmLongPress();
          _phase = _Phase.scrolling;
          actions.scrollStart(_start);
          actions.scrollBy(position - _start, time);
        }
        break;
      case _Phase.scrolling:
        actions.scrollBy(position - last, time);
        break;
      case _Phase.pressed:
        if ((position - _start).distance > dragSlop) {
          _phase = _Phase.dragging;
          actions.dragStart(_start);
          actions.dragMove(position);
        }
        break;
      case _Phase.dragging:
        if (pointer == _primary) actions.dragMove(position);
        break;
      case _Phase.multi:
        _multiMove();
        break;
      default:
        break;
    }
  }

  void _multiMove() {
    final centroid = _centroid;
    final span = _span;
    if (!_multiMoved) {
      final moved = (centroid - _multiStartCentroid).distance > moveSlop ||
          (span - _multiStartSpan).abs() > moveSlop;
      if (!moved) return;
      _multiMoved = true;
      if (_pointers.length != 3) {
        // Start from here, so that the view does not jump by the slop.
        _lastCentroid = centroid;
        _lastSpan = span;
        return;
      }
    }
    if (_pointers.length == 2 && _maxCount == 2) {
      final factor = _lastSpan > 20 && span > 20 ? span / _lastSpan : 1.0;
      actions.zoomPan(factor, centroid, centroid - _lastCentroid);
    } else if (_pointers.length == 3 && _maxCount == 3 && !_swipeDone) {
      final d = centroid - _multiStartCentroid;
      if (d.dy.abs() > swipeDistance && d.dy.abs() > d.dx.abs()) {
        _swipeDone = true;
        actions.showBars(d.dy < 0);
      }
    }
    _lastCentroid = centroid;
    _lastSpan = span;
  }

  void pointerUp(int pointer, double time) {
    if (_pointers.remove(pointer) == null) return;
    switch (_phase) {
      case _Phase.pending:
        actions.disarmLongPress();
        _phase = _Phase.idle;
        if (!_braked) _tap(_start, time);
        break;
      case _Phase.scrolling:
        _phase = _Phase.idle;
        actions.scrollEnd(time, glide: true);
        break;
      case _Phase.pressed:
        _phase = _Phase.idle;
        actions.rightClick(_start);
        break;
      case _Phase.dragging:
        if (pointer == _primary) {
          actions.dragEnd();
          _phase = _pointers.isEmpty ? _Phase.idle : _Phase.ignore;
        }
        break;
      case _Phase.multi:
        if (_pointers.isNotEmpty) {
          _rebaseMulti();
          break;
        }
        _phase = _Phase.idle;
        if (!_multiMoved && time - _downTime <= multiTapMaxTime) {
          if (_maxCount == 2) {
            var sum = Offset.zero;
            for (final p in _downPositions.values) {
              sum += p;
            }
            actions.rightClick(sum / _downPositions.length.toDouble());
          } else if (_maxCount == 3) {
            actions.toggleKeyboard();
          }
        }
        break;
      case _Phase.ignore:
        if (_pointers.isEmpty) _phase = _Phase.idle;
        break;
      default:
        break;
    }
  }

  /// A pointer was taken away by the system: end what is going on, send no click.
  void pointerCancel(int pointer) {
    if (!_pointers.containsKey(pointer)) return;
    switch (_phase) {
      case _Phase.pending:
      case _Phase.pressed:
        actions.disarmLongPress();
        break;
      case _Phase.scrolling:
        actions.scrollEnd(0, glide: false);
        break;
      case _Phase.dragging:
        actions.dragEnd();
        break;
      default:
        break;
    }
    _pointers.clear();
    _phase = _Phase.idle;
  }

  /// The long-press timer fired.
  void longPressElapsed() {
    if (_phase != _Phase.pending) return;
    _phase = _Phase.pressed;
    actions.haptic();
  }

  void _tap(Offset position, double time) {
    final last = _lastTapPosition;
    if (last != null &&
        time - _lastTapTime <= doubleTapMaxTime &&
        (position - last).distance <= doubleTapSlop) {
      // The second tap of a double tap lands on the first, so that the remote
      // side sees a double click.
      position = last;
      _lastTapPosition = null;
    } else {
      _lastTapPosition = position;
      _lastTapTime = time;
    }
    actions.leftClick(position);
  }
}
