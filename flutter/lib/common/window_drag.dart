// SuperRemote: a window dragged out of a desktop session into a session of its own, and dropped
// back into it (docs/DESIGN.md 3.6b) - the rules that need nothing of the app.
import 'dart:convert';
import 'dart:math' as math;
import 'dart:ui' show Offset, Rect, Size;

/// How far the pointer leaves the picture, in logical pixels of the local screen, before the
/// device is asked which window it holds. The remote pointer stops at the picture's edge, so a
/// window pushed against that edge is not taken by a small overshoot.
const double kWindowDragOutDistance = 48;

/// Where the pointer cannot leave the picture - the picture reaches the edge of the local screen,
/// in full screen or with the window against that edge - a window held against that edge for
/// [kWindowDragOutEdgeRest] is taken as well: the pointer within [kWindowDragOutViewEdge] of an
/// edge of this window's view, and on or within [kWindowDragOutPictureEdge] of the picture's edge
/// (logical pixels of the local screen).
const double kWindowDragOutViewEdge = 3;
const double kWindowDragOutPictureEdge = 8;
const Duration kWindowDragOutEdgeRest = Duration(milliseconds: 500);

/// Whether [p] lies within [margin] of an edge of a view of [size], or beyond it.
bool atViewEdge(Size size, Offset p, [double margin = kWindowDragOutViewEdge]) =>
    p.dx <= margin ||
    p.dy <= margin ||
    p.dx >= size.width - margin ||
    p.dy >= size.height - margin;

/// How far [p] lies inside [rect] from its nearest edge; 0 on or outside it.
double distanceInside(Rect rect, Offset p) {
  if (!rect.contains(p)) return 0;
  return math.max(
      0.0,
      [p.dx - rect.left, rect.right - p.dx, p.dy - rect.top, rect.bottom - p.dy]
          .reduce(math.min));
}

/// How long the device has to say which window the pointer holds.
const Duration kWindowDragOutAnswerTimeout = Duration(seconds: 2);

/// How long a window of the app must rest after it was moved before it is dropped where it is.
const Duration kWindowSessionDropRest = Duration(milliseconds: 350);

/// How long after the app itself moved a window its moves are not taken as the person's.
const Duration kWindowSessionFollowQuiet = Duration(milliseconds: 1500);

/// How much of a placed window stays on the display: its top edge, and this much of its width.
const double kPlacedWindowKeptWidth = 120;
const double kPlacedWindowKeptHeight = 60;

/// The local option that turns dragging windows out off (`N`).
const String kOptionWindowDragOut = 'window-drag-out';

/// The window the device says the pointer was holding (`window_drag`).
class DraggedWindow {
  /// The device's u64 in decimal.
  final String id;
  final String app;
  final String title;

  /// The size of the window's picture, in pixels.
  final int width;
  final int height;

  /// Pixels of the picture per unit of the window's size on the device's screen.
  final double scale;

  /// Where the pointer held the window, in the picture's pixels.
  final int grabX;
  final int grabY;

  const DraggedWindow({
    required this.id,
    this.app = '',
    this.title = '',
    this.width = 0,
    this.height = 0,
    this.scale = 1,
    this.grabX = 0,
    this.grabY = 0,
  });

  /// The window of a `window_drag` event, or null when the device names none.
  static DraggedWindow? parse(String? window) {
    if (window == null || window.isEmpty) return null;
    dynamic j;
    try {
      j = jsonDecode(window);
    } catch (_) {
      return null;
    }
    if (j is! Map) return null;
    final id = (j['id'] ?? '').toString();
    if (id.isEmpty || id == '0') return null;
    int number(dynamic v) =>
        v is num ? v.toInt() : int.tryParse(v?.toString() ?? '') ?? 0;
    final scale = j['scale'];
    return DraggedWindow(
      id: id,
      app: (j['app'] ?? '').toString(),
      title: (j['title'] ?? '').toString(),
      width: number(j['width']),
      height: number(j['height']),
      scale: (scale is num && scale.isFinite && scale > 0)
          ? scale.toDouble()
          : 1.0,
      grabX: number(j['grab_x']),
      grabY: number(j['grab_y']),
    );
  }

  /// What the session's tab and window are called: "App - Title", or the one there is.
  String get name {
    final a = app.trim();
    final t = title.trim();
    if (a.isEmpty) return t;
    if (t.isEmpty || t == a) return a;
    return '$a - $t';
  }

  /// Where the pointer holds the window's picture in a local window that shows it at the
  /// remote window's own size, in logical pixels.
  Offset get localGrab => Offset(grabX / scale, grabY / scale);
}

/// How far [p] lies outside [rect]; 0 inside it or on its edge.
double distanceOutside(Rect rect, Offset p) {
  final dx = math.max(0.0, math.max(rect.left - p.dx, p.dx - rect.right));
  final dy = math.max(0.0, math.max(rect.top - p.dy, p.dy - rect.bottom));
  return math.sqrt(dx * dx + dy * dy);
}

/// Where a window's top left corner is put when it is asked to be at [corner] of [display]:
/// its top edge stays on the display and so does a part of its width, so it can be taken hold
/// of again. All in the session's own positions.
Offset placedWindowCorner(Offset corner, Size window, Rect display) {
  final keptWidth = math.min(kPlacedWindowKeptWidth, display.width);
  final keptHeight = math.min(kPlacedWindowKeptHeight, display.height);
  final minX = display.left - math.max(0.0, window.width - keptWidth);
  final maxX = display.right - keptWidth;
  final minY = display.top;
  final maxY = display.bottom - keptHeight;
  return Offset(
    corner.dx.clamp(minX, math.max(minX, maxX)).toDouble(),
    corner.dy.clamp(minY, math.max(minY, maxY)).toDouble(),
  );
}

/// The frame position (its top left corner) of the local window that shows a dragged window,
/// so that the pointer holds the picture where it held the remote window.
///
/// [pointer] is the pointer on the screen in frame units, [grab] where it holds the picture
/// in logical pixels, [barHeight] what the local window has above the picture, and
/// [frameScale] how many frame units one logical pixel is.
Offset followFrameCorner({
  required Offset pointer,
  required Offset grab,
  required double barHeight,
  required double frameScale,
}) =>
    Offset(
      pointer.dx - grab.dx * frameScale,
      pointer.dy - (grab.dy + barHeight) * frameScale,
    );
