// SuperRemote in a browser: a terminal on a device or its desktop, through the SuperRemote server.
//
// The page gives the two WebSocket addresses (the rendezvous server's and the relay's, behind
// TLS), the server's public key, the device's ID and the grant the sign-in provider gave for it.
// Everything that says who and what goes under the key exchanges the core runs; the sockets
// carry sealed frames.
//
// The other network, { network: 'rustdesk' }: a device on RustDesk's own servers. The page gives
// the token of a signed-in RustDesk account (rustdeskSignIn below) and the device's password in
// place of a grant; the addresses and the key are RustDesk's unless the page names others. Such
// a session is not post-quantum ('connected' says post_quantum: false), and the page must say so.
//
// HelpChannel (DESIGN.md §3.8): typing, a shared screen, voice and pointing between a provider's
// staff member and a visitor of a website, browser to browser through the relay, under an
// exchange of their own (X25519 and ML-KEM-768, keyed by the pair secret the provider gave both
// ends). Pictures and sound are WebCodecs' (VP9 / VP8, Opus) inside the sealed frames, never
// WebRTC media.

import init, { WebController, WebHelpChannel } from './pkg/superremote_web_core.js';

let ready;

/** Loads the core once. `wasm` may be a URL, a Response or the bytes. */
export function load(wasm) {
  ready = ready || init(wasm === undefined ? undefined : { module_or_path: wasm });
  return ready;
}

function* actions(packed) {
  const view = new DataView(packed.buffer, packed.byteOffset, packed.byteLength);
  let at = 0;
  while (at < packed.length) {
    const kind = packed[at];
    const length = view.getUint32(at + 1, true);
    yield [kind, packed.subarray(at + 5, at + 5 + length)];
    at += 5 + length;
  }
}

const text = (bytes) => new TextDecoder().decode(bytes);

/** RustDesk's public network: its rendezvous server for browsers, its key, its account service. */
export const RUSTDESK = {
  rendezvous: 'wss://rs-ny.rustdesk.com/ws/id',
  serverKey: 'OeVuKk5nlHiXp+APNn0Y3pC1Iwpwn44JGqrQCsWqmBw=',
  api: 'https://admin.rustdesk.com',
};

