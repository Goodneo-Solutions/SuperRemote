#!/usr/bin/env node
// Screen, voice and pointing on the help channel (DESIGN.md §3.8 phase 2) and voice in a desktop
// session (§3.7, SRM34), in Node without a browser:
//
//   node web/tests/help_media_test.mjs
//
// Node has no WebCodecs and no WebAudio: fake_media.js stands in for them, and fake_core.js for
// the core (no relay, no cryptography; its help channel keeps the real core's 64 KiB limit). What
// is checked is this page library's own part: the frame format, pieces and their order, key
// frames, the consent rules of voice, the pointer's rate and who may point, and what a visitor's
// page refuses. The channel's cryptography and the relay are help_channel_test.mjs's.

import { copyFile, mkdtemp, mkdir, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { fakeMedia } from './fake_media.js';

const here = dirname(fileURLToPath(import.meta.url));
const dir = await mkdtemp(join(tmpdir(), 'superremote-help-media-'));
await mkdir(join(dir, 'pkg'));
await copyFile(join(here, '..', 'superremote.js'), join(dir, 'superremote.js'));
await copyFile(join(here, 'fake_core.js'), join(dir, 'pkg', 'superremote_web_core.js'));
const lib = await import(pathToFileURL(join(dir, 'superremote.js')).href);
const core = await import(pathToFileURL(join(dir, 'pkg', 'superremote_web_core.js')).href);
const { HelpChannel, DesktopSession } = lib;

let failed = 0;
const check = (ok, what) => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}`);
  if (!ok) failed += 1;
};
const until = (test, ms, what) => new Promise((resolve, reject) => {
  const started = Date.now();
  const tick = () => {
    if (test()) resolve();
    else if (Date.now() - started > ms) reject(new Error(`timed out: ${what}`));
    else setTimeout(tick, 2);
  };
  tick();
});
const settle = (ms = 10) => new Promise((r) => setTimeout(r, ms));

const PAIR = { relay: 'wss://relay.invalid/ws/relay', serverKey: 'k', uuid: 'u', secret: 's' };

/** One end of a pair through `relay`, with what it saw. */
function end(relay, role, fake, extra = {}) {
  const seen = { states: [], events: [], messages: [], reason: null };
  const handle = HelpChannel.open({
    ...PAIR,
    role,
    WebSocket: relay.WebSocket,
    media: fake.media,
    onState: (state, detail) => {
      seen.events.push([state, detail]);
      if (['connecting', 'secure', 'closed'].includes(state)) seen.states.push(state);
      if (state === 'closed') seen.reason = detail.reason;
    },
    onMessage: (m) => seen.messages.push(m),
    ...extra,
  });
  return { h: handle, seen };
}

/** A staff member and a visitor, secure and past the caps. */
async function pair(fake, staffExtra = {}, visitorExtra = {}) {
  const relay = core.helpRelay();
  const staff = end(relay, 'staff', fake, staffExtra);
  const visitor = end(relay, 'visitor', fake, visitorExtra);
  await until(() => staff.h.peer && visitor.h.peer, 2000, 'both secure with caps');
  return { relay, staff, visitor };
}

const events = (side, name) => side.seen.events.filter(([n]) => n === name);
const messages = (side, t) => side.seen.messages.filter((m) => m.t === t);

try {
  // 1. What a browser can do.
  {
    const fake = fakeMedia();
    const all = HelpChannel.supports({ media: fake.media });
    check(all.screen && all.voice && all.view, 'supports(): a browser with WebCodecs, getDisplayMedia and getUserMedia can do all');
    const phone = HelpChannel.supports({ media: { ...fake.media, navigator: { mediaDevices: { getUserMedia() {} } } } });
    check(!phone.screen && phone.voice && phone.view, 'supports(): without getDisplayMedia (a phone) no screen sharing, voice still');
    const none = HelpChannel.supports({
      media: { VideoEncoder: undefined, VideoDecoder: undefined, AudioEncoder: undefined, AudioDecoder: undefined, navigator: {} },
    });
    check(!none.screen && !none.voice && !none.view, 'supports(): without WebCodecs nothing');
  }

  // 2. Caps: each end says what it takes; media frames wait for them.
  {
    const fake = fakeMedia();
    const { staff, visitor } = await pair(fake, { name: 'Anna' });
    check(staff.h.peer.media === true && visitor.h.peer.media === true, 'both ends said they take media frames');
    check(visitor.h.peer.name === 'Anna', 'the visitor knows the staff member\'s name');
    check(!messages(staff, 'caps').length && !messages(visitor, 'caps').length, 'caps are the channel\'s own, not the page\'s');
    check(staff.seen.states.join() === 'secure' && staff.h.state === 'secure', 'the channel\'s state is as in phase 1 (secure), media do not change it');
    staff.h.close();
  }

  // 3. The shared screen: request, start, pieces, key frames, rate, stop.
  {
    const fake = fakeMedia();
    const { staff, visitor, relay } = await pair(fake);
    check(visitor.h.attachScreen({}) === false && (await staff.h.startScreen(fake.screenStream())) === false,
      'only the visitor shares and only staff watch');
    check(staff.h.requestScreen(), 'staff asks for the screen');
    await until(() => messages(visitor, 'screen-request').length === 1, 1000, 'screen-request arrives');
    check(true, 'the visitor\'s page is told {t:"screen-request"}');

    check(visitor.h.declineScreen() && staff.h.declineScreen() === false, 'the visitor may decline; staff have nothing to decline');
    await until(() => messages(staff, 'screen-declined').length === 1, 1000, 'screen-declined arrives');
    check(true, 'staff told {t:"screen-declined"}');
    const stream = fake.screenStream();
    fake.setClock(0);
    check(await visitor.h.startScreen(stream, { maxFps: 10 }), 'startScreen resolves true');
    check(visitor.h.screen === 'on' && events(visitor, 'screen-on').length === 1, 'the visitor\'s page is told screen-on');
    const canvas = { width: 0, height: 0, draws: 0, getContext() { return { drawImage: () => { canvas.draws += 1; } }; } };
    staff.h.attachScreen(canvas);

    // Pictures every 50 ms at 10 a second: every other one is encoded.
    const big = 150000; // three pieces of at most 64 KiB
    for (let i = 0; i < 6; i += 1) {
      fake.setClock(i * 50);
      stream.track.push(new fake.VideoFrame({ width: 1280, height: 720, timestamp: i * 50000, size: i === 0 ? big : 2000, seed: i }));
      await settle(2);
    }
    await until(() => fake.log.decodedVideo.length === 3, 2000, 'three pictures decoded');
    check(fake.log.videoConfigs[0].codec === 'vp09.00.10.08', 'the encoder is VP9 when the browser has it');
    check(fake.log.videoConfigs[0].width === 1280 && fake.log.videoConfigs[0].latencyMode === 'realtime', 'configured at the picture\'s size, real time');
    check(fake.log.encoded.length === 3, `10 a second: 3 of 6 pictures 50 ms apart encoded (${fake.log.encoded.length})`);
    check(fake.log.encoded[0].key && !fake.log.encoded[1].key, 'the first picture is a key frame, the next not');
    const first = fake.log.decodedVideo[0];
    const expected = new Uint8Array(big);
    for (let i = 0; i < big; i += 1) expected[i] = (i * 7) & 0xff;
    check(first.type === 'key' && first.data.length === big && first.data.every((b, i) => b === expected[i]),
      'a picture of 150000 bytes arrives whole, in order, as a key frame');
    check(core.WebHelpChannel.largest <= 64 * 1024, `no frame over 64 KiB (largest ${core.WebHelpChannel.largest})`);
    const videoFrames = relay.sockets[1].sent.filter((f) => f[0] === 0xbb && f[1] === 1);
    check(videoFrames.length === 5, `the big picture went in 3 frames, the others in 1 each (${videoFrames.length})`);
    const head = videoFrames[0].subarray(1);
    const v = new DataView(head.buffer, head.byteOffset);
    check(head[1] === 1 && head[2] === 1 && v.getUint16(8) === 0 && v.getUint16(10) === 3 && v.getUint16(16) === 1280 && v.getUint16(18) === 720,
      'video frame head: key, VP9, piece 0 of 3, 1280×720');
    check(fake.log.decoderConfigs[0].codec === 'vp09.00.10.08', 'the staff side decodes VP9');
    check(events(staff, 'screen-on').length === 1 && events(staff, 'screen-on')[0][1].width === 1280, 'staff told screen-on with the size');
    await until(() => canvas.draws === 3, 1000, 'drawn');
    check(canvas.width === 640 && canvas.height === 360, 'the canvas takes the decoded picture\'s size');

    // A key frame every 5 s.
    fake.setClock(5100);
    stream.track.push(new fake.VideoFrame({ width: 1280, height: 720, size: 1000, seed: 9 }));
    await until(() => fake.log.encoded.length === 4, 1000, 'encoded after 5 s');
    check(fake.log.encoded[3].key, 'a key frame again after 5 s');

    // A key frame on request: a staff member who attaches later asks for one.
    fake.setClock(5300);
    stream.track.push(new fake.VideoFrame({ width: 1280, height: 720, size: 1000, seed: 10 }));
    await until(() => fake.log.encoded.length === 5, 1000, 'a delta');
    check(!fake.log.encoded[4].key, 'a delta in between');
    staff.h.attachScreen(canvas);
    await settle(5);
    fake.setClock(5400);
    stream.track.push(new fake.VideoFrame({ width: 1280, height: 720, size: 1000, seed: 11 }));
    await until(() => fake.log.encoded.length === 6, 1000, 'after the request');
    check(fake.log.encoded[5].key, 'after a key-request the next picture is a key frame');
    check(!messages(visitor, 'key-request').length, 'key-request is the channel\'s own');

    // A new size: the encoder is set again and a key frame follows.
    fake.setClock(5500);
    stream.track.push(new fake.VideoFrame({ width: 800, height: 600, size: 1000, seed: 12 }));
    await until(() => fake.log.encoded.length === 7, 1000, 'resized');
    check(fake.log.videoConfigs.at(-1).width === 800 && fake.log.encoded[6].key, 'a new size: configured again, key frame');

    // A full socket: pictures are skipped and the next one sent is whole.
    relay.sockets[1].bufferedAmount = 4 * 1024 * 1024;
    fake.setClock(5600);
    stream.track.push(new fake.VideoFrame({ width: 800, height: 600, size: 1000, seed: 13 }));
    await settle(5);
    check(fake.log.encoded.length === 7, 'nothing encoded while the socket is full');
    relay.sockets[1].bufferedAmount = 0;
    fake.setClock(5700);
    stream.track.push(new fake.VideoFrame({ width: 800, height: 600, size: 1000, seed: 14 }));
    await until(() => fake.log.encoded.length === 8, 1000, 'after the backlog');
    check(fake.log.encoded[7].key, 'after skipped pictures a key frame');

    check(visitor.h.stopScreen(), 'stopScreen');
    await until(() => events(staff, 'screen-off').length === 1, 1000, 'screen-off at staff');
    check(staff.h.screen === 'off' && events(visitor, 'screen-off').length === 1, 'both told screen-off');

    // The browser's own "Stop sharing" ends the track: sharing stops by itself.
    const again = fake.screenStream();
    await visitor.h.startScreen(again);
    again.track.fire('ended');
    await until(() => events(staff, 'screen-off').length === 1 && events(visitor, 'screen-off').length === 2, 1000, 'ended');
    check(visitor.h.screen === 'off', 'a track the browser ended stops the sharing');
    staff.h.close();
  }

  // 4. VP8 when the browser has no VP9.
  {
    const fake = fakeMedia({ vp9: false });
    const { staff, visitor } = await pair(fake);
    const stream = fake.screenStream();
    await visitor.h.startScreen(stream);
    staff.h.attachScreen({ getContext: () => ({ drawImage() {} }) });
    stream.track.push(new fake.VideoFrame({ size: 500 }));
    await until(() => fake.log.decodedVideo.length === 1, 1000, 'decoded');
    check(fake.log.videoConfigs[0].codec === 'vp8' && fake.log.decoderConfigs[0].codec === 'vp8', 'VP8 both ends when VP9 is missing');
    staff.h.close();
  }

  // 5. Pointing: at most 30 a second, the last always sent; marks; no input to a visitor.
  {
    const fake = fakeMedia();
    fake.media.now = () => performance.now();
    const { staff, visitor } = await pair(fake, { name: 'Anna' });
    check(visitor.h.point(0.5, 0.5) === false, 'a visitor does not point');
    const started = performance.now();
    let calls = 0;
    while (performance.now() - started < 1000) {
      staff.h.point(calls / 1000, 0.25);
      calls += 1;
      await settle(2);
    }
    staff.h.point(0.9, 0.9);
    await settle(60);
    const points = messages(visitor, 'point');
    check(calls > 150 && points.length <= 32 && points.length >= 20, `${calls} calls in a second → ${points.length} points`);
    check(points.at(-1).x === 0.9 && points.at(-1).y === 0.9, 'the last position always arrives');
    check(points[0].by === 'Anna', 'a point names who points');
    staff.h.point(7, -3);
    await settle(60);
    check(messages(visitor, 'point').at(-1).x === 1 && messages(visitor, 'point').at(-1).y === 0, 'positions are held to 0–1');
    check(staff.h.mark({ kind: 'circle', x: 0.3, y: 0.4, ttl_ms: 2000 }), 'a circle mark');
    check(staff.h.mark({ kind: 'square', x: 0.3, y: 0.4 }) === false, 'an unknown mark is not sent');
    check(staff.h.mark({ kind: 'arrow', x: 0.1, y: 0.1, ttl_ms: 999999 }), 'an arrow mark');
    await until(() => messages(visitor, 'mark').length === 2, 1000, 'marks');
    const [circle, arrow] = messages(visitor, 'mark');
    check(circle.kind === 'circle' && circle.x === 0.3 && circle.ttl_ms === 2000, 'the visitor gets the circle as sent');
    check(arrow.ttl_ms === 10000, 'a mark lasts at most 10 s');
    for (const t of ['mouse', 'key', 'input', 'click', 'wheel']) staff.h.send({ t, x: 1, y: 1, key: 'a' });
    staff.h.send({ t: 'chat', id: 'c', text: 'after', at: 1 });
    await until(() => messages(visitor, 'chat').length === 1, 1000, 'chat after the input');
    check(['mouse', 'key', 'input', 'click', 'wheel'].every((t) => !messages(visitor, t).length), 'input events never reach a visitor\'s page');
    // A forged point from the visitor's side is not taken by staff.
    visitor.h.send({ t: 'point', x: 0.5, y: 0.5 });
    visitor.h.send({ t: 'screen-request' });
    await settle(10);
    check(!messages(staff, 'point').length && !messages(staff, 'screen-request').length, 'staff take no point or screen request from a visitor');
    staff.h.close();
  }

  // 6. Several staff: one pointer, passed with {t:"control"}.
  {
    const fake = fakeMedia();
    const group = HelpChannel.group();
    const a = await pair(fake, { name: 'Anna' }, { group });
    const b = await pair(fake, { name: 'Ben' }, { group });
    a.staff.h.point(0.1, 0.1);
    await until(() => messages(b.staff, 'control').length === 1, 1000, 'Ben told');
    check(messages(b.staff, 'control')[0].by === 'Anna' && b.staff.h.pointerHeldBy === 'Anna', 'the first to point has it; the others are told who');
    check(b.staff.h.point(0.2, 0.2) === false, 'another staff member\'s point is not sent while someone points');
    // Even if sent, the visitor takes no point from a staff member without the pointer.
    b.staff.h.pointerHeldBy = null;
    b.staff.h.point(0.2, 0.2);
    await settle(10);
    check(messages(b.visitor, 'point').length === 0 && messages(a.visitor, 'point').length === 1, 'the visitor drops a point of the one without the pointer');
    check(b.staff.h.takePointer(), 'Ben takes the pointer');
    await until(() => messages(a.staff, 'control').length === 1, 1000, 'Anna told');
    check(messages(a.staff, 'control')[0].by === 'Ben' && a.staff.h.point(0.3, 0.3) === false, 'Anna is told Ben points and cannot point');
    check(messages(b.visitor, 'control').at(-1).by === 'Ben', 'the visitor\'s page names who points');
    b.staff.h.point(0.4, 0.4);
    await until(() => messages(b.visitor, 'point').length === 1, 1000, 'Ben\'s point');
    check(messages(b.visitor, 'point')[0].by === 'Ben', 'Ben\'s point reaches the visitor');
    b.staff.h.close();
    await until(() => messages(a.staff, 'control').length === 2, 1000, 'Anna told the pointer is free');
    check(messages(a.staff, 'control')[1].by === null && a.staff.h.point(0.5, 0.5), 'when Ben leaves the pointer is free again');
    a.staff.h.close();
  }

  // 7. Voice: nothing starts without the other side's click.
  {
    const fake = fakeMedia();
    const { staff, visitor } = await pair(fake);
    const mic = fake.micStream();
    check(visitor.h.acceptVoice(mic) === false && staff.h.startVoice(mic) === false, 'no accept and no start without a request');
    check(staff.h.requestVoice(), 'staff asks for voice');
    check(staff.h.requestVoice() === false, 'one request at a time');
    await until(() => messages(visitor, 'voice-request').length === 1, 1000, 'voice-request');
    check(visitor.h.voice === 'asked', 'the visitor is asked');
    // Sound sent anyway (a page that skips the rules) is not played before the accept.
    const forged = new Uint8Array(13);
    forged[0] = 2;
    staff.h.leg.sendBytes(forged);
    await settle(10);
    check(fake.log.decodedAudio.length === 0, 'sound before the accept is not played');
    check(staff.h.startVoice(mic) === false, 'the asking side cannot start before the accept');
    // A forged accept to a side that never asked does nothing.
    staff.h.send({ t: 'voice-accepted' });
    await settle(10);
    check(visitor.h.voice === 'asked' && !messages(visitor, 'voice-accepted').length, 'an accept nobody asked for is dropped');

    const visitorMic = fake.micStream();
    check(visitor.h.acceptVoice(visitorMic), 'the visitor accepts with the microphone');
    check(events(visitor, 'voice-on').length === 1, 'voice-on at the visitor');
    await until(() => messages(staff, 'voice-accepted').length === 1, 1000, 'voice-accepted');
    check(staff.h.voice === 'accepted', 'staff told voice-accepted');
    check(staff.h.startVoice(mic), 'staff starts its microphone');
    check(events(staff, 'voice-on').length === 1, 'voice-on at staff');

    visitorMic.speak(3);
    mic.speak(2);
    await until(() => fake.log.decodedAudio.length === 5, 1000, 'sound both ways');
    const cfg = fake.log.audioConfigs[0];
    check(cfg.codec === 'opus' && cfg.numberOfChannels === 1 && cfg.sampleRate === 48000 && cfg.opus.frameDuration === 20000,
      'Opus, mono, 48 kHz, 20 ms packets');
    check(fake.log.audioDecoderConfigs[0].codec === 'opus', 'the other side decodes Opus');
    await settle(5);
    check(fake.log.started.length === 5, `every packet played (${fake.log.started.length})`);
    const ctx = staff.h.voiceLink.ctx;
    const starts = fake.log.started.filter((s) => s.ctx === ctx).map((s) => s.at);
    check(starts.length === 3 && Math.abs(starts[0] - (ctx.currentTime + 0.06)) < 1e-9 && Math.abs(starts[1] - starts[0] - 0.02) < 1e-9,
      'played behind a 60 ms buffer, one packet after the other');

    check(visitor.h.mute(true), 'mute');
    await until(() => messages(staff, 'voice-mute').length === 1, 1000, 'mute told');
    check(messages(staff, 'voice-mute')[0].on === true, 'the other side is told of the mute');
    const before = fake.log.decodedAudio.length;
    visitorMic.speak(3);
    await settle(10);
    check(fake.log.decodedAudio.length === before, 'nothing is sent while muted');
    visitor.h.mute(false);
    visitorMic.speak(1);
    await until(() => fake.log.decodedAudio.length === before + 1, 1000, 'after unmute');
    check(true, 'sound again after unmute');

    check(staff.h.endVoice(), 'staff ends voice');
    await until(() => messages(visitor, 'voice-end').length === 1, 1000, 'voice-end');
    check(events(visitor, 'voice-off')[0][1].reason === 'peer_ended' && events(staff, 'voice-off')[0][1].reason === 'ended',
      'both told voice-off');
    const after = fake.log.decodedAudio.length;
    staff.h.leg.sendBytes(forged);
    await settle(10);
    check(fake.log.decodedAudio.length === after, 'no sound after the end');

    // Declined.
    visitor.h.requestVoice();
    await until(() => staff.h.voice === 'asked', 1000, 'asked');
    check(staff.h.declineVoice(), 'staff declines');
    await until(() => messages(visitor, 'voice-declined').length === 1, 1000, 'declined');
    check(visitor.h.voice === 'off' && events(visitor, 'voice-off').at(-1)[1].reason === 'declined', 'the asking side told declined');

    // Both ask at once: both have said yes; the microphone given to requestVoice starts.
    const m1 = fake.micStream();
    const m2 = fake.micStream();
    staff.h.requestVoice(m1);
    visitor.h.requestVoice(m2);
    await until(() => staff.h.voice === 'on' && visitor.h.voice === 'on', 1000, 'both on');
    check(messages(staff, 'voice-accepted').length === 2 && messages(visitor, 'voice-accepted').length === 1, 'crossing requests count as accepted');
    staff.h.close();
    await until(() => events(visitor, 'voice-off').length === 3, 1000, 'closed');
    check(events(staff, 'voice-off').at(-1)[1].reason === 'closed', 'closing the channel ends voice');
  }

  // 8. Media frames wait for the other end's caps; an unknown frame kind is a protocol error.
  {
    const fake = fakeMedia();
    const { staff, visitor } = await pair(fake);
    visitor.h.peer = null; // as if the staff page were a build without media
    const stream = fake.screenStream();
    await visitor.h.startScreen(stream);
    stream.track.push(new fake.VideoFrame({ size: 100 }));
    await settle(10);
    check(fake.log.encoded.length === 0, 'no picture to an end that did not say it takes them');
    staff.h.leg.sendBytes(Uint8Array.of(9, 9, 9));
    await until(() => visitor.seen.reason, 1000, 'closed');
    check(visitor.seen.reason === 'protocol', `an unknown media kind closes with protocol (${visitor.seen.reason})`);
  }

  // 9. Voice in a desktop session (SRM34), against the fake core's voice.
  {
    const fake = fakeMedia();
    globalThis.VideoDecoder = class { static async isConfigSupported() { return { supported: true }; } };
    globalThis.EncodedVideoChunk = class {};
    globalThis.window = globalThis.window || { addEventListener() {}, removeEventListener() {} };
    const seen = [];
    const canvas = { style: {}, addEventListener() {}, removeEventListener() {}, ownerDocument: { defaultView: globalThis.window } };
    const session = new DesktopSession({
      rendezvous: 'wss://r.invalid', relay: 'wss://relay.invalid', serverKey: 'k', deviceId: '1', grant: 'g',
      canvas, viewOnly: true, WebSocket: core.FakeSocket, media: fake.media,
      onState: (s, d) => seen.push([s, d]),
    });
    await session.start();
    await until(() => session.live, 1000, 'connected');
    const c = core.made.at(-1);
    const device = core.FakeSocket.all.at(-1);
    const act = (kind, payload = []) => device.arrive(Uint8Array.of(0xf0, kind, ...payload));
    const mic = fake.micStream();
    check(session.acceptVoice(mic) === false, 'no accept without the device\'s request');
    check(session.requestVoice(mic), 'requestVoice');
    check(c.calls.some(([n]) => n === 'requestVoice') && session.voice === 'asking', 'the core is asked to send the request');
    check(session.requestVoice(mic) === false, 'one request at a time');
    act(31);
    check(session.voice === 'on' && seen.some(([s]) => s === 'voice-on'), 'voice-on when the device accepts');
    check(session.state === 'connected', 'state is left as it was');
    const fmt = c.calls.find(([n]) => n === 'audioFormat');
    check(fmt && fmt[1] === 48000 && fmt[2] === 1, 'the page\'s sound format is sent first: 48 kHz mono');
    mic.speak(2);
    await until(() => c.calls.filter(([n]) => n === 'audioFrame').length === 2, 1000, 'frames');
    check(true, 'the microphone\'s Opus packets go to the core');
    // The device's sound: its format, then packets.
    act(33, [0xc0, 0x5d, 0, 0, 2, 0, 0, 0]); // 24000 Hz, 2 channels
    act(34, [1, 2, 3]);
    await until(() => fake.log.decodedAudio.length === 1, 1000, 'device sound');
    const dcfg = fake.log.audioDecoderConfigs.at(-1);
    check(dcfg.sampleRate === 24000 && dcfg.numberOfChannels === 2, 'the device\'s sound decoded in its own format');
    session.endVoice();
    check(c.calls.some(([n]) => n === 'endVoice') && session.voice === 'off', 'endVoice tells the core');
    check(seen.filter(([s]) => s === 'voice-off').length === 1, 'voice-off once');
    act(34, [4, 5]);
    await settle(5);
    check(fake.log.decodedAudio.length === 1, 'no sound after the end');
    // The device asks.
    act(30);
    check(session.voice === 'asked' && seen.some(([s]) => s === 'voice-request'), 'voice-request when the device asks');
    check(session.acceptVoice(fake.micStream()), 'acceptVoice');
    const answer = c.calls.filter(([n]) => n === 'answerVoice').at(-1);
    check(answer[1] === true && session.voice === 'on', 'the core answers yes and voice is on');
    act(32, [...new TextEncoder().encode('ended')]);
    check(session.voice === 'off' && seen.filter(([s]) => s === 'voice-off').at(-1)[1].reason === 'ended', 'the device ends it');
    act(30);
    check(session.declineVoice() && c.calls.filter(([n]) => n === 'answerVoice').at(-1)[1] === false, 'declineVoice answers no');
    check(seen.filter(([s]) => s === 'voice-off').at(-1)[1].reason === 'declined', 'declined');
    session.close();
  }
} catch (e) {
  console.log(`FAIL ${e.stack || e.message}`);
  failed += 1;
} finally {
  await rm(dir, { recursive: true, force: true });
}
console.log(failed ? `${failed} failed` : 'all passed');
process.exit(failed ? 1 : 0);
