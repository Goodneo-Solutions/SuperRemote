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
  // What the test sends through the relay's socket is a picture as the core hands it on; a
  // frame that begins with 0xF0 is one action of the core as it is (kind, then its payload).
  relayIn(frame) {
    if (frame[0] === 0xf0) return pack([frame[1], frame.subarray(2)]);
    return pack([11, frame]);
  }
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
  // Voice as the real core answers it: an accept turns voice on, an end turns it off.
  requestVoice(...a) { return this.note('requestVoice', a); }
  answerVoice(accept, ...a) {
    this.calls.push(['answerVoice', accept, ...a]);
    return accept ? pack([31, new Uint8Array(0)]) : pack([32, 'declined']);
  }
  endVoice() { this.calls.push(['endVoice']); return pack([32, 'ended']); }
  audioFormat(...a) { return this.note('audioFormat', a); }
  audioFrame(data) { this.calls.push(['audioFrame', data.slice()]); return pack(); }
}

/**
 * The help channel's core without cryptography: the first frame of the relay makes it secure at
 * once (it sends one 0xAA frame the fake relay drops), a message is sealed as 0xBB and its bytes,
 * and the limits are the real core's (1 to 64 KiB, only once secure).
 */
export class WebHelpChannel {
  constructor(serverKey, uuid, secret, role) {
    if (!uuid || !secret || !['staff', 'visitor'].includes(role)) throw new Error('invalid pair');
    this.role = role;
    this.secure = false;
    this.over = false;
    WebHelpChannel.largest = WebHelpChannel.largest || 0;
  }

  pinServer() {}

  relayIn(frame) {
    if (this.over) return pack();
    if (!this.secure) {
      this.secure = true;
      return pack([3, Uint8Array.of(0xaa)], [20, new Uint8Array(0)]);
    }
    if (frame.length === 0) return pack();
    if (frame[0] !== 0xbb) { this.over = true; return pack([22, 'tampered']); }
    return pack([21, frame.slice(1)]);
  }

  send(message) {
    if (!this.secure || this.over) throw new Error('the help channel is not secure yet');
    if (message.length < 1 || message.length > 64 * 1024) throw new Error('a help message is 1 to 65536 bytes');
    WebHelpChannel.largest = Math.max(WebHelpChannel.largest, message.length);
    const sealed = new Uint8Array(message.length + 1);
    sealed[0] = 0xbb;
    sealed.set(message, 1);
    return sealed;
  }

  end() { this.over = true; }
}

/**
 * A relay for help channels: sockets are paired in the order they are made (the first with the
 * second, …). Each gets an offer first; a 0xAA or empty frame stays at the relay, the rest goes
 * to the other socket in order. bufferedAmount is the test's to set.
 */
export function helpRelay() {
  const sockets = [];
  class RelaySocket {
    constructor(url) {
      this.url = url;
      this.sent = [];
      this.readyState = 1;
      this.bufferedAmount = 0;
      this.index = sockets.length;
      sockets.push(this);
      queueMicrotask(() => this._arrive(Uint8Array.of(1)));
    }
    get other() { return sockets[this.index ^ 1]; }
    _arrive(bytes) {
      if (this.closed || !this.onmessage) return;
      this.onmessage({ data: bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) });
    }
    send(data) {
      const bytes = data instanceof Uint8Array ? data.slice() : new Uint8Array(data);
      this.sent.push(bytes);
      if (bytes.length === 0 || bytes[0] === 0xaa) return;
      const other = this.other;
      if (other) queueMicrotask(() => other._arrive(bytes));
    }
    close() {
      if (this.closed) return;
      this.closed = true;
      this.readyState = 3;
      const other = this.other;
      if (other && !other.closed) queueMicrotask(() => { if (!other.closed && other.onclose) other.onclose(); });
    }
  }
  return { WebSocket: RelaySocket, sockets };
}

/** A WebSocket that goes nowhere: it opens by itself and the test hands it what "arrives". */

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