/** A relay as a RustDesk server names it ("host" or "host:21117") → its address for a browser. */
export function rustdeskRelayUrl(named) {
  const host = String(named || '').replace(/^[a-z]+:\/\//i, '').split('/')[0].replace(/:\d+$/, '');
  if (!/^[a-z0-9.-]+$/i.test(host)) throw new Error('The server named no relay.');
  return `wss://${host}/ws/relay`;
}

/** The options of a session with the other network's own addresses and key filled in. */
function networkOptions(options) {
  if (options.network !== 'rustdesk') return options;
  return {
    ...options,
    rendezvous: options.rendezvous || RUSTDESK.rendezvous,
    serverKey: options.serverKey || RUSTDESK.serverKey,
    relay: options.relay || rustdeskRelayUrl,
  };
}

/** The two sockets and the order of a session; what the session is for is the subclass's. */
class Session {
  constructor(options) {
    this.o = networkOptions(options);
    this.WS = options.WebSocket || globalThis.WebSocket;
    this.over = false;
  }

  async start() {
    await load(this.o.wasm);
    this.core = await this._core();
    if (this.over) return;
    // The pin of the server's ML-DSA-65 identity key (SuperRemote's network): with it the server and
    // the device prove who they are with ML-DSA-65 too, and 'connected' says pq_authenticated.
    if (this.o.serverPqPin && this.o.network !== 'rustdesk') this.core.pinServer(String(this.o.serverPqPin));
    this._state('connecting');
    this.rendezvous = this._socket(this.o.rendezvous, (frame) => this.core.rendezvousIn(frame), true);
    // A SuperRemote server speaks first and this sends nothing; a RustDesk server waits for the request.
    this.rendezvous.onopen = () => { if (!this.over) this._run(this.core.rendezvousOpen()); };
  }

  /** The arguments of a controller for the other network, after the server's key. */
  _rustdesk(desktop, decoding) {
    const o = this.o;
    return WebController.rustdesk(o.serverKey, String(o.deviceId), o.token || '', o.password || '',
      o.name || '', desktop, decoding);
  }

  /** The arguments of a controller that opens a SuperRemote device with its password. */
  _byPassword(desktop, decoding) {
    const o = this.o;
    return WebController.byPassword(o.serverKey, String(o.deviceId), o.ticket || '', o.password || '',
      o.name || '', desktop, decoding);
  }

  /** The device's password, after onPassword asked for it. */
  password(value) {
    if (this.over || !this.core) return;
    this._run(this.core.login(String(value || '')));
  }

  _socket(url, feed, isRendezvous) {
    const ws = new this.WS(url);
    ws.binaryType = 'arraybuffer';
    ws.onmessage = (event) => {
      if (this.over || typeof event.data === 'string') return;
      this._run(feed(new Uint8Array(event.data)));
    };
    ws.onerror = () => this._fail(isRendezvous ? 'The server cannot be reached.' : 'The relay cannot be reached.');
    ws.onclose = () => {
      if (isRendezvous ? !this.relay : true) this._closed();
    };
    return ws;
  }

  _run(packed) {
    for (const [kind, payload] of actions(packed)) {
      if (this.over) return;
      switch (kind) {
        case 1: this.rendezvous.send(payload); break;
        case 2:
          this._state('relay');
          {
            // The page's own address for the relay, or a rule that makes one from the name
            // the server gave (RustDesk's network has several relays).
            let url;
            try {
              url = typeof this.o.relay === 'function' ? this.o.relay(text(payload)) : this.o.relay;
            } catch (e) { this._fail(e.message); return; }
            this.relay = this._socket(url, (frame) => this.core.relayIn(frame), false);
            this.relay.onopen = () => {
              if (this.over) return;
              this._state('secured');
              this._run(this.core.relayOpen());
            };
          }
          break;
        case 3: this.relay.send(payload); break;
        case 4: { const ws = this.rendezvous; ws.onclose = null; ws.onerror = null; ws.close(); break; }
        case 9: this._fail(text(payload)); break;
        case 16:
          // The device wants its password. Without anyone to ask, the session ends.
          if (this.o.onPassword) this.o.onPassword(text(payload));
          else this._fail(text(payload));
          break;
        case 17:
          // The person at the device is asked to accept; the session starts when they do.
          this._state('awaiting-accept');
          break;
        default: this._action(kind, payload);
      }
    }
  }

  /** Whether the device admitted the session and it is still on. */
  get live() {
    return !this.over && !!this.core && !!this.relay && this.admitted === true;
  }

  close() {
    if (this.over) return;
    try { this._leave(); } catch (e) { /* closing */ }
    this._closed();
  }

  _leave() {}

  _state(state, detail) {
    this.state = state;
    this.o.onState && this.o.onState(state, detail);
  }

  _fail(message) {
    if (this.over) return;
    this.over = true;
    this._shut();
    this._state('failed', message);
  }

  _closed() {
    if (this.over) return;
    this.over = true;
    this._shut();
    this._state('closed');
  }

  _shut() {
    for (const ws of [this.rendezvous, this.relay]) {
      if (!ws) continue;
      ws.onclose = null; ws.onerror = null; ws.onmessage = null;
      try { ws.close(); } catch (e) { /* already closed */ }
    }
    this._release();
  }

  _release() {}
}

/**
 * One terminal session.
 *
 * options: { rendezvous, relay, serverKey, deviceId, grant, name, rows, cols,
 *            onState(state, detail), onOutput(bytes), WebSocket }
 * By the device's password on SuperRemote's network, without a grant: { byPassword: true, ticket,
 * password, onPassword(reason), … }; ticket is the provider's relay ticket for a device that
 * belongs to nobody. The exchanges stay the post-quantum ones.
 * RustDesk's network: { network: 'rustdesk', deviceId, token, password, onPassword(reason), … };
 * onPassword is answered with session.password(value).
 * States: 'connecting' → 'relay' → 'secured' → 'connected' → 'terminal' → 'closed' | 'failed'.
 */
export class TerminalSession extends Session {
  constructor(options) {
    super(options);
    this.terminalId = 1;
  }

  _core() {
    const o = this.o;
    if (o.network === 'rustdesk') return this._rustdesk(false, 0);
    if (o.byPassword) return this._byPassword(false, 0);
    return new WebController(o.serverKey, String(o.deviceId), o.grant || '', o.name || '');
  }

  _action(kind, payload) {
    switch (kind) {
      case 5:
        this.admitted = true;
        this._state('connected', JSON.parse(text(payload)));
        this._run(this.core.openTerminal(this.terminalId, this.o.rows || 24, this.o.cols || 80));
        break;
      case 6: {
        const opened = JSON.parse(text(payload));
        if (opened.success) this._state('terminal', opened);
        else this._fail(opened.message || 'The terminal could not be opened.');
        break;
      }
      case 7: this.o.onOutput && this.o.onOutput(payload.slice(4)); break;
      case 8: this.close(); break;
    }
  }

  /** What the person typed, as bytes or text. */
  input(data) {
    if (!this.live) return;
    const bytes = typeof data === 'string' ? new TextEncoder().encode(data) : data;
    this._run(this.core.terminalInput(this.terminalId, bytes));
  }

  resize(rows, cols) {
    if (!this.live) return;
    this._run(this.core.resizeTerminal(this.terminalId, rows, cols));
  }

  _leave() {
    if (this.live) this._run(this.core.closeTerminal(this.terminalId));
  }
}

// What the device may encode in, as the browser names it, and the bit the core takes for it.
const CODECS = {
  1: { bit: 1, name: 'vp09.00.10.08' },
  2: { bit: 2, name: 'av01.0.08M.08' },
  3: { bit: 4, name: 'vp8' },
};

// KeyboardEvent.key → the application's ControlKey number, for keys that are not characters.
const CONTROL_KEYS = {
  Alt: 1, Backspace: 2, CapsLock: 3, Control: 4, Delete: 5, ArrowDown: 6, End: 7, Escape: 8,
  F1: 9, F10: 10, F11: 11, F12: 12, F2: 13, F3: 14, F4: 15, F5: 16, F6: 17, F7: 18, F8: 19, F9: 20,
  Home: 21, ArrowLeft: 22, Meta: 23, OS: 23, PageDown: 25, PageUp: 26, Enter: 27, ArrowRight: 28,
  Shift: 29, ' ': 30, Tab: 31, ArrowUp: 32, Pause: 46, PrintScreen: 57, Insert: 58, ScrollLock: 62,
  NumLock: 63, ContextMenu: 65,
};
// The right-hand twins, by KeyboardEvent.code.
const CONTROL_CODES = { ShiftRight: 73, ControlRight: 74, AltRight: 75, MetaRight: 64, NumpadEnter: 72 };
const CTRL_ALT_DEL = 100;
const LOCK_SCREEN = 101;

const MOUSE_MOVE = 0, MOUSE_DOWN = 1, MOUSE_UP = 2, MOUSE_WHEEL = 3;
// MouseEvent.button → the application's button bit.
const BUTTONS = { 0: 1, 2: 2, 1: 4, 3: 8, 4: 16 };

function modifiersOf(event) {
  return (event.shiftKey ? 1 : 0) | (event.ctrlKey ? 2 : 0) | (event.altKey ? 4 : 0) | (event.metaKey ? 8 : 0);
}

/**
 * One desktop session, drawn on a canvas the page gives.
 *
 * options: { rendezvous, relay, serverKey, deviceId, grant, name, canvas,
 *            onState(state, detail), onDisplays({current, displays}), onNotice({kind, title, text}),
 *            viewOnly, decoding (bits: 1 VP9, 2 AV1, 4 VP8; all by default),
 *            swapCommand (true, false or 'auto', the default: Control and Command change places
 *            when a Mac is controlled from a keyboard that is not a Mac's), WebSocket }
 * Several displays at once: showDisplays({ index: canvas, … }); showDisplay(index) goes back to one.
 * States: 'connecting' → 'relay' → 'secured' → 'connected' → 'desktop' (the first picture) →
 * 'closed' | 'failed'.
 * The canvas takes the size of the device's display; the page scales it with CSS. It must be
 * focusable (tabindex) to take keys.
 *
 * A view in a window of its own: popOut(options) moves a view's picture and input to a browser
 * window of its own, pictureInPicture(options) to a window that stays on top of the others
 * (Document Picture-in-Picture), popIn() brings it back; the session goes on through each move.
 * One window of the device by itself (DESIGN.md 3.6): listWindows() asks a desktop session for
 * the device's windows ('connected' says window_sessions when the device has them); a session made
 * with options.windowId (a window's id, as text) shows that window alone, and windowAction({ width,
 * height, focus }) resizes it or brings it to the front.
 * DesktopSession.canPopOut and DesktopSession.canPictureInPicture say what this browser has;
 * onView({ place, canvas, home, window, display, reason }) tells the page where a view went.
 * See popOut below.
 * Voice (DESIGN.md 3.7, SRM34), off at the start and on only when the other side accepts by hand:
 * requestVoice(mic?) asks the person at the device; acceptVoice(mic) / declineVoice() answer the
 * device's request; startVoice(mic), mute(on), endVoice(). onState tells 'voice-request',
 * 'voice-on' and 'voice-off' ({ reason: 'declined' | 'ended' | 'closed' }) without changing
 * `state`; session.voice is 'off', 'asking', 'asked' or 'on'. Opus through WebCodecs inside the
 * session, played with WebAudio; DesktopSession.voiceSupported says whether the browser can.
 */
export class DesktopSession extends Session {
  /** Whether this browser can show a desktop at all. */
  static get supported() {
    return typeof globalThis.VideoDecoder === 'function' && typeof globalThis.EncodedVideoChunk === 'function';
  }

  /** Whether this browser can speak in a session (WebCodecs Opus, WebAudio, a microphone). */
  static get voiceSupported() {
    return mediaSupport().voice;
  }

  /** What this browser decodes, as the bits the core takes. */
  static async decoding() {
    if (!DesktopSession.supported) return 0;
    let bits = 0;
    for (const codec of Object.values(CODECS)) {
      try {
        const answer = await VideoDecoder.isConfigSupported({ codec: codec.name });
        if (answer && answer.supported) bits |= codec.bit;
      } catch (e) { /* not this one */ }
    }
    return bits;
  }

  /** Whether a view can go to a browser window of its own (popOut). */
  static get canPopOut() {
    return typeof globalThis.document === 'object' && typeof globalThis.open === 'function';
  }

  /**
   * Whether a view can go to a window that stays on top (pictureInPicture): the browser has
   * Document Picture-in-Picture and the page is the tab's own, served securely. Without it there
   * is nothing in its place: the page hides its button.
   */
  static get canPictureInPicture() {
    const w = globalThis;
    try {
      return typeof w.document === 'object' && !!w.documentPictureInPicture
        && typeof w.documentPictureInPicture.requestWindow === 'function'
        && w.isSecureContext !== false && w.top === w;
    } catch (e) { return false; }
  }

  constructor(options) {
    super(options);
    this.canvas = options.canvas;
    this.displays = [];
    this.current = 0;
    this.cursors = new Map();
    this.held = new Map();
    this.listeners = [];
    this.stamp = 0;
    this.swap = options.swapCommand === true;
    // What is drawn where. One view that follows the device's current display, or, with
    // showDisplays, one view for each display shown.
    this.main = this._view(options.canvas, -1);
    this.views = [this.main];
    this.voice = 'off';
  }

  /** Whether Control and Command (the Windows key) change places on the way to the device. */
  get swapsCommand() { return this.swap; }
  set swapsCommand(on) { if (this.live) this._letGo(); this.swap = !!on; }

  /** The modifiers of an event as the device is to see them. */
  _mods(event) {
    const m = modifiersOf(event);
    return this.swap ? (m & ~10) | ((m & 2) << 2) | ((m & 8) >> 2) : m;
  }

  async _core() {
    const o = this.o;
    // The page may name fewer than the browser decodes.
    const decoding = (await DesktopSession.decoding()) & (o.decoding === undefined ? 15 : o.decoding);
    if (!decoding) throw new Error('This browser cannot show a remote desktop.');
    let core;
    if (o.network === 'rustdesk') core = this._rustdesk(true, decoding);
    else if (o.byPassword) core = this._byPassword(true, decoding);
    else core = WebController.desktop(o.serverKey, String(o.deviceId), o.grant || '', o.name || '', decoding);
    // A session of one window of the device: the device refuses one it cannot show.
    if (o.windowId !== undefined && o.windowId !== null && String(o.windowId) !== '') {
      core.setWindow(String(o.windowId));
    }
    return core;
  }

  /** Whether this session shows one window of the device by itself. */
  get isWindowSession() {
    const id = this.o.windowId;
    return id !== undefined && id !== null && String(id) !== '' && String(id) !== '0';
  }

  /**
   * The device's windows: resolves with { supported, windows: [{ id, app, title, width,
   * height, minimized, focused }] } (a window's id is text). A device that cannot list them, or
   * a view-only session, sends no answer: after `timeout` ms (5000 by default) it rejects.
   */
  listWindows(options) {
    const timeout = (options && options.timeout) || 5000;
    if (!this.live) return Promise.reject(new Error('The session is not connected.'));
    return new Promise((resolve, reject) => {
      const waiting = { resolve, reject };
      waiting.timer = setTimeout(() => {
        this.windowWaiters = (this.windowWaiters || []).filter((w) => w !== waiting);
        reject(new Error('The device did not list its windows.'));
      }, timeout);
      this.windowWaiters = (this.windowWaiters || []).concat([waiting]);
      this._run(this.core.requestWindows());
    });
  }

  /**
   * A session of one window asks its window for a picture size in pixels ({ width, height };
   * none keeps it as it is) and, with focus, to come to the front.
   */
  windowAction(options) {
    if (!this.live || this.o.viewOnly || !this.isWindowSession) return;
    const o = options || {};
    const size = (v) => (Number.isFinite(v) && v > 0 ? Math.round(v) : 0);
    this._run(this.core.windowAction(size(o.width), size(o.height), o.focus === true));
  }

  _action(kind, payload) {
    switch (kind) {
      case 5:
        this.admitted = true;
        {
          const peer = JSON.parse(text(payload));
          if (this.o.swapCommand === undefined || this.o.swapCommand === 'auto') {
            // A Mac copies with Command, the other systems with Control: someone at a Windows or
            // Linux keyboard keeps Control for it. A Mac's keyboard has both keys and sends them as they are.
            const macHere = /mac/i.test((navigator.userAgentData && navigator.userAgentData.platform) || navigator.platform || '');
            this.swap = !macHere && /mac/i.test(peer.platform || '');
          }
          this._state('connected', peer);
        }
        this._listen();
        break;
      case 10: {
        const told = JSON.parse(text(payload));
        this.displays = told.displays;
        this.current = told.current;
        this._cursorShown();
        this.o.onDisplays && this.o.onDisplays(told);
        break;
      }
      case 11: this._picture(payload); break;
      case 12: {
        const view = new DataView(payload.buffer, payload.byteOffset, payload.byteLength);
        const id = view.getBigUint64(0, true);
        const width = view.getInt32(16, true);
        const height = view.getInt32(20, true);
        this.cursors.set(id, {
          hotX: view.getInt32(8, true), hotY: view.getInt32(12, true), width, height,
          rgba: new Uint8ClampedArray(payload.slice(24)), urls: new Map(),
        });
        if (this.cursors.size > 64) this.cursors.delete(this.cursors.keys().next().value);
        this.cursor = id;
        this._cursorShown();
        break;
      }
      case 13: {
        const view = new DataView(payload.buffer, payload.byteOffset, payload.byteLength);
        this.cursor = view.getBigUint64(0, true);
        this._cursorShown();
        break;
      }
      case 14: {
        const copied = text(payload);
        this.remoteClipboard = copied;
        try {
          // A browser lets only the window in front write: that may be a view's own window.
          const clipboard = this._front().navigator.clipboard;
          const written = clipboard && clipboard.writeText(copied);
          written && written.catch(() => { /* the page is not in front */ });
        } catch (e) { /* no clipboard here */ }
        break;
      }
      case 15: this.o.onNotice && this.o.onNotice(JSON.parse(text(payload))); break;
      case 17: {
        const listed = JSON.parse(text(payload));
        const waiters = this.windowWaiters || [];
        this.windowWaiters = [];
        for (const w of waiters) { clearTimeout(w.timer); w.resolve(listed); }
        break;
      }
      // Voice (DESIGN.md 3.7, SRM34): the core keeps the rule that nothing starts without the
      // other side's accept, and passes the device's sound on only while voice is on.
      case 30:
        this.voice = 'asked';
        this._voiceEvent('voice-request');
        break;
      case 31:
        this.voice = 'on';
        if (this.voiceMic) this._micOn(this.voiceMic);
        this._voiceEvent('voice-on', { muted: !!this.muted });
        break;
      case 32: {
        const was = this.voice;
        this._voiceDown();
        if (was !== 'off') this._voiceEvent('voice-off', { reason: text(payload) || 'ended' });
        break;
      }
      case 33: {
        const view = new DataView(payload.buffer, payload.byteOffset, payload.byteLength);
        this.voiceFormat = { sampleRate: view.getUint32(0, true), channels: view.getUint32(4, true) };
        break;
      }
      case 34:
        if (this.voiceLink && this.voice === 'on') this.voiceLink.play(payload.slice(), this.voiceFormat);
        break;
    }
  }

  // ---- voice (SRM34) ----

  /** The voice events go to onState and leave `state` as it is. */
  _voiceEvent(name, detail) {
    try { this.o.onState && this.o.onState(name, detail); } catch (e) { /* the page's own */ }
  }

  _voiceLinkMade() {
    if (!this.voiceLink) {
      this.voiceLink = new VoiceLink(mediaOf(this.o), (packet) => {
        if (this.live && this.voice === 'on') this._run(this.core.audioFrame(packet));
      });
      this.voiceLink.muted = !!this.muted;
    }
    return this.voiceLink;
  }

  _micOn(mic) {
    if (this.micStarted) return true;
    try {
      // The device's player takes Opus at 48 kHz mono whatever the microphone gives.
      this._run(this.core.audioFormat(VOICE_RATE, 1));
      this._voiceLinkMade().startMic(mic);
      this.micStarted = true;
      return true;
    } catch (e) { return false; }
  }

  _voiceDown() {
    this.voice = 'off';
    this.voiceMic = null;
    this.micStarted = false;
    this.voiceFormat = null;
    if (this.voiceLink) { this.voiceLink.stop(); this.voiceLink = null; }
  }

  /**
   * Asks the person at the device for voice. `mic` (the page's getUserMedia stream, optional)
   * starts when they accept; without it the page listens and may startVoice(mic) later. Call it
   * from the person's click: the sound may start only from one.
   */
  requestVoice(mic) {
    if (!this.live || (this.voice || 'off') !== 'off') return false;
    this._voiceLinkMade().context();
    this.voiceMic = mic || null;
    this.voice = 'asking';
    this._run(this.core.requestVoice(Date.now()));
    return true;
  }

  /** Accepts the device's request for voice ('voice-request') with this side's microphone. */
  acceptVoice(mic) {
    if (!this.live || this.voice !== 'asked' || !mic) return false;
    this._voiceLinkMade().context();
    this.voiceMic = mic;
    this._run(this.core.answerVoice(true, Date.now()));
    return true;
  }

  declineVoice() {
    if (!this.live || this.voice !== 'asked') return false;
    this._run(this.core.answerVoice(false, Date.now()));
    return true;
  }

  /** This side's microphone once voice is on, when requestVoice had none. */
  startVoice(mic) {
    if (this.voice !== 'on' || !mic) return false;
    this.voiceMic = mic;
    return this._micOn(mic);
  }

  /** Mutes this side's microphone, or lets it speak again. */
  mute(on) {
    this.muted = !!on;
    if (this.voiceLink) this.voiceLink.muted = this.muted;
    return (this.voice || 'off') !== 'off';
  }

  /** Ends voice, or withdraws this side's request. */
  endVoice() {
    if ((this.voice || 'off') === 'off') return false;
    if (this.live) this._run(this.core.endVoice());
    if (this.voice !== 'off') {
      this._voiceDown();
      this._voiceEvent('voice-off', { reason: 'ended' });
    }
    return true;
  }

  // ---- pictures ----

  _view(canvas, index) {
    // home and out: the page's canvas and the window, while the view is in a window of its own.
    return { canvas, index, decoder: null, codec: 0, keyed: false, context: null, off: [], asked: 0, home: null, out: null };
  }

  /** The window that has the keyboard among those the session draws in, or the page's. */
  _front() {
    for (const view of this.views) {
      const page = view.canvas.ownerDocument;
      try { if (page.defaultView && page.hasFocus()) return page.defaultView; } catch (e) { /* that window is gone */ }
    }
    return window;
  }

  /** The display a view shows. */
  _shownBy(view) {
    return view.index < 0 ? this.current : view.index;
  }

  _picture(payload) {
    const codec = payload[0];
    const key = payload[1] === 1;
    const display = payload[2];
    // The device may send the next one: this one is here.
    this._run(this.core.videoReceived());
    if (this.over) return;
    const view = this.views.find((one) => this._shownBy(one) === display);
    if (!view) return;
    const known = CODECS[codec];
    if (!known) { this._fail('The device sends pictures this browser cannot decode.'); return; }
    if (!view.decoder || view.codec !== codec || view.decoder.state === 'closed') {
      this._decoderClosed(view);
      view.decoder = new VideoDecoder({
        output: (frame) => this._draw(view, frame),
        error: () => { this._decoderClosed(view); this._again(view); },
      });
      view.decoder.configure({ codec: known.name, optimizeForLatency: true });
      view.codec = codec;
      view.keyed = false;
    }
    if (!view.keyed) {
      if (!key) { this._again(view); return; }
      view.keyed = true;
    }
    try {
      // The device's own time stamps may repeat; the decoder wants them to go up.
      this.stamp += 1;
      view.decoder.decode(new EncodedVideoChunk({
        type: key ? 'key' : 'delta', timestamp: this.stamp * 1000, data: payload.subarray(11),
      }));
    } catch (e) {
      this._decoderClosed(view);
      this._again(view);
    }
  }

  /** Asks for a whole picture of a view's display, at most once a second. */
  _again(view) {
    const now = Date.now();
    if (view.asked && now - view.asked < 1000) return;
    view.asked = now;
    if (!this.live) return;
    this._run(view.index < 0 ? this.core.refreshVideo() : this.core.refreshVideoDisplay(view.index));
  }

  /** Closes a view's decoder, or every view's. */
  _decoderClosed(view) {
    for (const one of view ? [view] : this.views) {
      if (one.decoder && one.decoder.state !== 'closed') {
        try { one.decoder.close(); } catch (e) { /* closed */ }
      }
      one.decoder = null;
      one.keyed = false;
    }
  }

  _draw(view, frame) {
    if (this.over || !this.views.includes(view)) { frame.close(); return; }
    const canvas = view.canvas;
    if (canvas.width !== frame.displayWidth || canvas.height !== frame.displayHeight) {
      canvas.width = frame.displayWidth;
      canvas.height = frame.displayHeight;
      if (view.out) view.out.fit();
    }
    view.context = view.context || canvas.getContext('2d', { alpha: false, desynchronized: true });
    view.context.drawImage(frame, 0, 0);
    frame.close();
    if (this.state !== 'desktop') this._state('desktop', { width: canvas.width, height: canvas.height });
  }

  // ---- the pointer's picture ----

  _cursorShown() {
    for (const view of this.views) this._cursorOn(view);
  }

  _cursorOn(view) {
    const canvas = view.canvas;
    const shown = this.displays[this._shownBy(view)];
    const cursor = this.cursors.get(this.cursor);
    if (this.o.viewOnly || !cursor || (shown && shown.cursor_embedded)) { canvas.style.cursor = 'default'; return; }
    // As large as the device's pointer looks on the scaled picture; browsers take 128 at most.
    const rect = canvas.getBoundingClientRect();
    let scale = shown && shown.width && rect.width ? rect.width / shown.width : 1;
    scale = Math.min(scale, 128 / cursor.width, 128 / cursor.height);
    scale = Math.max(0.25, Math.round(scale * 8) / 8);
    let url = cursor.urls.get(scale);
    if (!url) {
      const raw = document.createElement('canvas');
      raw.width = cursor.width; raw.height = cursor.height;
      raw.getContext('2d').putImageData(new ImageData(cursor.rgba, cursor.width, cursor.height), 0, 0);
      const sized = document.createElement('canvas');
      sized.width = Math.max(1, Math.round(cursor.width * scale));
      sized.height = Math.max(1, Math.round(cursor.height * scale));
      sized.getContext('2d').drawImage(raw, 0, 0, sized.width, sized.height);
      url = sized.toDataURL('image/png');
      cursor.urls.set(scale, url);
    }
    const hotX = Math.min(Math.round(cursor.hotX * scale), 127);
    const hotY = Math.min(Math.round(cursor.hotY * scale), 127);
    canvas.style.cursor = `url(${url}) ${Math.max(0, hotX)} ${Math.max(0, hotY)}, default`;
  }

  // ---- what the person does ----

  _on(target, name, handler, options) {
    target.addEventListener(name, handler, options);
    this.listeners.push(() => target.removeEventListener(name, handler, options));
  }

  _listen() {
    this.listening = true;
    for (const view of this.views) this._attach(view);
    this._on(window, 'resize', () => this._cursorShown());
    // The page is leaving: a window of a view would be left with a picture that never changes.
    this._on(window, 'pagehide', () => { for (const view of this.views) this._return(view, 'ended'); });
  }

  /** Takes a view's pointer and keyboard listeners away; its decoder goes on. */
  _unlisten(view) {
    for (const off of view.off) off();
    view.off = [];
    view.canvas.style.cursor = 'default';
    // A move waiting for a frame of this view's window may never get one.
    if (this.moved && this.moved.view === view) this.moved = null;
    if (this.moving && this.movingIn === view.canvas.ownerDocument.defaultView && this.movingIn !== window) this.moving = 0;
  }

  /** The pointer and the keyboard of one view's canvas, which may be in another window. */
  _attach(view) {
    if (this.o.viewOnly || view.off.length) return;
    const canvas = view.canvas;
    const page = canvas.ownerDocument;
    const on = (target, name, handler, options) => {
      target.addEventListener(name, handler, options);
      view.off.push(() => target.removeEventListener(name, handler, options));
    };
    on(canvas, 'pointermove', (e) => { this.moved = { event: e, view }; this._moveSoon(); });
    on(canvas, 'pointerdown', (e) => {
      canvas.focus();
      try { canvas.setPointerCapture(e.pointerId); } catch (x) { /* no capture */ }
      this._pointer(MOUSE_DOWN, e, view);
      e.preventDefault();
    });
    on(canvas, 'pointerup', (e) => { this._pointer(MOUSE_UP, e, view); e.preventDefault(); });
    on(canvas, 'contextmenu', (e) => e.preventDefault());
    on(canvas, 'wheel', (e) => {
      const steps = (delta) => (delta === 0 ? 0 : -Math.sign(delta) * Math.min(3, Math.max(1, Math.round(Math.abs(delta) / 100))));
      if (this.live) this._run(this.core.mouse(MOUSE_WHEEL, steps(e.deltaX), steps(e.deltaY), this._mods(e)));
      e.preventDefault();
    }, { passive: false });
    on(canvas, 'keydown', (e) => this._key(e, true));
    on(canvas, 'keyup', (e) => this._key(e, false));
    on(canvas, 'blur', () => this._letGo());
    on(page, 'paste', (e) => {
      if (page.activeElement !== canvas) return;
      const pasted = e.clipboardData ? e.clipboardData.getData('text/plain') : '';
      e.preventDefault();
      this._paste(pasted);
    });
    if (page.defaultView && page.defaultView !== window) on(page.defaultView, 'resize', () => this._cursorOn(view));
  }

  _detach(view, reason) {
    this._return(view, reason || 'replaced');
    this._unlisten(view);
    this._decoderClosed(view);
  }

  /** The place on the device under a pointer event on a view. */
  _place(event, view) {
    const rect = view.canvas.getBoundingClientRect();
    const shown = this.displays[this._shownBy(view)] || { x: 0, y: 0, width: view.canvas.width, height: view.canvas.height };
    const within = (v, size) => Math.min(Math.max(v, 0), Math.max(size - 1, 0));
    const x = rect.width ? (event.clientX - rect.left) * shown.width / rect.width : 0;
    const y = rect.height ? (event.clientY - rect.top) * shown.height / rect.height : 0;
    return [shown.x + Math.round(within(x, shown.width)), shown.y + Math.round(within(y, shown.height))];
  }

  _moveSoon() {
    if (this.moving) return;
    // By the frames of the window the pointer is in: the session's own page may be a tab behind
    // another, where frames do not come.
    const frames = this.moved.view.canvas.ownerDocument.defaultView || window;
    this.movingIn = frames;
    this.moving = frames.requestAnimationFrame(() => {
      this.moving = 0;
      if (!this.live || !this.moved) return;
      const [x, y] = this._place(this.moved.event, this.moved.view);
      this._run(this.core.mouse(MOUSE_MOVE, x, y, this._mods(this.moved.event)));
      this.moved = null;
    });
  }

  _pointer(kind, event, view) {
    const button = BUTTONS[event.button];
    if (!this.live || !button) return;
    const [x, y] = this._place(event, view);
    this.moved = null;
    this._run(this.core.mouse(kind | (button << 3), x, y, this._mods(event)));
  }

  _key(event, down) {
    if (!this.live) return;
    // The page's own paste: the text goes to the device first, then the keys (see _paste).
    const pasting = (event.ctrlKey || event.metaKey) && !event.altKey && event.key.toLowerCase() === 'v';
    if (pasting && down && !event.repeat) {
      this.pasteKey = { chr: 'v'.codePointAt(0), mods: this._mods(event) };
      // By the clock of the window the key came from: the session's own page may be a tab behind
      // another, where clocks run slow.
      this.pasteClock = event.view || window;
      this.pasteTimer = this.pasteClock.setTimeout(() => this._paste(null), 120);
      return;
    }
    if (pasting) { event.preventDefault(); return; }
    event.preventDefault();
    if (event.isComposing || event.key === 'Dead' || event.key === 'Process') return;
    let control = CONTROL_CODES[event.code] || CONTROL_KEYS[event.key];
    if (control && this.swap) control = { 4: 23, 23: 4, 74: 64, 64: 74 }[control] || control;
    if (control) {
      // A modifier says itself; it is not held "with" itself.
      const bit = { 29: 1, 73: 1, 4: 2, 74: 2, 1: 4, 75: 4, 23: 8, 64: 8 }[control] || 0;
      this._send(event.code || event.key, down, (mods) => this.core.keyControl(control, down, mods), this._mods(event) & ~bit);
      return;
    }
    const points = Array.from(event.key);
    if (points.length !== 1) return;
    const hotkey = event.ctrlKey || event.metaKey || (event.altKey && event.key.charCodeAt(0) < 128);
    if (hotkey) {
      // With Control, Alt or the Meta key held it is the key that counts, not what it would type.
      const chr = event.key.toLowerCase().codePointAt(0);
      this._send(event.code || event.key, down, (mods) => this.core.keyChar(chr, down, mods), this._mods(event));
    } else {
      // A character is typed as it is: Shift and the layout have done their part here.
      const chr = event.key.codePointAt(0);
      this._send(event.code || event.key, down, () => this.core.keyChar(chr, down, 0), 0);
    }
  }

  _send(name, down, make, mods) {
    if (down) this.held.set(name, (m) => make(m)); else this.held.delete(name);
    this._run(make(mods));
  }

  /** Pasting in the page: the copied text becomes the device's clipboard, then the keys go. */
  _paste(pasted) {
    const clock = this._pasteStopped();
    const key = this.pasteKey;
    this.pasteKey = null;
    if (!this.live) return;
    if (pasted && pasted !== this.remoteClipboard) {
      this.remoteClipboard = pasted;
      this._run(this.core.clipboard(pasted));
    }
    if (!key) return;
    // A moment for the device to take the text before the keys ask for it.
    clock.setTimeout(() => {
      if (!this.live) return;
      this._run(this.core.keyChar(key.chr, true, key.mods));
      this._run(this.core.keyChar(key.chr, false, key.mods));
    }, pasted ? 80 : 0);
  }

  /** Stops the wait for a paste; answers the window whose clock it ran by. */
  _pasteStopped() {
    let clock = this.pasteClock || window;
    try { clock.clearTimeout(this.pasteTimer); } catch (e) { clock = window; }
    try { if (clock.closed) clock = window; } catch (e) { clock = window; }
    this.pasteClock = null;
    return clock;
  }

  /** Keys still down when the canvas loses the keyboard are let go on the device. */
  _letGo() {
    if (!this.live) { this.held.clear(); return; }
    for (const [name] of this.held) {
      let control = CONTROL_CODES[name] || CONTROL_KEYS[name];
      if (control && this.swap) control = { 4: 23, 23: 4, 74: 64, 64: 74 }[control] || control;
      if (control) this._run(this.core.keyControl(control, false, 0));
    }
    this.held.clear();
    for (const control of [29, 4, 1, 23]) this._run(this.core.keyControl(control, false, 0));
  }

  /** Shows one of the device's displays on the session's own canvas. */
  showDisplay(index) {
    if (!this.live) return;
    const several = this.views.length > 1 || this.views[0] !== this.main;
    if (!several && index === this.current) return;
    for (const view of this.views) if (view !== this.main) this._detach(view);
    this._decoderClosed(this.main);
    this.main.index = -1;
    this.main.asked = 0;
    this.views = [this.main];
    if (this.listening) this._attach(this.main);
    if (several) this._run(this.core.captureDisplays(Int32Array.of(index)));
    this._run(this.core.switchDisplay(index));
    this._cursorShown();
  }

  /**
   * Shows several displays at once, each on a canvas of the page's: { index: canvas, … }.
   * A canvas may belong to another window the page opened. Call it again to change what is shown.
   * A view that is in a window of its own (popOut) stays there when its display and canvas are
   * named again, and comes back to the page when they are not.
   */
  showDisplays(canvases) {
    if (!this.live) return;
    const wanted = Object.entries(canvases).map(([index, canvas]) => [Number(index), canvas])
      .filter(([index, canvas]) => canvas && index >= 0 && index < this.displays.length);
    if (!wanted.length) return;
    const kept = [];
    const next = wanted.map(([index, canvas]) => {
      const had = this.views.find((view) => view.index === index && (view.home || view.canvas) === canvas);
      if (had) { kept.push(had); return had; }
      return this._view(canvas, index);
    });
    for (const view of this.views) if (!kept.includes(view)) this._detach(view);
    this.views = next;
    if (this.listening) for (const view of next) this._attach(view);
    this._run(this.core.captureDisplays(Int32Array.from(next.map((view) => view.index))));
    for (const view of next) if (!kept.includes(view)) this._again(view);
    this._cursorShown();
  }

  /** The displays shown now, by index. */
  get shown() {
    return this.views.map((view) => this._shownBy(view));
  }

  // ---- a view in a window of its own ----

  /**
   * Moves a view out of the page into a browser window of its own. The session goes on: the
   * picture is drawn on a canvas of that window and the pointer, the keyboard, the wheel and the
   * clipboard are taken there. The page's canvas stays where it is with the last picture; the
   * page shows over it what it likes. Call it from the person's click: browsers open a window
   * only then.
   *
   * options: { canvas (the page's canvas of the view to move, when several displays are shown;
   *            the first view otherwise), width, height (of the window's inside, in CSS pixels;
   *            by default the display's own size, one to one, made smaller in proportion where
   *            the screen is smaller), left, top, title (the page's by default), background
   *            ('#000'), closing ('return', the default: the view comes back to the page when
   *            the person closes the window; 'end': the session is closed with it) }
   * Answers what onView is told: { place: 'window', canvas, home, window, display, reason }.
   * Refuses with an Error whose code is 'unsupported', 'blocked' (the browser opened no window),
   * 'ended' or 'no_view'.
   */
  popOut(options) {
    return this._moveOut('window', options || {});
  }

  /**
   * As popOut, into a window that stays on top of the others (Document Picture-in-Picture). One
   * such window exists for a tab: a view that goes there sends back the one that was there.
   * Where DesktopSession.canPictureInPicture is false this refuses with code 'unsupported'.
   * By default the window is at most two fifths of the screen each way; left and top are the
   * browser's.
   */
  pictureInPicture(options) {
    return this._moveOut('pip', options || {});
  }

  /**
   * Brings a view back to the page's canvas and closes its window. Without a canvas named, every
   * view that is out. Answers whether any came back.
   */
  popIn(options) {
    const named = options && options.canvas;
    let came = false;
    for (const view of this.views) {
      if (!view.out || (named && view.home !== named && view.canvas !== named)) continue;
      this._return(view, 'asked');
      came = true;
    }
    return came;
  }

  /** Where a view is: 'page', 'window' or 'pip'. The first view's, or that of the canvas named. */
  placeOf(canvas) {
    const view = this._viewOf(canvas);
    return view && view.out ? view.out.place : 'page';
  }

  _viewOf(canvas) {
    if (!canvas) return this.views[0];
    return this.views.find((view) => view.home === canvas || view.canvas === canvas);
  }

  async _moveOut(place, o) {
    const refuse = (code, message) => Object.assign(new Error(message), { code });
    if (place === 'pip' ? !DesktopSession.canPictureInPicture : !DesktopSession.canPopOut) {
      throw refuse('unsupported', place === 'pip'
        ? 'This browser has no window that stays on top.' : 'This browser opens no window.');
    }
    if (this.over) throw refuse('ended', 'The session has ended.');
    const view = this._viewOf(o.canvas);
    if (!view) throw refuse('no_view', 'The session draws nothing on that canvas.');
    if (view.out && view.out.place === place) {
      try { view.out.win.focus(); view.canvas.focus(); } catch (e) { /* that window is gone */ }
      return this._where(view, 'asked');
    }
    // The new window first, while the person's click still counts; the earlier one after it.
    const size = this._windowSize(view, o, place);
    let win = null;
    if (place === 'pip') {
      try {
        win = await window.documentPictureInPicture.requestWindow({ width: size.width, height: size.height });
      } catch (e) {
        throw refuse('blocked', (e && e.message) || 'The browser opened no window.');
      }
    } else {
      let features = `popup=yes,width=${size.width},height=${size.height}`;
      if (Number.isFinite(o.left)) features += `,left=${Math.round(o.left)}`;
      if (Number.isFinite(o.top)) features += `,top=${Math.round(o.top)}`;
      try { win = window.open('', '_blank', features); } catch (e) { win = null; }
      if (!win) throw refuse('blocked', 'The browser opened no window.');
    }
    if (this.over || !this.views.includes(view)) {
      try { win.close(); } catch (e) { /* closed */ }
      throw refuse(this.over ? 'ended' : 'no_view', this.over ? 'The session has ended.' : 'The view is no longer shown.');
    }
    if (view.out) this._return(view, 'asked', true);
    const home = view.canvas;
    const out = {
      place, win, off: [], watch: 0, fit: () => {},
      closing: o.closing === 'end' ? 'end' : 'return',
      title: o.title === undefined ? document.title : String(o.title),
      background: o.background || '#000',
    };
    view.home = home;
    view.out = out;
    this._furnish(view);
    if (place === 'window') {
      // A browser may open the window a pixel or two off what was asked, and the picture would
      // no longer be shown one to one.
      try {
        const dx = size.width - win.innerWidth, dy = size.height - win.innerHeight;
        if ((dx || dy) && win.innerWidth && Math.abs(dx) <= 8 && Math.abs(dy) <= 8) win.resizeBy(dx, dy);
      } catch (e) { /* the browser keeps its size */ }
    }
    // Whether the person closed the window is also looked at now and then: not every browser
    // tells a window's opener of its end.
    out.watch = setInterval(() => this._outSeen(view, out), 400);
    try { win.focus(); } catch (e) { /* the browser keeps the focus */ }
    return this._where(view, 'asked', true);
  }

  /** The size of a view's window: the display's own where the screen has room for it. */
  _windowSize(view, o, place) {
    const shown = this.displays[this._shownBy(view)];
    const width = (shown && shown.width) || view.canvas.width || 1280;
    const height = (shown && shown.height) || view.canvas.height || 720;
    const screen = window.screen || {};
    const part = place === 'pip' ? 0.4 : 1;
    const roomX = Math.max(240, ((screen.availWidth || 1920) - (place === 'pip' ? 0 : 32)) * part);
    const roomY = Math.max(180, ((screen.availHeight || 1080) - (place === 'pip' ? 0 : 96)) * part);
    const scale = Math.min(1, roomX / width, roomY / height);
    return {
      width: Math.round(o.width > 0 ? o.width : Math.max(160, width * scale)),
      height: Math.round(o.height > 0 ? o.height : Math.max(120, height * scale)),
    };
  }

  /**
   * Puts a canvas into a view's window and the view onto it. Everything is set on the elements'
   * own styles: the window's page is an empty one under the opening page's content policy.
   */
  _furnish(view) {
    const out = view.out;
    const win = out.win;
    const page = win.document;
    for (const off of out.off) off();
    out.off = [];
    page.title = out.title;
    for (const root of [page.documentElement, page.body]) {
      Object.assign(root.style, { margin: '0', padding: '0', width: '100%', height: '100%', overflow: 'hidden', background: out.background });
    }
    const before = view.canvas;
    const canvas = page.createElement('canvas');
    canvas.tabIndex = 0;
    Object.assign(canvas.style, { position: 'fixed', display: 'block', outline: 'none', touchAction: 'none' });
    if (before.width && before.height) {
      canvas.width = before.width;
      canvas.height = before.height;
      try {
        canvas.getContext('2d', { alpha: false, desynchronized: true }).drawImage(before, 0, 0);
      } catch (e) { /* the next picture fills it */ }
    }
    page.body.appendChild(canvas);
    // The whole picture, as large as the window takes it, in the middle: the place of the
    // pointer on the device is counted from the canvas's own rectangle.
    out.fit = () => {
      const roomX = win.innerWidth, roomY = win.innerHeight;
      if (!canvas.width || !canvas.height || !roomX || !roomY) return;
      const scale = Math.min(roomX / canvas.width, roomY / canvas.height);
      const width = Math.max(1, Math.floor(canvas.width * scale));
      const height = Math.max(1, Math.floor(canvas.height * scale));
      Object.assign(canvas.style, {
        width: `${width}px`, height: `${height}px`,
        left: `${Math.floor((roomX - width) / 2)}px`, top: `${Math.floor((roomY - height) / 2)}px`,
      });
    };
    const on = (name, handler) => {
      win.addEventListener(name, handler);
      out.off.push(() => { try { win.removeEventListener(name, handler); } catch (e) { /* that window is gone */ } });
    };
    on('resize', out.fit);
    // The window is closing, or its page was loaded anew: seen a moment later.
    on('pagehide', () => {
      if (out.place === 'pip') this._outSeen(view, out, true);
      else setTimeout(() => this._outSeen(view, out), 0);
    });
    on('load', () => this._outSeen(view, out));
    this._canvasOf(view, canvas);
    out.fit();
    try { canvas.focus(); } catch (e) { /* no focus */ }
  }

  /** Looks at a view's window: closed by the person, or showing another page than the one furnished. */
  _outSeen(view, out, gone) {
    if (view.out !== out) return;
    let closed = !!gone;
    let other = false;
    try {
      closed = closed || out.win.closed;
      other = !closed && out.win.document !== view.canvas.ownerDocument;
    } catch (e) { closed = true; }
    if (closed) {
      this._return(view, 'closed');
      if (out.closing === 'end') this.close();
    } else if (other) {
      // Some browsers load the empty page once more after opening the window, and a person may
      // load it anew: the view is put into the page that is there now.
      try { this._furnish(view); } catch (e) { this._return(view, 'closed'); }
    }
  }

  /** Brings a view back onto the page's canvas. */
  _return(view, reason, quiet) {
    const out = view.out;
    if (!out) return;
    const away = view.canvas;
    const home = view.home;
    view.out = null;
    view.home = null;
    clearInterval(out.watch);
    for (const off of out.off) off();
    // A move waiting for a frame of the window never gets one once it is closed.
    if (this.moving && this.movingIn === out.win) this.moving = 0;
    try {
      if (away.width && away.height) {
        if (home.width !== away.width || home.height !== away.height) {
          home.width = away.width;
          home.height = away.height;
        }
        home.getContext('2d', { alpha: false, desynchronized: true }).drawImage(away, 0, 0);
      }
    } catch (e) { /* the next picture fills it */ }
    this._canvasOf(view, home);
    try { if (!out.win.closed) out.win.close(); } catch (e) { /* closed */ }
    if (reason === 'asked' && !quiet) { try { home.focus(); } catch (e) { /* no focus */ } }
    if (!quiet) this._where(view, reason, true);
  }

  /** Moves a view's drawing and listeners to another canvas; the decoder and the session go on. */
  _canvasOf(view, canvas) {
    if (this.live && !this.o.viewOnly) this._letGo();
    this._unlisten(view);
    view.canvas = canvas;
    view.context = null;
    if (this.listening) this._attach(view);
    this._cursorOn(view);
  }

  /** What the page is told of a view's place. */
  _where(view, reason, tell) {
    const told = {
      place: view.out ? view.out.place : 'page',
      canvas: view.canvas,
      home: view.home || view.canvas,
      window: view.out ? view.out.win : window,
      display: this._shownBy(view),
      reason,
    };
    if (tell && this.o.onView) this.o.onView(told);
    return told;
  }

  /** Control, Alt and Delete together, which a page cannot take from the keyboard. */
  ctrlAltDel() {
    if (this.live && !this.o.viewOnly) this._run(this.core.keyControl(CTRL_ALT_DEL, true, 0));
  }

  lockScreen() {
    if (this.live && !this.o.viewOnly) this._run(this.core.keyControl(LOCK_SCREEN, true, 0));
  }

  /** Sends text for the device's clipboard. */
  copyToDevice(copied) {
    if (this.live && !this.o.viewOnly && copied) { this.remoteClipboard = copied; this._run(this.core.clipboard(copied)); }
  }

  _leave() {
    if (this.live && !this.o.viewOnly) this._letGo();
  }

  _release() {
    if (this.voice && this.voice !== 'off') {
      this._voiceDown();
      this._voiceEvent('voice-off', { reason: 'closed' });
    }
    for (const off of this.listeners) off();
    this.listeners = [];
    this.listening = false;
    this._pasteStopped();
    if (this.moving) { try { (this.movingIn || window).cancelAnimationFrame(this.moving); } catch (e) { /* that window is gone */ } this.moving = 0; }
    for (const view of this.views) this._detach(view, 'ended');
  }
}

/**
 * Signs in to RustDesk's account service from the page, for the token RustDesk's servers want
 * from a controller. RustDesk's sign-in is another site's (Google, GitHub, Microsoft): this asks
 * for its address, hands it to `open` (the page opens it in a new tab or window, from the
 * person's click) and waits until the person has finished there.
 *
 * options: { provider ('google', 'github', 'microsoft', also as rustdeskSignInOptions lists
 *            them: 'oidc/google', …), open(url), api, signal (AbortSignal), fetch,
 *            identity ({ id, uuid } of this browser, kept by the page between visits; made
 *            when absent), interval (ms between questions, 2000) }
 * Answers { token, user, identity }. The token is the account's: the page keeps it where it
 * keeps a sign-in, and sends it nowhere but to RustDesk's servers through a session.
 */
export async function rustdeskSignIn(options) {
  const o = options || {};
  const api = (o.api || RUSTDESK.api).replace(/\/$/, '');
  const fetch_ = o.fetch || globalThis.fetch.bind(globalThis);
  const identity = o.identity || rustdeskIdentity();
  const asked = await fetch_(`${api}/api/oidc/auth`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({
      // The service lists a way as 'oidc/<name>' and is asked for it by the name alone.
      op: String(o.provider || 'google').replace(/^oidc\//, ''),
      id: identity.id,
      uuid: identity.uuid,
      deviceInfo: { os: browserOs(), type: 'browser', name: browserName() },
    }),
    signal: o.signal,
  }).then((r) => r.json());
  if (!asked || asked.error || !asked.url || !asked.code) {
    throw new Error((asked && asked.error) || 'The sign-in could not be started.');
  }
  await o.open(asked.url);
  const query = `${api}/api/oidc/auth-query?code=${encodeURIComponent(asked.code)}`
    + `&id=${encodeURIComponent(identity.id)}&uuid=${encodeURIComponent(identity.uuid)}`;
  const until = Date.now() + 3 * 60 * 1000;
  while (Date.now() < until) {
    await new Promise((resolve, reject) => {
      const timer = setTimeout(resolve, o.interval || 2000);
      if (o.signal) {
        o.signal.addEventListener('abort', () => { clearTimeout(timer); reject(new Error('The sign-in was cancelled.')); }, { once: true });
      }
    });
    if (o.signal && o.signal.aborted) throw new Error('The sign-in was cancelled.');
    const answer = await fetch_(query, { signal: o.signal }).then((r) => r.json()).catch(() => null);
    if (answer && answer.access_token) {
      return { token: answer.access_token, user: answer.user || null, identity };
    }
    // Until the person has finished, the service says that nobody signed in for this code yet.
    if (answer && answer.error && !/No authed oidc is found/i.test(answer.error)) {
      throw new Error(answer.error);
    }
  }
  throw new Error('The sign-in was not finished in time.');
}

/** The ways to sign in that RustDesk's account service offers, e.g. ['oidc/google', 'oidc/github']. */
export async function rustdeskSignInOptions(options) {
  const o = options || {};
  const api = (o.api || RUSTDESK.api).replace(/\/$/, '');
  const fetch_ = o.fetch || globalThis.fetch.bind(globalThis);
  const list = await fetch_(`${api}/api/login-options`, { signal: o.signal }).then((r) => r.json());
  return Array.isArray(list) ? list.filter((x) => typeof x === 'string' && x.startsWith('oidc/')) : [];
}

/** What this browser calls itself to the account service: made once, kept by the page. */
export function rustdeskIdentity() {
  const bytes = crypto.getRandomValues(new Uint8Array(20));
  const id = String(100000000 + (new DataView(bytes.buffer).getUint32(0) % 900000000));
  const uuid = btoa(String.fromCharCode(...bytes.subarray(4)));
  return { id, uuid };
}

function browserOs() {
  const p = (globalThis.navigator && (navigator.userAgentData?.platform || navigator.platform)) || '';
  if (/mac/i.test(p)) return 'macos';
  if (/win/i.test(p)) return 'windows';
  if (/android/i.test(p)) return 'android';
  if (/iphone|ipad/i.test(p)) return 'ios';
  return 'linux';
}

function browserName() {
  const ua = (globalThis.navigator && navigator.userAgent) || '';
  const m = ua.match(/(Edg|Firefox|Chrome|Safari)\/(\d+)/);
  return m ? `${m[1] === 'Edg' ? 'Edge' : m[1]} ${m[2]}` : 'Browser';
}

// --- Sound and pictures in the page (DESIGN.md §3.7 voice, §3.8 screen sharing) ---
//
// Everything goes inside the session or the help channel, encoded with the browser's WebCodecs:
// never WebRTC media, so voice and the shared screen are as post-quantum as the channel.

/** The browser's media classes, or those a page or a test hands in as options.media. */
function mediaOf(o) {
  const given = (o && o.media) || {};
  const g = globalThis;
  const pick = (name) => (name in given ? given[name] : g[name]);
  return {
    VideoEncoder: pick('VideoEncoder'),
    VideoDecoder: pick('VideoDecoder'),
    EncodedVideoChunk: pick('EncodedVideoChunk'),
    VideoFrame: pick('VideoFrame'),
    AudioEncoder: pick('AudioEncoder'),
    AudioDecoder: pick('AudioDecoder'),
    EncodedAudioChunk: pick('EncodedAudioChunk'),
    AudioData: pick('AudioData'),
    AudioContext: pick('AudioContext') || pick('webkitAudioContext'),
    MediaStreamTrackProcessor: pick('MediaStreamTrackProcessor'),
    document: pick('document'),
    navigator: pick('navigator'),
    now: given.now || (() => (typeof performance === 'object' ? performance.now() : Date.now())),
  };
}

/** What this browser can do: share a screen, watch one, speak. */
function mediaSupport(o) {
  const m = mediaOf(o);
  const devices = m.navigator && m.navigator.mediaDevices;
  const fn = (x) => typeof x === 'function';
  return {
    screen: fn(m.VideoEncoder) && !!devices && fn(devices.getDisplayMedia)
      && (fn(m.MediaStreamTrackProcessor) || (fn(m.VideoFrame) && !!m.document)),
    view: fn(m.VideoDecoder) && fn(m.EncodedVideoChunk),
    voice: fn(m.AudioEncoder) && fn(m.AudioDecoder) && fn(m.EncodedAudioChunk) && fn(m.AudioData)
      && fn(m.AudioContext) && !!devices && fn(devices.getUserMedia),
  };
}

const VOICE_RATE = 48000;
const VOICE_FRAME_US = 20000; // 20 ms Opus packets
const OPUS_RATES = [8000, 12000, 16000, 24000, 48000];
const JITTER_S = 0.06; // what is held before the first packet plays, and after a gap
const LATE_S = 0.4; // further behind than this, packets are dropped until it catches up

/**
 * One side's voice: the microphone encoded to Opus (WebCodecs) and handed to `send`, and the
 * other side's Opus packets decoded and played with WebAudio behind a small jitter buffer.
 */
class VoiceLink {
  constructor(m, send) {
    this.m = m;
    this.send = send;
    this.muted = false;
    this.over = false;
    this.playAt = 0;
    this.stamp = 0;
    this.sent = 0;
    this.played = 0;
  }

  /** The sound's context. Made from the person's click: a browser starts sound only then. */
  context() {
    if (!this.ctx) {
      try {
        this.ctx = new this.m.AudioContext({ sampleRate: VOICE_RATE, latencyHint: 'interactive' });
      } catch (e) {
        this.ctx = new this.m.AudioContext();
      }
    }
    try {
      const resumed = this.ctx.resume && this.ctx.resume();
      if (resumed && resumed.catch) resumed.catch(() => {});
    } catch (e) { /* closed */ }
    return this.ctx;
  }

  /** Starts sending the microphone of `stream` (the page's getUserMedia). */
  startMic(stream) {
    const track = stream && stream.getAudioTracks && stream.getAudioTracks()[0];
    if (!track) throw new Error('The stream has no microphone.');
    if (this.encoder) return;
    this.encoder = new this.m.AudioEncoder({
      output: (chunk) => {
        if (this.over || this.muted) return;
        const bytes = new Uint8Array(chunk.byteLength);
        chunk.copyTo(bytes);
        this.sent += 1;
        this.send(bytes);
      },
      error: () => { this.encoder = null; },
    });
    this.rate = 0;
    if (typeof this.m.MediaStreamTrackProcessor === 'function') this._read(track, stream);
    else this._tap(stream);
  }

  _encode(samples, rate, timestamp) {
    if (this.over || this.muted || !this.encoder) return;
    try {
      if (this.rate !== rate) {
        this.encoder.configure({
          codec: 'opus', sampleRate: rate, numberOfChannels: 1, bitrate: 32000,
          opus: { frameDuration: VOICE_FRAME_US },
        });
        this.rate = rate;
      }
      const data = new this.m.AudioData({
        format: 'f32-planar', sampleRate: rate, numberOfFrames: samples.length, numberOfChannels: 1,
        timestamp, data: samples,
      });
      this.encoder.encode(data);
      data.close();
    } catch (e) { /* this piece is lost; the next goes on */ }
  }

  /** The microphone's own pieces (Chrome, Edge), the first channel of each. */
  async _read(track, stream) {
    let reader;
    try { reader = new this.m.MediaStreamTrackProcessor({ track }).readable.getReader(); } catch (e) { this._tap(stream); return; }
    this.reader = reader;
    for (;;) {
      let got;
      try { got = await reader.read(); } catch (e) { break; }
      if (got.done) break;
      const piece = got.value;
      if (this.over) { piece.close(); break; }
      try {
        if (!OPUS_RATES.includes(piece.sampleRate)) {
          // Opus takes its own rates only: the context (48 kHz) resamples instead.
          piece.close();
          this.reader = null;
          try { reader.cancel(); } catch (e) { /* done */ }
          this._tap(stream);
          return;
        }
        const mono = new Float32Array(piece.numberOfFrames);
        piece.copyTo(mono, { planeIndex: 0, format: 'f32-planar' });
        this._encode(mono, piece.sampleRate, piece.timestamp);
      } catch (e) { /* a piece that does not copy is skipped */ }
      try { piece.close(); } catch (e) { /* closed */ }
    }
  }

  /** The microphone through the sound context (browsers without the track processor). */
  _tap(stream) {
    if (this.over) return;
    const ctx = this.context();
    const source = ctx.createMediaStreamSource(stream);
    const tap = ctx.createScriptProcessor(2048, 1, 1);
    let at = 0;
    tap.onaudioprocess = (event) => {
      const samples = new Float32Array(event.inputBuffer.getChannelData(0));
      this._encode(samples, ctx.sampleRate, Math.round((at * 1e6) / ctx.sampleRate));
      at += samples.length;
    };
    source.connect(tap);
    tap.connect(ctx.destination); // silent: the tap writes nothing to its output
    this.tapped = { source, tap };
  }

  /** Plays one Opus packet of the other side; `format` { sampleRate, channels } as it said. */
  play(bytes, format) {
    if (this.over || !bytes.length) return;
    const rate = (format && format.sampleRate) || VOICE_RATE;
    const channels = (format && format.channels) || 1;
    const key = `${rate}/${channels}`;
    if (!this.decoder || this.decoderKey !== key || this.decoder.state === 'closed') {
      this._closeDecoder();
      try {
        this.decoder = new this.m.AudioDecoder({ output: (d) => this._out(d), error: () => this._closeDecoder() });
        this.decoder.configure({ codec: 'opus', sampleRate: rate, numberOfChannels: channels });
        this.decoderKey = key;
      } catch (e) { this._closeDecoder(); return; }
    }
    this.stamp += VOICE_FRAME_US;
    try {
      this.decoder.decode(new this.m.EncodedAudioChunk({ type: 'key', timestamp: this.stamp, data: bytes }));
    } catch (e) { this._closeDecoder(); }
  }

  _out(decoded) {
    try {
      const ctx = this.ctx;
      if (this.over || !ctx) return;
      const frames = decoded.numberOfFrames;
      const channels = decoded.numberOfChannels;
      const buffer = ctx.createBuffer(channels, frames, decoded.sampleRate);
      for (let c = 0; c < channels; c += 1) {
        const plane = new Float32Array(frames);
        decoded.copyTo(plane, { planeIndex: c, format: 'f32-planar' });
        buffer.copyToChannel(plane, c);
      }
      const now = ctx.currentTime;
      if (this.playAt < now) this.playAt = now + JITTER_S;
      else if (this.playAt - now > LATE_S) return;
      const source = ctx.createBufferSource();
      source.buffer = buffer;
      source.connect(ctx.destination);
      source.start(this.playAt);
      this.playAt += buffer.duration;
      this.played += 1;
    } catch (e) {
      /* a packet that does not play is skipped */
    } finally {
      try { decoded.close(); } catch (e) { /* closed */ }
    }
  }

  _closeDecoder() {
    if (this.decoder && this.decoder.state !== 'closed') { try { this.decoder.close(); } catch (e) { /* closed */ } }
    this.decoder = null;
  }

  stop() {
    if (this.over) return;
    this.over = true;
    if (this.reader) { try { this.reader.cancel(); } catch (e) { /* done */ } }
    if (this.tapped) {
      try { this.tapped.source.disconnect(); this.tapped.tap.disconnect(); } catch (e) { /* gone */ }
      this.tapped.tap.onaudioprocess = null;
    }
    if (this.encoder && this.encoder.state !== 'closed') { try { this.encoder.close(); } catch (e) { /* closed */ } }
    this.encoder = null;
    this._closeDecoder();
    if (this.ctx) { try { const c = this.ctx.close(); if (c && c.catch) c.catch(() => {}); } catch (e) { /* closed */ } }
  }
}

// The help channel's frames. A frame's plaintext is either the page's JSON (it begins with "{")
// or a media frame, which begins with its kind:
//   video (1): kind u8 · flags u8 (1 key frame) · codec u8 (1 VP9, 3 VP8, 4 H.264) · 0 · picture number
//              u32 BE · piece u16 BE · pieces u16 BE · time ms u32 BE · width u16 BE · height u16 BE
//              · the piece of the encoded picture. A picture over one frame goes in pieces, in
//              order, each frame at most 64 KiB in all.
//   voice (2): kind u8 · 0 · packet number u32 BE · time ms u32 BE · one Opus packet (48 kHz, mono).
// Media frames go only to an end that said it takes them ({t:"caps", media: 1}).
const MEDIA_VIDEO = 1;
const MEDIA_VOICE = 2;
const VIDEO_HEAD = 20;
const VOICE_HEAD = 10;
const HELP_FRAME_MAX = 64 * 1024;
const VIDEO_PIECE_MAX = HELP_FRAME_MAX - VIDEO_HEAD;
const VIDEO_PIECES_MAX = 256;
const SCREEN_CODECS = [{ id: 1, name: 'vp09.00.10.08' }, { id: 3, name: 'vp8' }];
// What a staff member's page decodes: the browsers' two, and H.264 (Annex B, the parameter sets
// before every whole picture) from the apps' help package, as phones encode it in hardware.
const SCREEN_CODEC_NAMES = { 1: 'vp09.00.10.08', 3: 'vp8', 4: 'avc1.42E01F' };
const KEY_EVERY_MS = 5000;
const BACKLOG_MAX = 1536 * 1024; // bytes waiting in the socket before pictures are skipped

/** The visitor's shared screen: pictures of a stream, encoded and cut into frames. */
class ScreenSender {
  constructor(m, stream, options, out) {
    this.m = m;
    this.stream = stream;
    this.fps = Math.min(30, Math.max(1, Number((options && options.maxFps) || 10)));
    this.gap = 1000 / this.fps;
    this.out = out; // { ready(), send(bytes) → bool, ended() }
    this.over = false;
    this.lastAt = -Infinity;
    this.keyAt = -Infinity;
    this.needKey = true;
    this.number = 0;
    this.sentPictures = 0;
  }

  async start() {
    const track = this.stream && this.stream.getVideoTracks && this.stream.getVideoTracks()[0];
    if (!track) throw new Error('The stream has no picture.');
    this.track = track;
    const m = this.m;
    for (const codec of SCREEN_CODECS) {
      try {
        const answer = await m.VideoEncoder.isConfigSupported({
          codec: codec.name, width: 1920, height: 1080, framerate: this.fps, latencyMode: 'realtime',
        });
        if (answer && answer.supported) { this.codec = codec; break; }
      } catch (e) { /* not this one */ }
    }
    if (!this.codec) throw new Error('This browser cannot encode VP9 or VP8.');
    if (this.over) return;
    this.encoder = new m.VideoEncoder({
      output: (chunk) => this._encoded(chunk),
      error: () => { this.encoder = null; this.needKey = true; },
    });
    // The browser's own "Stop sharing" ends the track.
    this.ended = () => this.out.ended();
    if (track.addEventListener) track.addEventListener('ended', this.ended);
    if (typeof m.MediaStreamTrackProcessor === 'function') this._read(track);
    else this._poll();
  }

  async _read(track) {
    let reader;
    try { reader = new this.m.MediaStreamTrackProcessor({ track }).readable.getReader(); } catch (e) { this._poll(); return; }
    this.reader = reader;
    for (;;) {
      let got;
      try { got = await reader.read(); } catch (e) { break; }
      if (got.done) break;
      this._picture(got.value);
      if (this.over) break;
    }
  }

  /** Without the track processor: the stream in a video element, taken at the frame rate. */
  _poll() {
    const m = this.m;
    const video = m.document.createElement('video');
    video.muted = true;
    video.playsInline = true;
    video.srcObject = this.stream;
    const played = video.play && video.play();
    if (played && played.catch) played.catch(() => {});
    this.video = video;
    const tick = () => {
      if (this.over) return;
      if (video.readyState >= 2 && video.videoWidth) {
        try { this._picture(new m.VideoFrame(video, { timestamp: Math.round(m.now() * 1000) })); } catch (e) { /* not yet */ }
      }
      this.timer = setTimeout(tick, this.gap);
    };
    tick();
  }

  _picture(frame) {
    const now = this.m.now();
    const skip = this.over || !this.encoder || now - this.lastAt < this.gap - 1;
    if (skip || !this.out.ready() || this.encoder.encodeQueueSize > 2) {
      // A picture skipped for the line, not for the rate, is followed by a whole one.
      if (!skip) this.needKey = true;
      try { frame.close(); } catch (e) { /* closed */ }
      return;
    }
    this.lastAt = now;
    const width = frame.displayWidth;
    const height = frame.displayHeight;
    try {
      if (this.width !== width || this.height !== height) {
        this.encoder.configure({
          codec: this.codec.name, width, height, framerate: this.fps, latencyMode: 'realtime',
          bitrate: Math.round(Math.min(4e6, Math.max(3e5, width * height * 1.2))),
        });
        this.width = width;
        this.height = height;
        this.needKey = true;
      }
      const key = this.needKey || now - this.keyAt >= KEY_EVERY_MS;
      if (key) { this.keyAt = now; this.needKey = false; }
      this.encoder.encode(frame, { keyFrame: key });
    } catch (e) {
      this.needKey = true;
    } finally {
      try { frame.close(); } catch (e) { /* closed */ }
    }
  }

  /** One encoded picture → its frames. */
  _encoded(chunk) {
    if (this.over) return;
    const data = new Uint8Array(chunk.byteLength);
    chunk.copyTo(data);
    const pieces = Math.max(1, Math.ceil(data.length / VIDEO_PIECE_MAX));
    if (pieces > VIDEO_PIECES_MAX) { this.needKey = true; return; }
    this.number = (this.number + 1) >>> 0;
    const time = Math.floor(chunk.timestamp / 1000) >>> 0;
    for (let i = 0; i < pieces; i += 1) {
      const part = data.subarray(i * VIDEO_PIECE_MAX, Math.min(data.length, (i + 1) * VIDEO_PIECE_MAX));
      const frame = new Uint8Array(VIDEO_HEAD + part.length);
      const view = new DataView(frame.buffer);
      frame[0] = MEDIA_VIDEO;
      frame[1] = chunk.type === 'key' ? 1 : 0;
      frame[2] = this.codec.id;
      view.setUint32(4, this.number);
      view.setUint16(8, i);
      view.setUint16(10, pieces);
      view.setUint32(12, time);
      view.setUint16(16, Math.min(this.width || 0, 65535));
      view.setUint16(18, Math.min(this.height || 0, 65535));
      frame.set(part, VIDEO_HEAD);
      if (!this.out.send(frame)) { this.needKey = true; return; }
    }
    this.sentPictures += 1;
  }

  stop() {
    if (this.over) return;
    this.over = true;
    clearTimeout(this.timer);
    if (this.reader) { try { this.reader.cancel(); } catch (e) { /* done */ } }
    if (this.track && this.track.removeEventListener && this.ended) this.track.removeEventListener('ended', this.ended);
    if (this.video) { try { this.video.pause(); this.video.srcObject = null; } catch (e) { /* gone */ } }
    if (this.encoder && this.encoder.state !== 'closed') { try { this.encoder.close(); } catch (e) { /* closed */ } }
    this.encoder = null;
  }
}

/** The staff member's view of the shared screen: frames put together, decoded, drawn. */
class ScreenReceiver {
  constructor(m, handle) {
    this.m = m;
    this.handle = handle;
    this.picture = null;
    this.decoder = null;
    this.codec = 0;
    this.keyed = false;
    this.asked = -Infinity;
    this.stamp = 0;
    this.decoded = 0;
  }

  attach(canvas) {
    this.canvas = canvas;
    this.context = null;
    this.keyed = false;
    this._askKey(true);
  }

  /** One video frame of the channel. */
  frame(bytes) {
    if (bytes.length <= VIDEO_HEAD) return;
    const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    const head = {
      key: (bytes[1] & 1) === 1,
      codec: bytes[2],
      number: view.getUint32(4),
      piece: view.getUint16(8),
      pieces: view.getUint16(10),
      width: view.getUint16(16),
      height: view.getUint16(18),
    };
    if (!SCREEN_CODEC_NAMES[head.codec] || head.pieces < 1 || head.pieces > VIDEO_PIECES_MAX || head.piece >= head.pieces) {
      this.picture = null;
      return;
    }
    const part = bytes.subarray(VIDEO_HEAD);
    if (head.piece === 0) {
      this.picture = { ...head, parts: [part], size: part.length };
    } else {
      const p = this.picture;
      if (!p || p.number !== head.number || p.parts.length !== head.piece || p.pieces !== head.pieces) {
        // A piece out of its picture: the picture is lost, and a whole one is asked for.
        this.picture = null;
        this.keyed = false;
        this._askKey();
        return;
      }
      p.parts.push(part);
      p.size += part.length;
    }
    const p = this.picture;
    if (p.parts.length < p.pieces) return;
    this.picture = null;
    let data = p.parts[0];
    if (p.parts.length > 1) {
      data = new Uint8Array(p.size);
      let at = 0;
      for (const one of p.parts) { data.set(one, at); at += one.length; }
    }
    this.handle._screenPicture(p);
    this._decode(p, data);
  }

  _decode(p, data) {
    const m = this.m;
    if (!this.canvas) { this.keyed = false; return; }
    if (!this.decoder || this.codec !== p.codec || this.decoder.state === 'closed') {
      this._close();
      try {
        this.decoder = new m.VideoDecoder({
          output: (frame) => this._draw(frame),
          error: () => { this._close(); this._askKey(); },
        });
        this.decoder.configure({ codec: SCREEN_CODEC_NAMES[p.codec], optimizeForLatency: true });
        this.codec = p.codec;
      } catch (e) { this._close(); return; }
    }
    if (!this.keyed) {
      if (!p.key) { this._askKey(); return; }
      this.keyed = true;
    }
    this.stamp += 1;
    try {
      this.decoder.decode(new m.EncodedVideoChunk({ type: p.key ? 'key' : 'delta', timestamp: this.stamp * 1000, data }));
    } catch (e) {
      this._close();
      this._askKey();
    }
  }

  _draw(frame) {
    try {
      const canvas = this.canvas;
      if (!canvas || this.handle.screen !== 'on') return;
      if (canvas.width !== frame.displayWidth || canvas.height !== frame.displayHeight) {
        canvas.width = frame.displayWidth;
        canvas.height = frame.displayHeight;
        this.context = null;
      }
      this.context = this.context || canvas.getContext('2d', { alpha: false, desynchronized: true });
      this.context.drawImage(frame, 0, 0);
      this.decoded += 1;
    } catch (e) {
      /* the canvas is gone */
    } finally {
      try { frame.close(); } catch (e) { /* closed */ }
    }
  }

  /** Asks the visitor's page for a whole picture, at most once a second. */
  _askKey(now) {
    const t = this.m.now();
    if (!now && t - this.asked < 1000) return;
    this.asked = t;
    this.handle._send({ t: 'key-request' });
  }

  _close() {
    if (this.decoder && this.decoder.state !== 'closed') { try { this.decoder.close(); } catch (e) { /* closed */ } }
    this.decoder = null;
    this.keyed = false;
  }

  off() {
    this._close();
    this.picture = null;
  }
}

// --- The help channel (DESIGN.md §3.8, SRM35) ---

/** Why a help channel closed, as onState('closed', { reason }) says it. */
export const HELP_CLOSE_REASONS = Object.freeze([
  'closed', // this end called close()
  'bye', // the other end said goodbye
  'peer_left', // the other end's socket went away without a goodbye
  'no_peer', // the other end never came: the relay keeps a waiting leg 30 s (call reopen())
  'unreachable', // the relay's socket did not open or broke before the pair was asked for
  'relay_failed', // the relay's own key exchange did not verify
  'auth_failed', // the other end's exchange or key confirmation did not verify (wrong pair secret)
  'tampered', // a frame did not open once the channel was secure
  'protocol', // the other end sent something that is not this protocol
  'invalid', // the options are not a pair
]);

const HELP_HEARTBEAT_MS = 10000;
const HELP_WAIT_MS = 35000;

/** One attempt of a help channel: one relay leg. */
class HelpLeg {
  constructor(o, handle) {
    this.o = o;
    this.handle = handle;
    this.WS = o.WebSocket || globalThis.WebSocket;
    this.over = false;
    this.asked = false; // the pairing request went to the relay
    this.heard = false; // a frame of the other end came
    this.secure = false;
  }

  async start() {
    this.handle._state('connecting');
    try {
      await load(this.o.wasm);
      if (this.over) return;
      this.core = new WebHelpChannel(String(this.o.serverKey || ''), String(this.o.uuid || ''),
        String(this.o.secret || ''), String(this.o.role || ''));
      if (this.o.serverPqPin) this.core.pinServer(String(this.o.serverPqPin));
    } catch (e) {
      this._end('invalid');
      return;
    }
    let ws;
    try { ws = new this.WS(this.o.relay); } catch (e) { this._end('unreachable'); return; }
    this.ws = ws;
    ws.binaryType = 'arraybuffer';
    ws.onmessage = (event) => {
      if (this.over || typeof event.data === 'string') return;
      if (this.asked && event.data.byteLength > 0) this.heard = true;
      this._run(this.core.relayIn(new Uint8Array(event.data)));
    };
    ws.onerror = () => {};
    ws.onclose = () => {
      if (this.over) return;
      if (this.secure) this._end('peer_left');
      else if (!this.asked) this._end('unreachable');
      else this._end(this.heard ? 'peer_left' : 'no_peer');
    };
    this.wait = setTimeout(() => { if (!this.secure) this._end(this.heard ? 'peer_left' : 'no_peer'); },
      this.o.waitMs || HELP_WAIT_MS);
  }

  _run(packed) {
    for (const [kind, payload] of actions(packed)) {
      if (this.over) return;
      switch (kind) {
        case 3:
          this.ws.send(payload.slice());
          if (!this.asked) {
            // The answer to the relay's exchange and the pairing request (and the staff member's
            // hello, which the relay holds for the other leg). The relay drops a pair that is
            // silent for 30 s and never passes an empty frame on.
            this.asked = true;
            this.heartbeat = setInterval(() => {
              if (!this.over && this.ws.readyState === 1) this.ws.send(new Uint8Array(0));
            }, HELP_HEARTBEAT_MS);
          }
          break;
        case 20:
          this.secure = true;
          clearTimeout(this.wait);
          this.handle._state('secure');
          this.handle._secure(this);
          break;
        case 21: {
          // A media frame begins with its kind; the page's JSON with "{".
          if (payload.length && payload[0] !== 0x7b) {
            if (!this.handle._media(this, payload)) { this._end('protocol'); return; }
            break;
          }
          let message;
          try { message = JSON.parse(text(payload)); } catch (e) { message = null; }
          if (!message || typeof message !== 'object' || Array.isArray(message) || typeof message.t !== 'string') {
            this._end('protocol');
            return;
          }
          const passed = this.handle._incoming(message);
          if (passed) {
            try { this.o.onMessage && this.o.onMessage(passed); } catch (e) { /* the page's own */ }
          }
          if (message.t === 'bye') this._end('bye');
          break;
        }
        case 22: this._end(text(payload)); break;
        default: break;
      }
    }
  }

  send(message) {
    if (this.over || !this.secure || !message || typeof message.t !== 'string') return false;
    return this.sendBytes(new TextEncoder().encode(JSON.stringify(message)));
  }

  /** One frame of bytes (the page's JSON or a media frame), sealed and sent. */
  sendBytes(bytes) {
    if (this.over || !this.secure) return false;
    let frame;
    try { frame = this.core.send(bytes); } catch (e) { return false; }
    this.ws.send(frame);
    return true;
  }

  /** Bytes the socket has not sent yet. */
  backlog() {
    return (this.ws && Number(this.ws.bufferedAmount)) || 0;
  }

  close(reason) {
    if (this.over) return;
    if (this.secure && reason === 'closed') this.send({ t: 'bye' });
    this._end(reason);
  }

  _end(reason) {
    if (this.over) return;
    this.over = true;
    clearTimeout(this.wait);
    clearInterval(this.heartbeat);
    if (this.core) { try { this.core.end(); } catch (e) { /* ended */ } }
    if (this.ws) {
      const ws = this.ws;
      ws.onclose = null; ws.onerror = null; ws.onmessage = null;
      try { ws.close(); } catch (e) { /* already closed */ }
    }
    this.handle._closed(this, reason);
  }
}

// Messages the channel keeps to itself, and what a visitor's page never takes from a pair: a
// browser is not controlled, so nothing that looks like input passes.
const HELP_OWN = new Set(['caps', 'key-request']);
const HELP_INPUT = new Set(['input', 'mouse', 'key', 'keydown', 'keyup', 'click', 'wheel', 'scroll', 'touch', 'pointer-event']);
const POINT_GAP_MS = 1000 / 30;
const MARK_KINDS = ['circle', 'arrow'];

/** The staff in one visitor's page: one of them points at a time (RH25). */
class HelpGroup {
  constructor() {
    this.members = new Set();
    this.holder = null;
    this.holderName = null;
  }

  take(member, by) {
    this.holder = member;
    this.holderName = by === undefined || by === null ? null : String(by).slice(0, 120);
    for (const other of this.members) {
      if (other !== member) other._send({ t: 'control', by: this.holderName });
    }
  }

  leave(member) {
    this.members.delete(member);
    if (this.holder === member) {
      this.holder = null;
      this.holderName = null;
      for (const other of this.members) other._send({ t: 'control', by: null });
    }
  }
}

const VISITOR_GROUP = new HelpGroup();
const unit = (v) => (Number.isFinite(v) ? Math.round(Math.min(1, Math.max(0, v)) * 10000) / 10000 : null);

/** What HelpChannel.open answers: one end of a help pair, with its screen, voice and pointer. */
class HelpHandle {
  constructor(o) {
    this.o = o;
    this.m = mediaOf(o);
    this.role = o.role;
    this.leg = null;
    this.closedState = null;
    this.state = 'connecting';
    this.screen = 'off';
    this.voice = 'off';
    this.peer = null;
    this.pointerHeldBy = null;
    this.lastPointAt = -Infinity;
    this.marks = 0;
    this.group = o.role === 'visitor' ? (o.group || VISITOR_GROUP) : null;
    if (this.group) this.group.members.add(this);
    this.receiver = o.role === 'staff' ? new ScreenReceiver(this.m, this) : null;
  }

  get reason() { return this.closedState; }

  _state(state, detail) {
    if (this.state === state && state !== 'closed') return;
    this.state = state;
    this._event(state, detail);
  }

  /** onState also tells of screen and voice; they do not change `state`, the channel's own. */
  _event(name, detail) {
    try { this.o.onState && this.o.onState(name, detail); } catch (e) { /* the page's own */ }
  }

  _closed(from, reason) {
    if (from !== this.leg) return;
    this.closedState = reason;
    this._mediaDown('closed');
    this._state('closed', { reason });
  }

  _secure() {
    const can = mediaSupport(this.o);
    this.peer = null;
    this._send({
      t: 'caps', v: 1, media: 1, screen: this.role === 'visitor' ? can.screen : can.view, voice: can.voice,
      name: this.o.name === undefined ? null : String(this.o.name),
    });
    const g = this.group;
    if (g && g.holder && g.holder !== this) this._send({ t: 'control', by: g.holderName });
  }

  _send(message) { return this.leg ? this.leg.send(message) : false; }

  _secureNow() { return !!(this.leg && this.leg.secure); }

  /** The other end takes media frames. */
  _mediaReady() { return this._secureNow() && !!(this.peer && this.peer.media); }

  send(message) { return this._send(message); }

  close() {
    if (this.leg) this.leg.close('closed');
  }

  reopen(pair) {
    // A new pair of the provider (uuid, secret, relay), or the same one again.
    if (pair && typeof pair === 'object') {
      for (const k of ['uuid', 'secret', 'relay', 'serverKey', 'serverPqPin']) if (k in pair) this.o[k] = pair[k];
    }
    const old = this.leg;
    this.leg = null;
    if (old) old.close('closed');
    this._mediaDown('closed');
    if (this.group) this.group.members.add(this);
    this.closedState = null;
    this.state = null;
    this.leg = new HelpLeg(this.o, this);
    this.leg.start();
    return this;
  }

  _mediaDown(reason) {
    clearTimeout(this.pointTimer);
    this.pointTimer = null;
    this.pendingPoint = null;
    this.pointerHeldBy = null;
    if (this.group) this.group.leave(this);
    this._voiceOff(reason);
    if (this.sender) { this.sender.stop(); this.sender = null; }
    this._screenOff(reason);
  }

  /** A message of the other end: what the page is given, or null. */
  _incoming(msg) {
    const visitor = this.role === 'visitor';
    switch (msg.t) {
      case 'caps':
        this.peer = { media: !!msg.media, screen: !!msg.screen, voice: !!msg.voice, name: typeof msg.name === 'string' ? msg.name : null };
        return null;
      case 'key-request':
        if (visitor && this.sender) this.sender.needKey = true;
        return null;
      case 'screen-request':
        return visitor ? { t: 'screen-request' } : null;
      case 'screen-off':
        if (visitor) return null;
        this._screenOff('stopped');
        return { t: 'screen-off' };
      case 'point':
      case 'mark':
        return visitor ? this._pointIn(msg) : null;
      case 'control':
        if (visitor) {
          this.group.take(this, msg.by === undefined ? (this.peer && this.peer.name) : msg.by);
          return { t: 'control', by: this.group.holderName };
        }
        this.pointerHeldBy = msg.by === null || msg.by === undefined ? null : String(msg.by);
        return { t: 'control', by: this.pointerHeldBy };
      case 'voice-request':
        if (this.voice === 'off') { this.voice = 'asked'; return { t: 'voice-request' }; }
        // Both asked at once: each has said yes by asking.
        if (this.voice === 'asking') { this._voiceAccepted(); return { t: 'voice-accepted' }; }
        return null;
      case 'voice-accepted':
        if (this.voice !== 'asking') return null; // no accept without this side's request
        this._voiceAccepted();
        return { t: 'voice-accepted' };
      case 'voice-declined':
        if (this.voice !== 'asking') return null;
        this._voiceOff('declined');
        return { t: 'voice-declined' };
      case 'screen-declined':
        return visitor ? null : { t: 'screen-declined' };
      case 'voice-end':
        if (this.voice === 'off') return null;
        this._voiceOff('peer_ended');
        return { t: 'voice-end' };
      case 'voice-mute':
        return this.voice === 'on' || this.voice === 'accepted' ? { t: 'voice-mute', on: !!msg.on } : null;
      default:
        if (HELP_OWN.has(msg.t)) return null;
        if (visitor && HELP_INPUT.has(msg.t)) return null;
        return msg;
    }
  }

  /** A media frame of the other end; false when it is not one. */
  _media(leg, bytes) {
    if (leg !== this.leg) return true;
    switch (bytes[0]) {
      case MEDIA_VIDEO:
        // Only a visitor shares a screen; a staff member's page takes pictures.
        if (this.role === 'staff') this.receiver.frame(bytes);
        return true;
      case MEDIA_VOICE:
        if (bytes.length > VOICE_HEAD && this.voiceLink && (this.voice === 'on' || this.voice === 'accepted')) {
          this.voiceLink.play(bytes.subarray(VOICE_HEAD));
        }
        return true;
      default:
        return false;
    }
  }

  // ---- screen ----

  /**
   * The visitor shares a screen: `stream` from the page's own getDisplayMedia, `options.maxFps`
   * (10 by default). Resolves true when sharing started.
   */
  async startScreen(stream, options) {
    if (this.role !== 'visitor' || this.closedState) return false;
    if (this.sender) { this.sender.stop(); this.sender = null; }
    const sender = new ScreenSender(this.m, stream, options, {
      ready: () => this._mediaReady() && this.leg.backlog() < BACKLOG_MAX,
      send: (bytes) => (this.leg ? this.leg.sendBytes(bytes) : false),
      ended: () => { if (this.sender === sender) this.stopScreen(); },
    });
    this.sender = sender;
    try {
      await sender.start();
    } catch (e) {
      if (this.sender === sender) this.sender = null;
      sender.stop();
      return false;
    }
    if (this.sender !== sender) return false;
    this.screen = 'on';
    this._event('screen-on', { sharing: true });
    return true;
  }

  /** The visitor says no to a staff member's screen request: { t: 'screen-declined' } there. */
  declineScreen() {
    return this.role === 'visitor' && this._send({ t: 'screen-declined' });
  }

  /** The visitor stops sharing. The page stops its own stream. */
  stopScreen() {
    if (this.role !== 'visitor' || !this.sender) return false;
    this.sender.stop();
    this.sender = null;
    this._send({ t: 'screen-off' });
    this._screenOff('stopped');
    return true;
  }

  /** The staff member's canvas for the shared screen. */
  attachScreen(canvas) {
    if (this.role !== 'staff' || !canvas) return false;
    this.receiver.attach(canvas);
    return true;
  }

  /** The staff member asks the visitor to share a screen: { t: 'screen-request' } there. */
  requestScreen() {
    return this.role === 'staff' && this._send({ t: 'screen-request' });
  }

  _screenPicture(p) {
    if (this.screen === 'on') return;
    this.screen = 'on';
    this._event('screen-on', { width: p.width, height: p.height });
  }

  _screenOff(reason) {
    if (this.receiver) this.receiver.off();
    if (this.screen === 'off') return;
    this.screen = 'off';
    this._event('screen-off', { reason });
  }

  // ---- voice ----

  _voiceLink() {
    if (!this.voiceLink) {
      let number = 0;
      this.voiceLink = new VoiceLink(this.m, (packet) => {
        if (this.voice !== 'on' || !this._mediaReady()) return;
        const frame = new Uint8Array(VOICE_HEAD + packet.length);
        const view = new DataView(frame.buffer);
        frame[0] = MEDIA_VOICE;
        number = (number + 1) >>> 0;
        view.setUint32(2, number);
        view.setUint32(6, Math.floor(this.m.now()) >>> 0);
        frame.set(packet, VOICE_HEAD);
        this.leg.sendBytes(frame);
      });
      this.voiceLink.muted = !!this.muted;
    }
    return this.voiceLink;
  }

  /** Asks the other side for voice; `mic` (optional) starts at once when they accept. */
  requestVoice(mic) {
    if (!this._secureNow() || this.voice !== 'off') return false;
    this._voiceLink().context(); // from the click: the sound may start later
    this.voiceMic = mic || null;
    this.voice = 'asking';
    this._send({ t: 'voice-request' });
    return true;
  }

  /** Accepts the other side's request with this side's microphone. */
  acceptVoice(mic) {
    if (this.voice !== 'asked' || !mic) return false;
    this._voiceLink().context();
    if (!this._voiceOn(mic)) return false;
    this._send({ t: 'voice-accepted' });
    return true;
  }

  declineVoice() {
    if (this.voice !== 'asked') return false;
    this.voice = 'off';
    this._send({ t: 'voice-declined' });
    return true;
  }

  /** After { t: 'voice-accepted' }: this side's microphone. */
  startVoice(mic) {
    if (this.voice !== 'accepted' || !mic) return false;
    return this._voiceOn(mic);
  }

  /** Mutes this side's microphone, or lets it speak again. */
  mute(on) {
    this.muted = !!on;
    if (this.voiceLink) this.voiceLink.muted = this.muted;
    if (this.voice === 'on') this._send({ t: 'voice-mute', on: this.muted });
    return this.voice !== 'off';
  }

  /** Ends voice, or withdraws this side's request. */
  endVoice() {
    if (this.voice === 'off') return false;
    this._send({ t: 'voice-end' });
    this._voiceOff('ended');
    return true;
  }

  _voiceAccepted() {
    this.voice = 'accepted';
    this._voiceLink();
    if (this.voiceMic) this._voiceOn(this.voiceMic);
  }

  _voiceOn(mic) {
    try { this._voiceLink().startMic(mic); } catch (e) { return false; }
    this.voice = 'on';
    this._event('voice-on', { muted: !!this.muted });
    return true;
  }

  _voiceOff(reason) {
    const was = this.voice;
    this.voice = 'off';
    this.voiceMic = null;
    if (this.voiceLink) { this.voiceLink.stop(); this.voiceLink = null; }
    if (was !== 'off') this._event('voice-off', { reason });
  }

  // ---- pointing ----

  /** The staff member's pointer on the shared picture: x and y from 0 to 1, at most 30 a second. */
  point(x, y) {
    if (this.role !== 'staff' || !this._secureNow() || this.pointerHeldBy !== null) return false;
    const px = unit(x);
    const py = unit(y);
    if (px === null || py === null) return false;
    this.pendingPoint = { x: px, y: py };
    if (this.pointTimer) return true;
    const wait = this.lastPointAt + POINT_GAP_MS - this.m.now();
    if (wait <= 0) this._flushPoint();
    else this.pointTimer = setTimeout(() => { this.pointTimer = null; this._flushPoint(); }, wait);
    return true;
  }

  _flushPoint() {
    const p = this.pendingPoint;
    this.pendingPoint = null;
    if (!p || this.pointerHeldBy !== null) return;
    this.lastPointAt = this.m.now();
    this._send({ t: 'point', x: p.x, y: p.y });
  }

  /** A short mark on the shared picture: { kind: 'circle' | 'arrow', x, y, ttl_ms }. */
  mark(mark) {
    if (this.role !== 'staff' || !this._secureNow() || this.pointerHeldBy !== null || !mark) return false;
    if (!MARK_KINDS.includes(mark.kind)) return false;
    const x = unit(mark.x);
    const y = unit(mark.y);
    if (x === null || y === null) return false;
    const ttl = Number.isFinite(mark.ttl_ms) ? Math.round(Math.min(10000, Math.max(500, mark.ttl_ms))) : 3000;
    this.marks += 1;
    return this._send({ t: 'mark', id: this.marks, kind: mark.kind, x, y, ttl_ms: ttl });
  }

  /** Takes the pointer from another staff member in the same request. */
  takePointer() {
    if (this.role !== 'staff' || !this._secureNow()) return false;
    this.pointerHeldBy = null;
    return this._send({ t: 'control', by: this.o.name === undefined ? null : String(this.o.name) });
  }

  /** A point or mark at the visitor's page: from the staff member who has the pointer only. */
  _pointIn(msg) {
    const g = this.group;
    if (g.holder && g.holder !== this) return null;
    const x = unit(msg.x);
    const y = unit(msg.y);
    if (x === null || y === null) return null;
    let out;
    if (msg.t === 'point') out = { t: 'point', x, y };
    else {
      if (!MARK_KINDS.includes(msg.kind)) return null;
      const ttl = Number.isFinite(msg.ttl_ms) ? Math.round(Math.min(10000, Math.max(500, msg.ttl_ms))) : 3000;
      out = { t: 'mark', id: msg.id, kind: msg.kind, x, y, ttl_ms: ttl };
    }
    // The first to point takes the pointer.
    if (!g.holder) g.take(this, this.peer && this.peer.name);
    out.by = g.holderName;
    return out;
  }
}

/**
 * The help channel: one end of a help pair the provider gave this page.
 *
 * HelpChannel.open({ relay, uuid, secret, role, serverKey, serverPqPin, name, onMessage, onState,
 *                    WebSocket, wasm, waitMs, media, group }) → handle
 * - relay: the relay's WebSocket address (wss://…); uuid: the pair's id; secret: base64url of
 *   the pair's 32 bytes; role: 'staff' (starts the exchange) or 'visitor'. name: this end's
 *   name, told to the other end (a staff member's names who points).
 * - serverKey: the SuperRemote server's public key (base64), as for a session; serverPqPin: the
 *   pin of its ML-DSA-65 key, optional.
 * - onState(state, detail): 'connecting' → 'secure' → 'closed' with detail { reason } (one of
 *   HELP_CLOSE_REASONS); handle.state is that. onState also tells of media, without changing
 *   handle.state: 'screen-on' ({ width, height } at a staff member's page with the first picture;
 *   { sharing: true } at the visitor's), 'screen-off' ({ reason: 'stopped' | 'closed' }),
 *   'voice-on' and 'voice-off' ({ reason: 'ended' | 'peer_ended' | 'declined' | 'closed' }).
 * - onMessage(obj): a message of the other end, an object with a string t: { t: 'chat', id, text,
 *   at }, { t: 'typing' }, { t: 'file', id, name, size }, { t: 'bye' }, and of media:
 *   'screen-request' (visitor), 'screen-off' (staff), 'voice-request', 'voice-accepted',
 *   'voice-declined', 'voice-end', 'screen-declined' (staff), 'voice-mute' { on }, 'point' { x, y, by } and 'mark' { id,
 *   kind, x, y, ttl_ms, by } (visitor; from the staff member who has the pointer only),
 *   'control' { by } (who points now; by null: nobody).
 * - send(obj) seals and sends one message once secure, and answers whether it went.
 * - close() says goodbye and closes. reopen(pair?) starts again, with the same pair or the
 *   provider's new one ({ uuid, secret, relay }), after 'no_peer': the relay keeps a waiting leg
 *   30 s and then drops it, which this end sees as 'no_peer' (waitMs, default 35 s, is the
 *   page's own limit). A pair is reopened only after its leg was dropped: a uuid still waiting at
 *   the relay would be joined to the leg that gave up. Closing ends the screen and voice.
 * Screen (§3.8): the visitor's startScreen(stream, { maxFps }) → Promise<boolean> (the page calls
 *   getDisplayMedia itself), stopScreen(), declineScreen(); the staff member's attachScreen(canvas),
 *   requestScreen(). handle.screen is 'on' or 'off'.
 * Voice (SRM34), nothing starts without the other side's click: requestVoice(mic?),
 *   acceptVoice(mic), declineVoice(), startVoice(mic) after 'voice-accepted' (or at once with
 *   the mic given to requestVoice), mute(on), endVoice(). handle.voice is 'off', 'asking',
 *   'asked', 'accepted' or 'on'. requestVoice and acceptVoice belong in the person's click.
 * Pointing (staff): point(x, y) (0–1, at most 30 a second, the last always sent), mark({ kind:
 *   'circle' | 'arrow', x, y, ttl_ms }), takePointer(). handle.pointerHeldBy names another
 *   staff member who has the pointer (point and mark answer false then), or is null.
 * media: the WebCodecs / WebAudio classes to use in place of the browser's (tests); group: the
 *   visitor's staff who share one pointer (HelpChannel.group(); one per page by default).
 * handle.peer: what the other end said it can do, { media, screen, voice, name }, once secure.
 */
export const HelpChannel = Object.freeze({
  open(options) {
    const handle = new HelpHandle({ ...(options || {}) });
    handle.leg = new HelpLeg(handle.o, handle);
    handle.leg.start();
    return handle;
  },

  /**
   * What this browser can do in a help session: { screen (share a screen: WebCodecs encoding
   * and getDisplayMedia; phones have none), view (watch a shared screen), voice (WebCodecs Opus,
   * WebAudio and a microphone) }. A page hides what is false.
   */
  supports(options) {
    return mediaSupport(options);
  },

  /** A pointer group of its own (a page with several visitors' requests open at once). */
  group() {
    return new HelpGroup();
  },
});
