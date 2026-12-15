// SuperRemote: single-window sessions (docs/DESIGN.md 3.6), the controller's rules that need
// nothing of the app: the list of a device's windows, how large the local window is for a
// remote picture, and when a resize of the local window is asked of the remote one.
import 'dart:async';
import 'dart:convert';
import 'dart:math' as math;
import 'dart:ui' show Rect, Size;

/// Whether this window of the app shows a single-window session. Such a window holds one
/// session and is never used for a desktop session, so its place on the screen is not the
/// peer's remembered one. Set once, when the window is created.
bool isWindowSessionWindow = false;

/// When the app itself last moved this window (a dragged window follows the pointer of the
/// session it was dragged out of, docs/DESIGN.md 3.6b): its moves are not the person's then.
DateTime? windowSessionFollowedAt;

/// Called when this window of the app was moved, in a window session's window.
void Function()? onWindowSessionWindowMoved;

/// One window of the device, as `Message.window_list` names it. The id is the device's u64
/// in decimal: it does not fit a JavaScript number and is never computed with.
class RemoteWindowEntry {
  final String id;
  final String app;
  final String appId;
  final String title;

  /// The size of the window's picture, in pixels.
  final int width;
  final int height;
  final bool minimized;
  final bool focused;

  const RemoteWindowEntry({
    required this.id,
    this.app = '',
    this.appId = '',
    this.title = '',
    this.width = 0,
    this.height = 0,
    this.minimized = false,
    this.focused = false,
  });

