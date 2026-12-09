import 'dart:ui';

import 'package:flutter_hbb/common/widgets/scroll_touch.dart';
import 'package:flutter_test/flutter_test.dart';

class _Actions implements ScrollTouchActions {
  final log = <String>[];
  bool gliding = false;
  bool armed = false;

  @override
  void armLongPress() => armed = true;
  @override
  void disarmLongPress() => armed = false;
  @override
  bool get isGliding => gliding;
  @override
  void stopGlide() {
    gliding = false;
    log.add('stopGlide');
  }

  String _p(Offset o) => '${o.dx.round()},${o.dy.round()}';

  @override
  void leftClick(Offset position) => log.add('left ${_p(position)}');
  @override
  void rightClick(Offset position) => log.add('right ${_p(position)}');
  @override
  void haptic() => log.add('haptic');
  @override
  void scrollStart(Offset position) => log.add('scrollStart ${_p(position)}');
  @override
  void scrollBy(Offset delta, double time) => log.add('scroll ${_p(delta)}');
  @override
  void scrollEnd(double time, {required bool glide}) =>
      log.add('scrollEnd glide=$glide');
  @override
  void dragStart(Offset position) => log.add('dragStart ${_p(position)}');
  @override
  void dragMove(Offset position) => log.add('dragMove ${_p(position)}');
  @override
  void dragEnd() => log.add('dragEnd');
  @override
  void zoomPan(double factor, Offset focal, Offset pan) =>
      log.add('zoom ${factor.toStringAsFixed(2)} pan ${_p(pan)}');
  @override
  void toggleKeyboard() => log.add('keyboard');
  @override
  void showBars(bool show) => log.add('bars $show');
}

