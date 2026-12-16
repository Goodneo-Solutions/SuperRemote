// SuperRemote: a window dragged out of a desktop session and dropped back (docs/DESIGN.md 3.6b).
import 'dart:ui';

import 'package:flutter_hbb/common/window_drag.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  test('the device names the window the pointer held, or none', () {
    expect(DraggedWindow.parse(null), isNull);
    expect(DraggedWindow.parse(''), isNull);
    expect(DraggedWindow.parse('not json'), isNull);
    expect(DraggedWindow.parse('{"id":""}'), isNull);
    expect(DraggedWindow.parse('{"id":"0"}'), isNull);

    final w = DraggedWindow.parse(
        '{"id":"18446744073709551608","app":"Notes","title":"A","width":800,'
        '"height":600,"scale":2.0,"grab_x":100,"grab_y":20}')!;
    // A u64 stays text: it is never computed with.
    expect(w.id, '18446744073709551608');
    expect(w.name, 'Notes - A');
    expect((w.width, w.height), (800, 600));
    // A Retina picture has two pixels to the unit: the pointer holds it 50 x 10 from its corner.
    expect(w.localGrab, const Offset(50, 10));

    // A device that sends no scale, or a senseless one, has one pixel to the unit.
    expect(DraggedWindow.parse('{"id":"7","grab_x":30}')!.localGrab,
        const Offset(30, 0));
    expect(DraggedWindow.parse('{"id":"7","scale":0,"grab_x":30}')!.scale, 1);
    expect(DraggedWindow.parse('{"id":"7","title":"Only"}')!.name, 'Only');
  });

  test('the pointer is outside the picture only beyond its edge', () {
    const rect = Rect.fromLTWH(100, 50, 1920, 1080);
    expect(distanceOutside(rect, const Offset(100, 50)), 0);
    expect(distanceOutside(rect, const Offset(2020, 1130)), 0);
    expect(distanceOutside(rect, const Offset(500, 500)), 0);
    expect(distanceOutside(rect, const Offset(40, 500)), 60);
    expect(distanceOutside(rect, const Offset(500, 1150)), 20);
    expect(distanceOutside(rect, const Offset(97, 46)), 5);
  });

  test('the pointer is at the edge of the view only within the margin', () {
    const size = Size(1000, 600);
    expect(atViewEdge(size, const Offset(500, 300)), isFalse);
    expect(atViewEdge(size, const Offset(2, 300)), isTrue);
    expect(atViewEdge(size, const Offset(500, 0)), isTrue);
    expect(atViewEdge(size, const Offset(998, 300)), isTrue);
    expect(atViewEdge(size, const Offset(500, 598)), isTrue);
    expect(atViewEdge(size, const Offset(500, 596)), isFalse);
    expect(atViewEdge(size, const Offset(-5, 300)), isTrue);
  });

  test('how far a point lies inside the picture from its nearest edge', () {
    const rect = Rect.fromLTWH(0, 0, 3840, 2160);
    expect(distanceInside(rect, const Offset(1920, 4)), 4);
    expect(distanceInside(rect, const Offset(3830, 1000)), 10);
    expect(distanceInside(rect, const Offset(1920, 1080)), 1080);
    expect(distanceInside(rect, const Offset(-3, 100)), 0);
  });

  test('a placed window can be taken hold of again', () {
    const display = Rect.fromLTWH(0, 0, 1920, 1080);
    const window = Size(800, 600);
    // Where it was asked for, when that leaves enough of it on the display.
    expect(placedWindowCorner(const Offset(300, 200), window, display),
        const Offset(300, 200));
    // Its top edge never above the display, nor too far down.
    expect(placedWindowCorner(const Offset(300, -80), window, display).dy, 0);
    expect(placedWindowCorner(const Offset(300, 2000), window, display).dy,
        1080 - kPlacedWindowKeptHeight);
    // A part of its width stays on either side.
    expect(placedWindowCorner(const Offset(-5000, 10), window, display).dx,
        -(800 - kPlacedWindowKeptWidth));
    expect(placedWindowCorner(const Offset(5000, 10), window, display).dx,
        1920 - kPlacedWindowKeptWidth);
    // A second display left of the first has its own edges.
    const left = Rect.fromLTWH(-1920, 0, 1920, 1080);
    expect(placedWindowCorner(const Offset(-1000, 40), window, left),
        const Offset(-1000, 40));
    // A window narrower than the kept part is kept whole.
    expect(
        placedWindowCorner(const Offset(-500, 10), const Size(80, 60), display)
            .dx,
        0);
  });

  test('the local window keeps the picture under the pointer', () {
    // macOS and Linux: frames in logical pixels.
    expect(
        followFrameCorner(
            pointer: const Offset(1000, 500),
            grab: const Offset(50, 10),
            barHeight: 28,
            frameScale: 1),
        const Offset(950, 462));
    // Windows at 150 %: frames in physical pixels.
    expect(
        followFrameCorner(
            pointer: const Offset(1500, 750),
            grab: const Offset(50, 10),
            barHeight: 28,
            frameScale: 1.5),
        const Offset(1425, 693));
  });
}