  static RemoteWindowEntry? fromJson(dynamic j) {
    if (j is! Map) return null;
    final id = (j['id'] ?? '').toString();
    if (id.isEmpty || id == '0') return null;
    int number(dynamic v) =>
        v is num ? v.toInt() : int.tryParse(v?.toString() ?? '') ?? 0;
    return RemoteWindowEntry(
      id: id,
      app: (j['app'] ?? '').toString(),
      appId: (j['app_id'] ?? '').toString(),
      title: (j['title'] ?? '').toString(),
      width: number(j['width']),
      height: number(j['height']),
      minimized: j['minimized'] == true,
      focused: j['focused'] == true,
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
}

/// The windows of a `window_list` event (`windows` is a JSON array). Entries that name no
/// window are left out; anything that is not a list gives none.
List<RemoteWindowEntry> parseRemoteWindows(String? windows) {
  if (windows == null || windows.isEmpty) return [];
  dynamic decoded;
  try {
    decoded = jsonDecode(windows);
  } catch (_) {
    return [];
  }
  if (decoded is! List) return [];
  return decoded
      .map(RemoteWindowEntry.fromJson)
      .whereType<RemoteWindowEntry>()
      .toList();
}

/// The windows the search field leaves: every word of the query is in the application's name
/// or the title, whatever the case. The order is the device's.
List<RemoteWindowEntry> filterRemoteWindows(
    List<RemoteWindowEntry> windows, String query) {
  final words = query
      .toLowerCase()
      .split(RegExp(r'\s+'))
      .where((w) => w.isNotEmpty)
      .toList();
  if (words.isEmpty) return List.of(windows);
  return windows.where((w) {
    final text = '${w.app} ${w.title}'.toLowerCase();
    return words.every(text.contains);
  }).toList();
}

/// The device's scale of a picture, never zero: 2 for a Retina window, whose picture has twice
/// the pixels of its size on the device's screen.
double windowPictureScale(double? scale) =>
    (scale == null || !scale.isFinite || scale <= 0) ? 1.0 : scale;

/// The size the picture takes in the local window, in logical pixels: the remote window's own
/// size on its screen, so a Retina window is not shown at twice its size.
Size windowPictureLogicalSize(int width, int height, double? scale) {
  final s = windowPictureScale(scale);
  return Size(width / s, height / s);
}

/// The picture size, in pixels, that fills a content area of the local window.
({int width, int height}) windowPictureSizeFor(Size content, double? scale) {
  final s = windowPictureScale(scale);
  return (
    width: math.max(0, (content.width * s).round()),
    height: math.max(0, (content.height * s).round()),
  );
}

/// How much the canvas enlarges a picture pixel. It is the device's scale undone; when that
/// leaves the picture a pixel or two (of the picture) larger than the content area - sizes are
/// rounded on both machines - the picture is shrunk by that little, so no scroll bar appears.
double windowSessionCanvasScale({
  required Size content,
  required int width,
  required int height,
  required double? scale,
  double tolerance = 2,
}) {
  final base = 1.0 / windowPictureScale(scale);
  if (width <= 0 || height <= 0 || content.isEmpty) return base;
  final overW = width * base - content.width;
  final overH = height * base - content.height;
  if (overW <= 0 && overH <= 0) return base;
  if (overW > tolerance * base || overH > tolerance * base) return base;
  return math.min(content.width / width, content.height / height);
}

/// The frame of the local window that shows a picture at its own size.
///
/// [frame] is the window now and [content] its content area in logical pixels; [frameScale]
/// is how many frame units one logical pixel is (the screen's scale on Windows, where window
/// frames are in physical pixels, and 1 elsewhere). The window keeps its top left corner where
/// the screen allows, is never larger than [screen], and never smaller than [minContent].
Rect windowSessionFrame({
  required Rect frame,
  required Size content,
  required Size picture,
  required Rect screen,
  double frameScale = 1.0,
  Size minContent = const Size(160, 120),
}) {
  final k = frameScale > 0 ? frameScale : 1.0;
  // What the window has around its content: borders, the tab bar, the title bar.
  final chromeW = math.max(0.0, frame.width - content.width * k);
  final chromeH = math.max(0.0, frame.height - content.height * k);
  var width = math.max(picture.width, minContent.width) * k + chromeW;
  var height = math.max(picture.height, minContent.height) * k + chromeH;
  if (screen.width > 0) width = math.min(width, screen.width);
  if (screen.height > 0) height = math.min(height, screen.height);
  var left = frame.left;
  var top = frame.top;
  if (screen.width > 0 && screen.height > 0) {
    if (left + width > screen.right) left = screen.right - width;
    if (top + height > screen.bottom) top = screen.bottom - height;
    if (left < screen.left) left = screen.left;
    if (top < screen.top) top = screen.top;
  }
  return Rect.fromLTWH(left, top, width, height);
}

/// Decides when the remote window is asked to take the size of the local one.
///
/// The person resizes the local window; after [pause] without another change the remote window
/// is asked for the picture size that fills the content area ([send]). The device answers with
/// the picture's new size ([onPicture]). Nothing here can go round in a circle:
///  - a size is asked for only after the content area was changed by the person - changes made
///    while the app itself sizes the window ([beginFit] .. [endFit]) do not count;
///  - nothing is asked when the picture already fills the content area, to within [tolerance]
///    picture pixels;
///  - the same size is not asked for twice in a row, so a window that cannot take a size (it
///    has a smallest size, or cannot be resized) is asked once.
class WindowSessionResizer {
  final void Function(int width, int height) send;
  final Duration pause;
  final int tolerance;

  WindowSessionResizer({
    required this.send,
    this.pause = const Duration(milliseconds: 250),
    this.tolerance = 2,
  });

  double _scale = 1.0;
  int _pictureWidth = 0;
  int _pictureHeight = 0;
  Size? _content;
  ({int width, int height})? _asked;
  bool _changedByPerson = false;
  bool _changedSinceAsked = false;
  int _fitting = 0;
  bool _ready = false;
  Timer? _timer;

  double get scale => _scale;
  int get pictureWidth => _pictureWidth;
  int get pictureHeight => _pictureHeight;
  bool get hasPicture => _pictureWidth > 0 && _pictureHeight > 0;

  bool _near(int a, int b) => (a - b).abs() <= tolerance;

  bool _fills(Size content) {
    final want = windowPictureSizeFor(content, _scale);
    return _near(want.width, _pictureWidth) &&
        _near(want.height, _pictureHeight);
  }

  /// The content area of the local window has this size now.
  void onContentSize(Size content) {
    final last = _content;
    if (last != null &&
        (last.width - content.width).abs() < 0.01 &&
        (last.height - content.height).abs() < 0.01) {
      return;
    }
    _content = content;
    if (!_ready || _fitting > 0) return;
    _changedByPerson = true;
    _changedSinceAsked = true;
    _timer?.cancel();
    _timer = Timer(pause, _ask);
  }

  void _ask() {
    _timer = null;
    final content = _content;
    if (!_changedByPerson || !_ready || _fitting > 0 || content == null) return;
    _changedByPerson = false;
    if (!hasPicture || content.isEmpty) return;
    if (_fills(content)) {
      _asked = null;
      return;
    }
    final want = windowPictureSizeFor(content, _scale);
    final asked = _asked;
    if (asked != null &&
        _near(asked.width, want.width) &&
        _near(asked.height, want.height)) {
      return;
    }
    _asked = want;
    _changedSinceAsked = false;
    send(want.width, want.height);
  }

  /// The device says the picture has this size (at login, and after every resize of the
  /// window, whoever resized it). Answers whether the local window should be given the
  /// picture's size now: not when the picture already fills it, and not while the person is
  /// still resizing (another size is about to be asked for).
  bool onPicture(int width, int height, double? scale) {
    _pictureWidth = width;
    _pictureHeight = height;
    _scale = windowPictureScale(scale);
    if (!hasPicture) return false;
    final content = _content;
    if (content != null && _fills(content)) {
      _asked = null;
      // Nothing to fit: the person's resizes are followed from here on.
      if (_fitting == 0) _ready = true;
      return false;
    }
    if (_ready && _asked != null && _changedSinceAsked) return false;
    return true;
  }

  /// The app is about to size the local window itself.
  void beginFit() {
    _fitting++;
    _timer?.cancel();
    _timer = null;
    _changedByPerson = false;
  }

  /// The app has sized the local window, and the window has had the time to report it. From
  /// the first fit on, the person's resizes are followed.
  void endFit() {
    if (_fitting > 0) _fitting--;
    if (_fitting == 0) {
      _ready = true;
      _changedByPerson = false;
      _changedSinceAsked = false;
    }
  }

  void dispose() {
    _timer?.cancel();
    _timer = null;
  }
}

/// The most windows "Open all" opens at once: each is a connection of its own.
const int kRemoteWindowsOpenAllMax = 12;
