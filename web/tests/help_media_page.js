// The page side of help_media_chrome_test.mjs: a help pair on the fake core's relay, with the
// browser's own WebCodecs and WebAudio. The "screen" is a canvas's stream and the "microphones"
// are oscillators, so nothing asks the person; each step runs as from a person's click.

import { HelpChannel, DesktopSession } from '/superremote.js';
import { helpRelay, made, FakeSocket } from '/pkg/superremote_web_core.js';

const check = (ok, what) => { if (!ok) throw new Error(what); };
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
async function until(test, what, ms = 8000) {
  const end = Date.now() + ms;
  while (Date.now() < end) { if (test()) return; await sleep(20); }
  throw new Error(`Waited in vain: ${what}`);
}

const report = {};
window.report = report;

function open(relay, role, extra = {}) {
  const one = { events: [], messages: [] };
  one.h = HelpChannel.open({
    relay: 'wss://relay.invalid', serverKey: 'k', uuid: 'u', secret: 's', role, WebSocket: relay.WebSocket,
    onState: (s, d) => one.events.push([s, d]), onMessage: (m) => one.messages.push(m), ...extra,
  });
  return one;
}

async function pair(extra = {}) {
  const relay = helpRelay();
  const staff = open(relay, 'staff', { name: 'Anna' });
  const visitor = open(relay, 'visitor', { group: HelpChannel.group(), ...extra });
  await until(() => staff.h.peer && visitor.h.peer, 'secure');
  return { staff, visitor };
}

/** A microphone that plays a tone. */
function tone(hz) {
  const ctx = new AudioContext();
  const osc = ctx.createOscillator();
  osc.frequency.value = hz;
  const out = ctx.createMediaStreamDestination();
  osc.connect(out);
  osc.start();
  return { stream: out.stream, ctx };
}

let shared;

window.steps = [
  async function saysWhatTheBrowserCan() {
    const can = HelpChannel.supports();
    report.supports = can;
    check(can.view && can.voice, 'Chrome watches a screen and speaks');
    check(DesktopSession.voiceSupported === can.voice, 'DesktopSession.voiceSupported agrees');
  },

  async function sharesACanvasAsTheScreen() {
    const { staff, visitor } = await pair();
    const source = document.createElement('canvas');
    source.width = 640; source.height = 360;
    const paint = source.getContext('2d');
    let hue = 0;
    const timer = setInterval(() => {
      hue = (hue + 7) % 360;
      paint.fillStyle = `hsl(${hue} 80% 50%)`;
      paint.fillRect(0, 0, 640, 360);
      paint.fillStyle = '#fff';
      paint.fillRect((hue * 2) % 600, 100, 40, 40);
    }, 30);
    const stream = source.captureStream(30);
    const shown = document.createElement('canvas');
    document.body.appendChild(shown);
    staff.h.attachScreen(shown);
    check(await visitor.h.startScreen(stream, { maxFps: 10 }), 'startScreen with the browser\'s encoder');
    await until(() => staff.h.screen === 'on' && shown.width === 640, 'the staff canvas shows the picture');
    const data = shown.getContext('2d').getImageData(0, 0, 640, 360).data;
    let lit = 0;
    for (let i = 0; i < data.length; i += 4 * 97) if (data[i] + data[i + 1] + data[i + 2] > 60) lit += 1;
    check(lit > 10, 'the decoded picture is not black');
    const started = performance.now();
    const before = visitor.h.sender.sentPictures;
    await sleep(2000);
    const rate = ((visitor.h.sender.sentPictures - before) * 1000) / (performance.now() - started);
    report.screen = { codec: visitor.h.sender.codec.name, size: `${shown.width}x${shown.height}`, fps: Math.round(rate * 10) / 10 };
    check(rate <= 11, `at most 10 pictures a second (${rate})`);
    visitor.h.stopScreen();
    await until(() => staff.h.screen === 'off', 'screen-off');
    clearInterval(timer);
    stream.getTracks().forEach((t) => t.stop());
    shared = { staff, visitor };
  },

  async function speaksBothWays() {
    const { staff, visitor } = shared;
    const a = tone(440);
    const b = tone(660);
    check(staff.h.requestVoice(a.stream), 'staff asks with its microphone');
    await until(() => visitor.h.voice === 'asked', 'the visitor is asked');
    check(visitor.h.acceptVoice(b.stream), 'the visitor accepts');
    await until(() => staff.h.voice === 'on', 'voice on at staff');
    await until(() => staff.h.voiceLink && staff.h.voiceLink.played > 20 && visitor.h.voiceLink.played > 20,
      'Opus packets played both ways');
    report.voice = {
      staffSent: staff.h.voiceLink.sent, visitorSent: visitor.h.voiceLink.sent,
      staffPlayed: staff.h.voiceLink.played, visitorPlayed: visitor.h.voiceLink.played,
      path: staff.h.voiceLink.tapped ? 'context' : 'track processor',
    };
    staff.h.endVoice();
    await until(() => visitor.h.voice === 'off', 'voice off');
    a.ctx.close(); b.ctx.close();
    staff.h.close();
  },

  async function aDesktopSessionSendsAndPlaysOpus() {
    const canvas = document.createElement('canvas');
    document.body.appendChild(canvas);
    const seen = [];
    const session = new DesktopSession({
      rendezvous: 'wss://nowhere.invalid/id', relay: 'wss://nowhere.invalid/relay', serverKey: 'key',
      deviceId: '1', grant: 'grant', canvas, decoding: 4, viewOnly: true, WebSocket: FakeSocket,
      onState: (s, d) => seen.push(s),
    });
    await session.start();
    await until(() => session.live, 'connected');
    const core = made[made.length - 1];
    const device = FakeSocket.all[FakeSocket.all.length - 1];
    const mic = tone(500);
    check(session.requestVoice(mic.stream), 'requestVoice');
    device.arrive(Uint8Array.of(0xf0, 31));
    await until(() => core.calls.filter(([n]) => n === 'audioFrame').length > 10, 'the page\'s Opus packets reach the core');
    // The device's sound: Opus packets made by the browser's encoder, 48 kHz mono.
    const packets = core.calls.filter(([n]) => n === 'audioFrame').map(([, d]) => d);
    device.arrive(Uint8Array.of(0xf0, 33, 0x80, 0xbb, 0, 0, 1, 0, 0, 0));
    for (const p of packets.slice(0, 10)) device.arrive(Uint8Array.of(0xf0, 34, ...p));
    await until(() => session.voiceLink && session.voiceLink.played >= 8, 'the device\'s sound played');
    report.desktop = { sent: packets.length, played: session.voiceLink.played };
    session.endVoice();
    check(seen.includes('voice-on') && seen.includes('voice-off'), 'voice-on and voice-off told');
    session.close();
    mic.ctx.close();
  },
];
