// The page side of view_window_test.mjs: a desktop session on the fake core, pictures from the
// browser's own VP8 encoder, and a view moved to a window of its own and back. Each step is run
// by the test with a person's click standing behind it.

import { DesktopSession } from '/superremote.js';
import { made, FakeSocket, DISPLAY, WINDOW } from '/pkg/superremote_web_core.js';

const RED = [220, 30, 30], GREEN = [30, 200, 60], BLUE = [40, 60, 220], GREY = [128, 128, 128];

const check = (ok, what) => { if (!ok) throw new Error(what); };
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
async function until(test, what, ms = 4000) {
  const end = Date.now() + ms;
  while (Date.now() < end) { if (test()) return; await sleep(20); }
  throw new Error(`Waited in vain: ${what}`);
}

const pixel = (canvas, x = 200, y = 120) => Array.from(canvas.getContext('2d').getImageData(x, y, 1, 1).data.slice(0, 3));
const near = (a, b) => a.every((v, i) => Math.abs(v - b[i]) < 50);
const shows = (canvas, colour) => canvas.width === DISPLAY.width && near(pixel(canvas), colour);

// ---- pictures ----

const chunks = [];
const encoder = new VideoEncoder({ output: (chunk) => chunks.push(chunk), error: (e) => { throw e; } });
encoder.configure({ codec: 'vp8', width: DISPLAY.width, height: DISPLAY.height, bitrate: 2_000_000, latencyMode: 'realtime' });
let stamp = 0;

/** One picture of a colour as the core hands it to the page: codec, key, display, eight bytes, the data. */
async function picture(colour, key) {
  const drawn = new OffscreenCanvas(DISPLAY.width, DISPLAY.height);
  const context = drawn.getContext('2d');
  context.fillStyle = `rgb(${colour.join(',')})`;
  context.fillRect(0, 0, drawn.width, drawn.height);
  const frame = new VideoFrame(drawn, { timestamp: (stamp += 1) * 33000 });
  const have = chunks.length;
  encoder.encode(frame, { keyFrame: !!key });
  frame.close();
  await until(() => chunks.length > have, 'the encoder');
  const chunk = chunks[chunks.length - 1];
  check(!key || chunk.type === 'key', 'a key picture was asked for');
  const payload = new Uint8Array(11 + chunk.byteLength);
  payload.set([3, chunk.type === 'key' ? 1 : 0, 0]);
  chunk.copyTo(payload.subarray(11));
  return payload;
}

// ---- a session ----

async function begin(options) {
  const canvas = document.createElement('canvas');
  canvas.tabIndex = 0;
  canvas.style.cssText = 'display:block;width:320px;height:200px';
  document.body.appendChild(canvas);
  const one = { canvas, states: [], views: [] };
  one.session = new DesktopSession({
    rendezvous: 'wss://nowhere.invalid/id', relay: 'wss://nowhere.invalid/relay', serverKey: 'key',
    deviceId: '1', grant: 'grant', canvas, decoding: 4, WebSocket: FakeSocket,
    onState: (state) => one.states.push(state),
    onView: (told) => one.views.push(told),
    ...options,
  });
  await one.session.start();
  await until(() => one.session.live, 'the session admitted');
  one.core = made[made.length - 1];
  one.relay = one.session.relay;
  one.send = async (colour, key) => one.relay.arrive(await picture(colour, key));
  await one.send(RED, true);
  await until(() => one.session.state === 'desktop' && shows(canvas, RED), 'the first picture on the page');
  return one;
}

const called = (one, name) => one.core.calls.filter((call) => call[0] === name);

/** The pointer pressed in the middle across and a quarter down a canvas: where on the device? */
function press(one, canvas) {
  const win = canvas.ownerDocument.defaultView;
  const rect = canvas.getBoundingClientRect();
  const before = called(one, 'mouse').length;
  for (const name of ['pointerdown', 'pointerup']) {
    canvas.dispatchEvent(new win.PointerEvent(name, {
      clientX: rect.left + rect.width / 2, clientY: rect.top + rect.height / 4, button: 0, pointerId: 1, bubbles: true, cancelable: true,
    }));
  }
  const calls = called(one, 'mouse').slice(before);
  check(calls.length === 2, 'a press and a release reach the core');
  check(calls[0][1] === (1 | (1 << 3)) && calls[1][1] === (2 | (1 << 3)), 'the left button, down and up');
  check(Math.abs(calls[0][2] - (DISPLAY.x + DISPLAY.width / 2)) <= 1 && Math.abs(calls[0][3] - (DISPLAY.y + DISPLAY.height / 4)) <= 1,
    `the place on the device, got ${calls[0][2]},${calls[0][3]}`);
}

