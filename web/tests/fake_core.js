// A stand-in for the core (pkg/superremote_web_core.js) in the page tests: no network and no
// cryptography. It answers the actions a desktop session waits for and keeps what it was asked.

const pack = (...actions) => {
  const parts = actions.map(([kind, payload]) => {
    const bytes = typeof payload === 'string' ? new TextEncoder().encode(payload) : payload;
    const part = new Uint8Array(5 + bytes.length);
    part[0] = kind;
    new DataView(part.buffer).setUint32(1, bytes.length, true);
    part.set(bytes, 5);
    return part;
  });
  const whole = new Uint8Array(parts.reduce((sum, part) => sum + part.length, 0));
  let at = 0;
  for (const part of parts) { whole.set(part, at); at += part.length; }
  return whole;
};

export default async function init() {}

export const made = [];
export const WINDOW = { id: '18446744073709551614', app: 'Notepad', title: 'notes.txt', width: 320, height: 200, minimized: false, focused: true };
export const DISPLAY = { x: 100, y: 50, width: 320, height: 200, cursor_embedded: true };

export class WebController {
  static desktop() { return new WebController(); }

  constructor() { this.calls = []; made.push(this); }

  note(name, args) { this.calls.push([name, ...args]); return pack(); }
  pinServer() {}
  rendezvousOpen() { return pack([2, 'relay']); }
  rendezvousIn() { return pack(); }
  relayOpen() {
    return pack(
      [5, JSON.stringify({ platform: 'Linux', post_quantum: true })],
      [10, JSON.stringify({ current: 0, displays: [DISPLAY] })],
    );
  }
  // What the test sends through the relay's socket is a picture as the core hands it on.
  relayIn(frame) { return pack([11, frame]); }
  videoReceived() { return pack(); }
  refreshVideo(...a) { return this.note('refreshVideo', a); }
  refreshVideoDisplay(...a) { return this.note('refreshVideoDisplay', a); }
  captureDisplays(...a) { return this.note('captureDisplays', a); }
  switchDisplay(...a) { return this.note('switchDisplay', a); }
  mouse(...a) { return this.note('mouse', a); }
  keyChar(...a) { return this.note('keyChar', a); }
  keyControl(...a) { return this.note('keyControl', a); }
  clipboard(...a) { return this.note('clipboard', a); }
  setWindow(id) { this.window = id; }
  // The device's windows, at once: the session's answer to a list it asked for.
  requestWindows() {
    this.calls.push(['requestWindows']);
    return pack([17, JSON.stringify({ supported: true, windows: [WINDOW] })]);
  }
  windowAction(...a) { return this.note('windowAction', a); }
}

/** A WebSocket that goes nowhere: it opens by itself and the test hands it what "arrives". */
// superremote.js imports the help channel's core too; these tests do not open one.
export class WebHelpChannel {
  constructor() { throw new Error('not in the fake core'); }
}

export class FakeSocket {
  constructor(url) {
    this.url = url;
    this.sent = [];
    FakeSocket.all.push(this);
    queueMicrotask(() => this.onopen && this.onopen());
  }
  send(data) { this.sent.push(data); }
  close() { this.closed = true; }
  arrive(bytes) { this.onmessage && this.onmessage({ data: bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) }); }
}
FakeSocket.all = [];
