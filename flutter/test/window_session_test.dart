import 'dart:ui';

import 'package:flutter_hbb/common/window_session.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  group('the device\'s windows', () {
    const json = '[{"id":"18446744073709551000","app":"Notes","app_id":"com.example.notes",'
        '"title":"Shopping list","width":1600,"height":900,"minimized":true,"focused":false},'
        '{"id":"12","app":"Terminal","title":"zsh","width":800,"height":600,'
        '"minimized":false,"focused":true},'
        '{"id":"0","app":"Nothing"},'
        '{"app":"No id"},'
        '{"id":"13","app":"","title":"Untitled drawing","width":"640","height":"480"},'
        '"not a window"]';

    test('are read from the list event, ids kept as text', () {
      final windows = parseRemoteWindows(json);
      expect(windows.map((w) => w.id), ['18446744073709551000', '12', '13']);
      expect(windows[0].app, 'Notes');
      expect(windows[0].appId, 'com.example.notes');
      expect(windows[0].title, 'Shopping list');
      expect((windows[0].width, windows[0].height), (1600, 900));
      expect(windows[0].minimized, isTrue);
      expect(windows[1].focused, isTrue);
      expect((windows[2].width, windows[2].height), (640, 480));
    });

    test('nothing usable gives none', () {
      expect(parseRemoteWindows(null), isEmpty);
      expect(parseRemoteWindows(''), isEmpty);
      expect(parseRemoteWindows('{'), isEmpty);
      expect(parseRemoteWindows('{"id":"1"}'), isEmpty);
      expect(parseRemoteWindows('[]'), isEmpty);
    });

    test('are named by application and title', () {
      final windows = parseRemoteWindows(json);
      expect(windows[0].name, 'Notes - Shopping list');
      expect(windows[2].name, 'Untitled drawing');
      expect(const RemoteWindowEntry(id: '1', app: 'Calc').name, 'Calc');
      expect(const RemoteWindowEntry(id: '1', app: 'Calc', title: 'Calc').name,
          'Calc');
    });

    test('are filtered by every word, in the application or the title', () {
      final windows = parseRemoteWindows(json);
      List<String> ids(String q) =>
          filterRemoteWindows(windows, q).map((w) => w.id).toList();
      expect(ids(''), ['18446744073709551000', '12', '13']);
      expect(ids('   '), ['18446744073709551000', '12', '13']);
      expect(ids('notes'), ['18446744073709551000']);
      expect(ids('SHOPPING notes'), ['18446744073709551000']);
      expect(ids('zsh'), ['12']);
      expect(ids('t'), ['18446744073709551000', '12', '13']);
      expect(ids('notes zsh'), isEmpty);
      // The application's identifier is not searched: it is not shown.
      expect(ids('com.example'), isEmpty);
    });
  });

  group('the size of the picture', () {
    test('a Retina window is shown at its own size, not twice', () {
      expect(windowPictureLogicalSize(1600, 900, 2), const Size(800, 450));
      expect(windowPictureLogicalSize(1600, 900, 1), const Size(1600, 900));
      expect(windowPictureLogicalSize(1500, 900, 1.5), const Size(1000, 600));
    });

    test('a scale that says nothing counts as 1', () {
      for (final scale in [null, 0.0, -2.0, double.nan, double.infinity]) {
        expect(windowPictureScale(scale), 1.0);
      }
      expect(windowPictureLogicalSize(640, 480, 0), const Size(640, 480));
    });

    test('the picture asked for fills the content area', () {
      expect(windowPictureSizeFor(const Size(800, 450), 2),
          (width: 1600, height: 900));
      expect(windowPictureSizeFor(const Size(800.4, 450.6), 1),
          (width: 800, height: 451));
      expect(windowPictureSizeFor(const Size(1000, 600), 1.5),
          (width: 1500, height: 900));
      expect(windowPictureSizeFor(const Size(-5, 10), 1),
          (width: 0, height: 10));
    });

    test('the canvas undoes the device\'s scale', () {
      expect(
          windowSessionCanvasScale(
              content: const Size(800, 450), width: 1600, height: 900, scale: 2),
          0.5);
      expect(
          windowSessionCanvasScale(
              content: const Size(1200, 900), width: 800, height: 600, scale: 1),
          1.0);
      // No picture yet, or no content area yet.
      expect(
          windowSessionCanvasScale(
              content: Size.zero, width: 800, height: 600, scale: 2),
          0.5);
      expect(
          windowSessionCanvasScale(
              content: const Size(800, 600), width: 0, height: 0, scale: 1),
          1.0);
    });

    test('a pixel or two over is shrunk away, more is left to scroll', () {
      // 2 picture pixels wider than the content area: no scroll bar for that.
      final s = windowSessionCanvasScale(
          content: const Size(800, 600), width: 802, height: 600, scale: 1);
      expect(s, lessThan(1.0));
      expect(802 * s, closeTo(800, 1e-9));
      expect(600 * s, lessThanOrEqualTo(600));
      // The same at scale 2: one logical pixel over.
      final s2 = windowSessionCanvasScale(
          content: const Size(800, 600), width: 1602, height: 1200, scale: 2);
      expect(1602 * s2, closeTo(800, 1e-9));
      // A window that could not be made as small as asked keeps its own size.
      expect(
          windowSessionCanvasScale(
              content: const Size(800, 600), width: 900, height: 600, scale: 1),
          1.0);
    });
  });

  group('the local window\'s frame', () {
    const screen = Rect.fromLTWH(0, 25, 1440, 875);

    test('takes the picture plus what the window has around its content', () {
      // 30 px of tab bar and borders above the content, 2 px at each side.
      final frame = windowSessionFrame(
        frame: const Rect.fromLTWH(100, 100, 964, 670),
        content: const Size(960, 640),
        picture: const Size(800, 450),
        screen: screen,
      );
      expect(frame, const Rect.fromLTWH(100, 100, 804, 480));
    });

    test('is never larger than the screen and stays on it', () {
      final frame = windowSessionFrame(
        frame: const Rect.fromLTWH(900, 600, 964, 670),
        content: const Size(960, 640),
        picture: const Size(3000, 2000),
        screen: screen,
      );
      expect(frame, screen);
      final moved = windowSessionFrame(
        frame: const Rect.fromLTWH(1000, 700, 964, 670),
        content: const Size(960, 640),
        picture: const Size(800, 450),
        screen: screen,
      );
      expect(moved.size, const Size(804, 480));
      expect(moved.right, screen.right);
      expect(moved.bottom, screen.bottom);
    });

    test('is in the window system\'s units where those are physical pixels', () {
      // Windows at 150 %: the frame is in physical pixels, the content in logical ones.
      final frame = windowSessionFrame(
        frame: const Rect.fromLTWH(0, 0, 1456, 1009),
        content: const Size(960, 640),
        picture: const Size(800, 400),
        screen: const Rect.fromLTWH(0, 0, 2880, 1740),
        frameScale: 1.5,
      );
      // 16 x 49 physical pixels of chrome.
      expect(frame.size, const Size(800 * 1.5 + 16, 400 * 1.5 + 49));
    });

    test('a tiny picture leaves a window one can still hold', () {
      final frame = windowSessionFrame(
        frame: const Rect.fromLTWH(10, 40, 964, 670),
        content: const Size(960, 640),
        picture: const Size(20, 10),
        screen: screen,
      );
      expect(frame.size, const Size(164, 150));
    });
  });

  group('resizing the remote window with the local one', () {
    late List<(int, int)> sent;
    late WindowSessionResizer resizer;

    setUp(() {
      sent = [];
      resizer = WindowSessionResizer(send: (w, h) => sent.add((w, h)));
    });
    tearDown(() => resizer.dispose());

    // The session opens: the device says the picture, the app sizes the window to it.
    Future<void> open(WidgetTester tester,
        {int width = 1600, int height = 900, double scale = 2}) async {
      resizer.onContentSize(const Size(960, 640));
      expect(resizer.onPicture(width, height, scale), isTrue);
      resizer.beginFit();
      resizer.onContentSize(Size(width / scale, height / scale));
      await tester.pump(const Duration(milliseconds: 400));
      resizer.endFit();
    }

    testWidgets('nothing is asked before the session has a picture',
        (tester) async {
      resizer.onContentSize(const Size(960, 640));
      resizer.onContentSize(const Size(900, 600));
      await tester.pump(const Duration(seconds: 1));
      expect(sent, isEmpty);
    });

    testWidgets('the window sized by the app asks for nothing', (tester) async {
      await open(tester);
      await tester.pump(const Duration(seconds: 1));
      expect(sent, isEmpty);
    });

    testWidgets('a resize by the person is asked for once, after the pause',
        (tester) async {
      await open(tester);
      resizer.onContentSize(const Size(820, 470));
      await tester.pump(const Duration(milliseconds: 200));
      resizer.onContentSize(const Size(900, 500));
      await tester.pump(const Duration(milliseconds: 200));
      resizer.onContentSize(const Size(1000, 600));
      await tester.pump(const Duration(milliseconds: 249));
      expect(sent, isEmpty);
      await tester.pump(const Duration(milliseconds: 2));
      expect(sent, [(2000, 1200)]);
      await tester.pump(const Duration(seconds: 1));
      expect(sent, [(2000, 1200)]);
    });

    testWidgets('the device\'s answer does not ask again', (tester) async {
      await open(tester);
      resizer.onContentSize(const Size(1000, 600));
      await tester.pump(const Duration(milliseconds: 300));
      expect(sent, [(2000, 1200)]);
      // The picture comes back a pixel off: it fills the window, nothing to fit or ask.
      expect(resizer.onPicture(2001, 1199, 2), isFalse);
      // The view is laid out again for the new picture, at the same size.
      resizer.onContentSize(const Size(1000, 600));
      await tester.pump(const Duration(seconds: 1));
      expect(sent, [(2000, 1200)]);
    });

    testWidgets('a difference of a pixel or two is not asked for',
        (tester) async {
      await open(tester);
      resizer.onContentSize(const Size(801, 450.5));
      await tester.pump(const Duration(milliseconds: 300));
      expect(sent, isEmpty);
    });

    testWidgets(
        'a window that cannot take the size is asked once, then the local window follows it',
        (tester) async {
      await open(tester);
      resizer.onContentSize(const Size(200, 100));
      await tester.pump(const Duration(milliseconds: 300));
      expect(sent, [(400, 200)]);
      // The remote window has a smallest size. The person has stopped: fit the local window.
      expect(resizer.onPicture(600, 400, 2), isTrue);
      resizer.beginFit();
      resizer.onContentSize(const Size(300, 200));
      await tester.pump(const Duration(milliseconds: 400));
      resizer.endFit();
      await tester.pump(const Duration(seconds: 1));
      expect(sent, [(400, 200)]);
      expect(resizer.onPicture(600, 400, 2), isFalse);
    });

    testWidgets('the same refused size is not asked for twice in a row',
        (tester) async {
      await open(tester);
      resizer.onContentSize(const Size(200, 100));
      await tester.pump(const Duration(milliseconds: 300));
      // No answer from the device; the person nudges the window and comes back.
      resizer.onContentSize(const Size(200.6, 100));
      await tester.pump(const Duration(milliseconds: 300));
      expect(sent, [(400, 200)]);
    });

    testWidgets('while the person is still resizing, the local window is left alone',
        (tester) async {
      await open(tester);
      resizer.onContentSize(const Size(1000, 600));
      await tester.pump(const Duration(milliseconds: 300));
      expect(sent, [(2000, 1200)]);
      // The person goes on before the device has answered.
      resizer.onContentSize(const Size(1100, 700));
      expect(resizer.onPicture(2000, 1200, 2), isFalse);
      await tester.pump(const Duration(milliseconds: 300));
      expect(sent, [(2000, 1200), (2200, 1400)]);
    });

    testWidgets('a resize on the device is followed without asking back',
        (tester) async {
      await open(tester);
      // Someone resized the window on the device.
      expect(resizer.onPicture(1200, 800, 2), isTrue);
      resizer.beginFit();
      resizer.onContentSize(const Size(600, 400));
      await tester.pump(const Duration(milliseconds: 400));
      resizer.endFit();
      await tester.pump(const Duration(seconds: 1));
      expect(sent, isEmpty);
    });

    testWidgets(
        'a window the screen could not hold asks for nothing until the person resizes it',
        (tester) async {
      resizer.onContentSize(const Size(960, 640));
      expect(resizer.onPicture(6000, 4000, 2), isTrue);
      resizer.beginFit();
      // The screen holds 1400 x 800 of the 3000 x 2000 the picture would take.
      resizer.onContentSize(const Size(1400, 800));
      await tester.pump(const Duration(milliseconds: 400));
      resizer.endFit();
      await tester.pump(const Duration(seconds: 1));
      expect(sent, isEmpty);
      resizer.onContentSize(const Size(1300, 800));
      await tester.pump(const Duration(milliseconds: 300));
      expect(sent, [(2600, 1600)]);
    });

    testWidgets('a session whose first picture already fills the window follows the person',
        (tester) async {
      resizer.onContentSize(const Size(800, 450));
      expect(resizer.onPicture(1600, 900, 2), isFalse);
      resizer.onContentSize(const Size(900, 450));
      await tester.pump(const Duration(milliseconds: 300));
      expect(sent, [(1800, 900)]);
    });

    testWidgets('nothing is asked after the session is closed', (tester) async {
      await open(tester);
      resizer.onContentSize(const Size(1000, 600));
      resizer.dispose();
      await tester.pump(const Duration(seconds: 1));
      expect(sent, isEmpty);
    });
  });
}