let a;
const report = {};

window.steps = [
  async function startsOnThePage() {
    check(DesktopSession.canPopOut === true, 'canPopOut');
    a = await begin();
    check(a.session.placeOf() === 'page', 'the view starts on the page');
    check(a.session.popIn() === false, 'nothing to bring back');
  },

  async function goesToAWindowOfItsOwn() {
    const decoder = a.session.main.decoder;
    const told = await a.session.popOut({ title: 'A device' });
    a.out = told;
    check(told.place === 'window' && told.reason === 'asked', 'the answer names the window');
    check(told.window && told.window !== window && !told.window.closed, 'another window');
    check(told.home === a.canvas && told.canvas !== a.canvas, 'the page keeps its canvas');
    check(told.canvas.ownerDocument === told.window.document, 'the canvas is the window\'s own');
    check(told.window.document.title === 'A device', 'the title');
    check(a.views.length === 1 && a.views[0].place === 'window', 'the page is told once');
    check(a.session.placeOf() === 'window' && a.session.placeOf(a.canvas) === 'window', 'placeOf');
    check(shows(told.canvas, RED), 'the picture went with the view');
    // The next picture is not a key picture: only the decoder that was running can show it.
    await a.send(GREEN, false);
    await until(() => shows(told.canvas, GREEN), 'the next picture in the window');
    check(shows(a.canvas, RED), 'the page\'s canvas keeps the last picture it had');
    check(a.session.main.decoder === decoder && decoder.state === 'configured', 'the decoder went on');
    check(called(a, 'refreshVideo').length === 0, 'no whole picture was asked for again');
    check(a.session.live && a.states[a.states.length - 1] === 'desktop', 'the session went on');
    check((await a.session.popOut()).window === told.window && a.views.length === 1, 'asked twice, one window');
  },

  async function takesInputInTheWindow() {
    const { canvas, window: win } = a.out;
    const rect = canvas.getBoundingClientRect();
    check(Math.abs(rect.width / rect.height - DISPLAY.width / DISPLAY.height) < 0.02, 'the picture keeps its shape');
    check(rect.left >= 0 && rect.top >= 0 && rect.right <= win.innerWidth + 1 && rect.bottom <= win.innerHeight + 1, 'the whole picture is in the window');
    report.window = `${win.innerWidth}x${win.innerHeight}, canvas ${Math.round(rect.width)}x${Math.round(rect.height)}`;
    press(a, canvas);

    canvas.dispatchEvent(new win.WheelEvent('wheel', { deltaY: 100, bubbles: true, cancelable: true }));
    const wheel = called(a, 'mouse').pop();
    check(wheel[1] === 3 && wheel[2] === 0 && wheel[3] === -1, 'the wheel');

    canvas.dispatchEvent(new win.KeyboardEvent('keydown', { key: 'a', code: 'KeyA', bubbles: true, cancelable: true }));
    canvas.dispatchEvent(new win.KeyboardEvent('keyup', { key: 'a', code: 'KeyA', bubbles: true, cancelable: true }));
    const keys = called(a, 'keyChar');
    check(keys.length === 2 && keys[0][1] === 97 && keys[0][2] === true && keys[1][2] === false, 'a key, down and up');

    canvas.focus();
    check(win.document.activeElement === canvas, 'the canvas has the window\'s keyboard');
    const carried = new win.DataTransfer();
    carried.setData('text/plain', 'copied here');
    win.document.dispatchEvent(new win.ClipboardEvent('paste', { clipboardData: carried, bubbles: true, cancelable: true }));
    check(called(a, 'clipboard').some((call) => call[1] === 'copied here'), 'what is pasted in the window goes to the device');

    // A move is sent with the window's own next frame.
    const moves = called(a, 'mouse').length;
    canvas.dispatchEvent(new win.PointerEvent('pointermove', { clientX: rect.left + 1, clientY: rect.top + 1, pointerId: 1, bubbles: true }));
    try {
      await until(() => called(a, 'mouse').length > moves, 'the move', 2000);
      const move = called(a, 'mouse').pop();
      check(move[1] === 0 && Math.abs(move[2] - DISPLAY.x) <= 2 && Math.abs(move[3] - DISPLAY.y) <= 2, 'the move\'s place');
      report.move = 'sent';
    } catch (e) {
      // A browser without a screen may give a window no frames at all.
      report.move = `not sent (${e.message})`;
      a.session.moved = null; a.session.moving = 0;
    }

    // The page's canvas no longer takes the pointer.
    const before = called(a, 'mouse').length;
    a.canvas.dispatchEvent(new PointerEvent('pointerdown', { clientX: 5, clientY: 5, button: 0, pointerId: 1, bubbles: true }));
    check(called(a, 'mouse').length === before, 'the page\'s canvas is quiet while the view is out');
  },

  async function comesBackWhenAsked() {
    const { canvas: away, window: win } = a.out;
    check(a.session.popIn() === true, 'popIn');
    const told = a.views[a.views.length - 1];
    check(a.views.length === 2 && told.place === 'page' && told.reason === 'asked' && told.canvas === a.canvas && told.window === window, 'the page is told');
    check(a.session.placeOf() === 'page', 'placeOf');
    check(shows(a.canvas, GREEN), 'the picture came back with the view');
    await until(() => win.closed, 'the window closed');
    await a.send(BLUE, false);
    await until(() => shows(a.canvas, BLUE), 'the next picture on the page');
    check(a.session.main.decoder.state === 'configured' && called(a, 'refreshVideo').length === 0, 'the decoder went on');
    press(a, a.canvas);
    const before = called(a, 'mouse').length;
    away.dispatchEvent(new PointerEvent('pointerdown', { clientX: 5, clientY: 5, button: 0, pointerId: 1, bubbles: true }));
    check(called(a, 'mouse').length === before, 'the window\'s canvas is quiet');
  },

  async function comesBackWhenThePersonClosesTheWindow() {
    const told = await a.session.popOut();
    await a.send(GREY, false);
    await until(() => shows(told.canvas, GREY), 'the picture in the window');
    told.window.close();
    await until(() => a.views[a.views.length - 1].place === 'page', 'the view back on the page');
    const last = a.views[a.views.length - 1];
    check(last.reason === 'closed' && last.canvas === a.canvas, 'the reason');
    check(a.session.live, 'the session went on');
    await a.send(RED, false);
    await until(() => shows(a.canvas, RED), 'the next picture on the page');
    press(a, a.canvas);
  },

  async function staysOnTopWhereTheBrowserCan() {
    report.pictureInPicture = DesktopSession.canPictureInPicture;
    if (!DesktopSession.canPictureInPicture) {
      const refused = await a.session.pictureInPicture().then(() => null, (e) => e);
      check(refused && refused.code === 'unsupported', 'refused where the browser has no such window');
      check(a.session.placeOf() === 'page' && a.session.live, 'nothing changed');
      return;
    }
    const events = a.views.length;
    const told = await a.session.pictureInPicture();
    check(told.place === 'pip' && told.window === window.documentPictureInPicture.window, 'the window that stays on top');
    check(shows(told.canvas, RED), 'the picture went with the view');
    await a.send(GREEN, false);
    await until(() => shows(told.canvas, GREEN), 'the next picture there');
    press(a, told.canvas);
    report.pip = `${told.window.innerWidth}x${told.window.innerHeight}`;
    a.events = events;
  },

  // Each move is a click of its own to the browser.
  async function movesFromOnTopToAWindow() {
    if (!DesktopSession.canPictureInPicture) return;
    // The page hears of the new place only.
    const next = await a.session.popOut();
    a.out = next;
    check(next.place === 'window' && shows(next.canvas, GREEN), 'moved on to a window');
    await until(() => !window.documentPictureInPicture.window, 'the window on top closed');
    check(a.views.slice(a.events).map((v) => v.place).join() === 'pip,window', 'what the page was told');
    press(a, next.canvas);
  },

  async function movesBackOnTopAndIsClosedThere() {
    if (!DesktopSession.canPictureInPicture) return;
    const again = await a.session.pictureInPicture();
    await until(() => a.out.window.closed, 'the window closed');
    check(shows(again.canvas, GREEN), 'the picture went with the view');
    again.window.close();
    await until(() => a.session.placeOf() === 'page', 'back on the page');
    check(a.views[a.views.length - 1].reason === 'closed', 'the reason');
    await a.send(BLUE, false);
    await until(() => shows(a.canvas, BLUE), 'the next picture on the page');
  },

  async function refusesWithoutTheBrowsersWindow() {
    Object.defineProperty(window, 'documentPictureInPicture', { value: undefined, configurable: true });
    try {
      check(DesktopSession.canPictureInPicture === false, 'the flag');
      const refused = await a.session.pictureInPicture().then(() => null, (e) => e);
      check(refused && refused.code === 'unsupported', 'refused');
    } finally { delete window.documentPictureInPicture; }
  },

  async function endsWithItsWindowWhenThePageSaysSo() {
    const b = await begin();
    const told = await b.session.popOut({ closing: 'end' });
    told.window.close();
    await until(() => b.session.state === 'closed', 'the session closed with its window');
    check(b.views[b.views.length - 1].place === 'page', 'the page is told first');
    const refused = await b.session.popOut().then(() => null, (e) => e);
    check(refused && refused.code === 'ended', 'an ended session opens no window');
  },

  async function closesItsWindowWhenTheSessionEnds() {
    const told = await a.session.popOut();
    a.session.close();
    const last = a.views[a.views.length - 1];
    check(last.place === 'page' && last.reason === 'ended', 'the page is told');
    await until(() => told.window.closed, 'the window closed');
    check(a.states[a.states.length - 1] === 'closed', 'closed');
  },

  async function goesBackWhenItsDisplayIsNoLongerShown() {
    const c = await begin();
    // Several displays shown: each view is known by the page's canvas it was given.
    c.session.showDisplays({ 0: c.canvas });
    await c.send(GREEN, true);
    await until(() => shows(c.canvas, GREEN), 'the picture of the display');
    const told = await c.session.popOut({ canvas: c.canvas });
    check(told.display === 0 && told.home === c.canvas, 'the view of that canvas');
    const decoder = c.session.views[0].decoder;
    c.session.showDisplays({ 0: c.canvas });
    check(c.session.placeOf(c.canvas) === 'window' && !told.window.closed && c.session.views[0].decoder === decoder, 'named again, it stays');
    await c.send(BLUE, false);
    await until(() => shows(told.canvas, BLUE), 'the next picture in the window');
    const other = document.createElement('canvas');
    document.body.appendChild(other);
    c.session.showDisplays({ 0: other });
    const last = c.views[c.views.length - 1];
    check(last.reason === 'replaced' && last.place === 'page' && last.canvas === c.canvas, 'sent back');
    check(c.session.placeOf(other) === 'page', 'the new view is on the page');
    await until(() => told.window.closed, 'the window closed');
    c.session.close();
  },

  async function listsTheDevicesWindowsAndOpensOne() {
    const d = await begin();
    check(d.session.isWindowSession === false, 'a desktop session');
    const listed = await d.session.listWindows();
    check(listed.supported === true && listed.windows.length === 1, 'the list');
    check(listed.windows[0].id === WINDOW.id, 'the id stays text, whole');
    d.session.windowAction({ width: 640, height: 480, focus: true });
    check(called(d, 'windowAction').length === 0, 'a desktop session sends no window action');
    d.session.close();
    let refused = false;
    await d.session.listWindows().catch(() => { refused = true; });
    check(refused, 'a closed session lists nothing');

    const w = await begin({ windowId: WINDOW.id });
    check(w.core.window === WINDOW.id, 'the core is told the window before the session');
    check(w.session.isWindowSession === true, 'a window session');
    w.session.windowAction({ width: 640.4, height: -3, focus: true });
    const sent = called(w, 'windowAction');
    check(sent.length === 1 && sent[0][1] === 640 && sent[0][2] === 0 && sent[0][3] === true, `the action, got ${JSON.stringify(sent)}`);
    w.session.close();
  },
];

window.report = report;