void main() {
  group('ScrollInertia', () {
    test('a fast swipe glides, slows down and ends', () {
      final inertia = ScrollInertia();
      // 10 px every 10 ms: 1000 px/s downwards.
      for (var i = 0; i < 6; i++) {
        inertia.addSample(i * 0.01, const Offset(0, 10));
      }
      expect(inertia.release(0.055), isTrue);
      expect(inertia.velocity.dx, 0);
      expect(inertia.velocity.dy, closeTo(1000, 250));

      var travelled = 0.0;
      var steps = 0;
      var last = double.infinity;
      while (true) {
        final step = inertia.step(1 / 60);
        if (step == null) break;
        expect(step.dy, lessThan(last));
        last = step.dy;
        travelled += step.dy;
        steps++;
        expect(steps, lessThan(1000));
      }
      expect(inertia.isGliding, isFalse);
      expect(travelled, greaterThan(100));
      expect(steps, greaterThan(20));
    });

    test('the glide does not depend on the frame rate', () {
      double run(double dt) {
        final inertia = ScrollInertia();
        for (var i = 0; i < 6; i++) {
          inertia.addSample(i * 0.01, const Offset(0, 10));
        }
        inertia.release(0.055);
        var travelled = 0.0;
        Offset? step;
        while ((step = inertia.step(dt)) != null) {
          travelled += step!.dy;
        }
        return travelled;
      }

      final at60 = run(1 / 60);
      final at120 = run(1 / 120);
      expect((at60 - at120).abs() / at60, lessThan(0.08));
    });

    test('a slow drag or a finger that rested starts no glide', () {
      final slow = ScrollInertia();
      for (var i = 0; i < 6; i++) {
        slow.addSample(i * 0.01, const Offset(0, 1));
      }
      expect(slow.release(0.055), isFalse);
      expect(slow.step(1 / 60), isNull);

      final rested = ScrollInertia();
      for (var i = 0; i < 6; i++) {
        rested.addSample(i * 0.01, const Offset(0, 10));
      }
      expect(rested.release(0.3), isFalse);
    });

    test('the speed is capped and a mostly vertical swipe stays vertical', () {
      final inertia = ScrollInertia();
      for (var i = 0; i < 6; i++) {
        inertia.addSample(i * 0.01, const Offset(20, 200));
      }
      expect(inertia.release(0.052), isTrue);
      expect(inertia.velocity.dx, 0);
      expect(inertia.velocity.dy, closeTo(ScrollInertia.maxSpeed, 0.001));
    });

    test('reset stops a glide', () {
      final inertia = ScrollInertia();
      for (var i = 0; i < 6; i++) {
        inertia.addSample(i * 0.01, const Offset(0, 10));
      }
      inertia.release(0.055);
      inertia.reset();
      expect(inertia.step(1 / 60), isNull);
    });
  });

  test('ScrollRemainder keeps the fractions', () {
    final r = ScrollRemainder();
    var sum = 0;
    for (var i = 0; i < 10; i++) {
      sum += r.take(0, 0.25).y;
    }
    expect(sum, 2);
    expect(r.take(0, 0.5).y, 1);
    expect(r.take(-1.5, 0).x, -1);
    expect(r.take(-0.5, 0).x, -1);
  });

  group('zoomPanWithin', () {
    const view = Size(400, 800);
    const image = Size(1600, 900);
    const fit = 0.25;
    const fitted = CanvasPlacement(fit, 0, (800 - 900 * fit) / 2);

    CanvasPlacement zoom(CanvasPlacement from, double factor,
            {Offset focal = const Offset(200, 400),
            Offset pan = Offset.zero}) =>
        zoomPanWithin(
            from: from,
            factor: factor,
            focal: focal,
            pan: pan,
            minScale: fit,
            maxScale: fit * 5,
            view: view,
            image: image);

    test('the scale stays between the fitted view and five times it', () {
      expect(zoom(fitted, 0.5).scale, fit);
      expect(zoom(fitted, 100).scale, fit * 5);
      expect(zoom(fitted, 2).scale, fit * 2);
    });

    test('the point under the fingers stays where it is', () {
      const focal = Offset(100, 420);
      final to = zoom(fitted, 2, focal: focal);
      final before = (focal.dx - fitted.x) / fitted.scale;
      final after = (focal.dx - to.x) / to.scale;
      expect(after, closeTo(before, 1e-9));
    });

    test('the fitted picture cannot be panned away', () {
      final to = zoom(fitted, 1, pan: const Offset(120, -300));
      expect(to.x, fitted.x);
      expect(to.y, fitted.y);
    });

    test('a zoomed picture pans but leaves no gap', () {
      final zoomed = zoom(fitted, 4);
      final right = zoom(zoomed, 1, pan: const Offset(5000, 0));
      expect(right.x, 0);
      final left = zoom(zoomed, 1, pan: const Offset(-5000, 0));
      expect(left.x, view.width - image.width * zoomed.scale);
      final some = zoom(zoomed, 1, pan: const Offset(-30, 0));
      expect(some.x, zoomed.x - 30);
    });
  });

  group('ScrollTouchMachine', () {
    late _Actions a;
    late ScrollTouchMachine m;
    setUp(() {
      a = _Actions();
      m = ScrollTouchMachine(a);
    });

    test('a tap is a left click', () {
      m.pointerDown(1, const Offset(50, 60), 0);
      expect(a.armed, isTrue);
      m.pointerMove(1, const Offset(52, 61), 0.02);
      m.pointerUp(1, 0.08);
      expect(a.log, ['left 50,60']);
      expect(a.armed, isFalse);
      expect(m.isIdle, isTrue);
    });

    test('the second tap of a double tap clicks the spot of the first', () {
      m.pointerDown(1, const Offset(50, 60), 0);
      m.pointerUp(1, 0.05);
      m.pointerDown(2, const Offset(58, 66), 0.15);
      m.pointerUp(2, 0.2);
      m.pointerDown(3, const Offset(200, 300), 0.3);
      m.pointerUp(3, 0.35);
      expect(a.log, ['left 50,60', 'left 50,60', 'left 200,300']);
    });

    test('one finger moving scrolls and glides when it lifts', () {
      m.pointerDown(1, const Offset(100, 100), 0);
      m.pointerMove(1, const Offset(100, 105), 0.01);
      expect(a.log, isEmpty);
      m.pointerMove(1, const Offset(100, 120), 0.02);
      m.pointerMove(1, const Offset(100, 150), 0.03);
      m.pointerUp(1, 0.04);
      expect(a.log, [
        'scrollStart 100,100',
        'scroll 0,20',
        'scroll 0,30',
        'scrollEnd glide=true'
      ]);
      expect(a.armed, isFalse);
    });

    test('a tap during the glide stops it and is not a click', () {
      a.gliding = true;
      m.pointerDown(1, const Offset(100, 100), 0);
      m.pointerUp(1, 0.05);
      expect(a.log, ['stopGlide']);
      // The next tap clicks again.
      m.pointerDown(2, const Offset(100, 100), 1);
      m.pointerUp(2, 1.05);
      expect(a.log, ['stopGlide', 'left 100,100']);
    });

    test('a drag during the glide stops it and scrolls on', () {
      a.gliding = true;
      m.pointerDown(1, const Offset(100, 100), 0);
      m.pointerMove(1, const Offset(100, 130), 0.02);
      expect(a.log, ['stopGlide', 'scrollStart 100,100', 'scroll 0,30']);
    });

    test('long press then move drags with the left button', () {
      m.pointerDown(1, const Offset(100, 100), 0);
      m.longPressElapsed();
      m.pointerMove(1, const Offset(103, 100), 0.35);
      m.pointerMove(1, const Offset(120, 100), 0.4);
      m.pointerMove(1, const Offset(140, 110), 0.45);
      m.pointerUp(1, 0.5);
      expect(a.log, [
        'haptic',
        'dragStart 100,100',
        'dragMove 120,100',
        'dragMove 140,110',
        'dragEnd'
      ]);
      expect(m.isIdle, isTrue);
    });

    test('long press and release is a right click', () {
      m.pointerDown(1, const Offset(100, 100), 0);
      m.longPressElapsed();
      m.pointerUp(1, 0.6);
      expect(a.log, ['haptic', 'right 100,100']);
    });

    test('the long press does not fire once the finger scrolls', () {
      m.pointerDown(1, const Offset(100, 100), 0);
      m.pointerMove(1, const Offset(100, 140), 0.05);
      m.longPressElapsed();
      expect(a.log, ['scrollStart 100,100', 'scroll 0,40']);
    });

    test('a two-finger tap is a right click between the fingers', () {
      m.pointerDown(1, const Offset(100, 100), 0);
      m.pointerDown(2, const Offset(200, 100), 0.02);
      expect(a.armed, isFalse);
      m.pointerUp(1, 0.1);
      m.pointerUp(2, 0.12);
      expect(a.log, ['right 150,100']);
    });

    test('two fingers held long or moved are not a tap', () {
      m.pointerDown(1, const Offset(100, 100), 0);
      m.pointerDown(2, const Offset(200, 100), 0.02);
      m.pointerUp(1, 0.9);
      m.pointerUp(2, 0.92);
      expect(a.log, isEmpty);
    });

    test('two fingers pinch and pan the view, never the remote side', () {
      m.pointerDown(1, const Offset(100, 100), 0);
      m.pointerDown(2, const Offset(200, 100), 0.02);
      // Spread: the first move only passes the slop.
      m.pointerMove(1, const Offset(80, 100), 0.05);
      m.pointerMove(2, const Offset(220, 100), 0.06);
      expect(a.log.single, startsWith('zoom 1.17 pan 10,0'));
      a.log.clear();
      // Both fingers move down by 20: pan only.
      m.pointerMove(1, const Offset(80, 120), 0.07);
      m.pointerMove(2, const Offset(220, 120), 0.08);
      expect(a.log, ['zoom 1.01 pan 0,10', 'zoom 0.99 pan 0,10']);
      a.log.clear();
      // One finger lifts: the other does not scroll or click.
      m.pointerUp(2, 0.2);
      m.pointerMove(1, const Offset(80, 300), 0.25);
      m.pointerUp(1, 0.3);
      expect(a.log, isEmpty);
      expect(m.isIdle, isTrue);
    });

    test('a three-finger tap shows or hides the keyboard', () {
      m.pointerDown(1, const Offset(100, 100), 0);
      m.pointerDown(2, const Offset(200, 100), 0.02);
      m.pointerDown(3, const Offset(300, 100), 0.03);
      m.pointerUp(3, 0.1);
      m.pointerUp(1, 0.11);
      m.pointerUp(2, 0.12);
      expect(a.log, ['keyboard']);
    });

    test('a three-finger swipe up shows the bars, down hides them, once', () {
      void swipe(double dy) {
        m.pointerDown(1, const Offset(100, 400), 0);
        m.pointerDown(2, const Offset(200, 400), 0.02);
        m.pointerDown(3, const Offset(300, 400), 0.03);
        for (var step = 1; step <= 4; step++) {
          for (var p = 1; p <= 3; p++) {
            m.pointerMove(
                p, Offset(p * 100.0, 400 + dy * step / 4), 0.03 + step * 0.02);
          }
        }
        m.pointerUp(1, 0.2);
        m.pointerUp(2, 0.2);
        m.pointerUp(3, 0.2);
      }

      swipe(-120);
      expect(a.log, ['bars true']);
      a.log.clear();
      swipe(120);
      expect(a.log, ['bars false']);
    });

    test('a second finger during a drag does not end it', () {
      m.pointerDown(1, const Offset(100, 100), 0);
      m.longPressElapsed();
      m.pointerMove(1, const Offset(120, 100), 0.4);
      m.pointerDown(2, const Offset(300, 300), 0.5);
      m.pointerMove(1, const Offset(140, 100), 0.6);
      m.pointerUp(2, 0.7);
      m.pointerUp(1, 0.8);
      expect(a.log, [
        'haptic',
        'dragStart 100,100',
        'dragMove 120,100',
        'dragMove 140,100',
        'dragEnd'
      ]);
      expect(m.isIdle, isTrue);
    });

    test('a cancelled pointer releases the button and sends no click', () {
      m.pointerDown(1, const Offset(100, 100), 0);
      m.longPressElapsed();
      m.pointerMove(1, const Offset(120, 100), 0.4);
      m.pointerCancel(1);
      expect(a.log.last, 'dragEnd');
      a.log.clear();
      m.pointerDown(2, const Offset(100, 100), 1);
      m.pointerCancel(2);
      expect(a.log, isEmpty);
      expect(a.armed, isFalse);
    });
  });
}
