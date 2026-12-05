// SuperRemote in a browser: a terminal on a device, through the SuperRemote server.
//
// The page gives the two WebSocket addresses (the rendezvous server's and the relay's, behind
// TLS), the server's public key, the device's ID and the grant the sign-in provider gave for it.
// Everything that says who and what goes under the key exchanges the core runs; the sockets
// carry sealed frames.

import init, { WebController } from './pkg/superremote_web_core.js';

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

/**
 * One terminal session.
 *
 * options: { rendezvous, relay, serverKey, deviceId, grant, name, rows, cols,
 *            onState(state, detail), onOutput(bytes), WebSocket }
 * States: 'connecting' → 'relay' → 'secured' → 'connected' → 'terminal' → 'closed' | 'failed'.
 */
export class TerminalSession {
  constructor(options) {
    this.o = options;
    this.WS = options.WebSocket || globalThis.WebSocket;
    this.terminalId = 1;
    this.over = false;
  }

  async start() {
    await load(this.o.wasm);
    const o = this.o;
    this.core = new WebController(o.serverKey, String(o.deviceId), o.grant || '', o.name || '');
    this._state('connecting');
    this.rendezvous = this._socket(o.rendezvous, (frame) => this.core.rendezvousIn(frame), true);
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
      switch (kind) {
        case 1: this.rendezvous.send(payload); break;
        case 2:
          this._state('relay');
          this.relay = this._socket(this.o.relay, (frame) => this.core.relayIn(frame), false);
          this.relay.onopen = () => this._state('secured');
          break;
        case 3: this.relay.send(payload); break;
        case 4: { const ws = this.rendezvous; ws.onclose = null; ws.onerror = null; ws.close(); break; }
        case 5:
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
        case 9: this._fail(text(payload)); break;
      }
    }
  }

  /** What the person typed, as bytes or text. */
  input(data) {
    if (this.over || !this.core) return;
    const bytes = typeof data === 'string' ? new TextEncoder().encode(data) : data;
    this._run(this.core.terminalInput(this.terminalId, bytes));
  }

  resize(rows, cols) {
    if (this.over || !this.core) return;
    this._run(this.core.resizeTerminal(this.terminalId, rows, cols));
  }

  close() {
    if (this.over) return;
    try { this.core && this.relay && this._run(this.core.closeTerminal(this.terminalId)); } catch (e) { /* closing */ }
    this._closed();
  }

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
  }
}
