#!/usr/bin/env node
// The help channel end to end (DESIGN.md §3.8): two HelpChannels, a staff member and a visitor,
// meet through a real relay (hbbr, with a provider set, so it makes its own key exchange first)
// and talk; a wrong pair secret closes both; a leg whose other end never comes says no_peer.
//
//   (cd server && cargo build --bin hbbr) && web/build.sh && node web/tests/help_channel_test.mjs
//
// Needs Node 22 or newer (its WebSocket) and the built core in web/dist. HBBR names another relay
// binary than server/target/debug/hbbr.

import { spawn } from 'node:child_process';
import { mkdtemp, readFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { randomBytes } from 'node:crypto';
import { fakeMedia } from './fake_media.js';

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, '..', '..');
const hbbr = process.env.HBBR || join(root, 'server', 'target', 'debug', 'hbbr');
const dist = join(here, '..', 'dist');

const { load, HelpChannel } = await import(pathToFileURL(join(dist, 'superremote.js')).href);
await load(await readFile(join(dist, 'pkg', 'superremote_web_core_bg.wasm')));

const dir = await mkdtemp(join(tmpdir(), 'superremote-help-test-'));
const port = 30000 + Math.floor(Math.random() * 20000);
// Any provider key makes the relay run its key exchange; the relay does not read it otherwise.
const relay = spawn(hbbr, ['-k', '_', '-p', String(port)], {
  cwd: dir,
  env: { ...process.env, SUPERREMOTE_PROVIDER_KEY: randomBytes(1952).toString('base64'), RUST_LOG: 'info' },
  stdio: ['ignore', 'pipe', 'pipe'],
});
let log = '';
relay.stdout.on('data', (d) => { log += d; });
relay.stderr.on('data', (d) => { log += d; });

let failed = 0;
const check = (ok, what) => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}`);
  if (!ok) failed++;
};

const until = (test, ms, what) => new Promise((resolve, reject) => {
  const started = Date.now();
  const tick = () => {
    if (test()) resolve();
    else if (Date.now() - started > ms) reject(new Error(`timed out: ${what}`));
    else setTimeout(tick, 20);
  };
  tick();
});

const b64url = (bytes) => Buffer.from(bytes).toString('base64url');

function end(role, pair, overrides = {}) {
  const seen = { states: [], messages: [], reason: null };
  const channel = HelpChannel.open({
    relay: `ws://127.0.0.1:${port + 2}`,
    serverKey: pair.serverKey,
    uuid: pair.uuid,
    secret: pair.secret,
    role,
    onState: (state, detail) => { seen.states.push(state); if (state === 'closed') seen.reason = detail.reason; },
    onMessage: (m) => seen.messages.push(m),
    ...overrides,
  });
  return { channel, seen };
}

try {
  await until(() => /Listening on websocket/.test(log), 15000, 'the relay listens');
  const serverKey = (await readFile(join(dir, 'id_ed25519.pub'), 'utf8')).trim();
  const pair = () => ({ serverKey, uuid: randomBytes(16).toString('hex'), secret: b64url(randomBytes(32)) });

  // 1. Staff first, the visitor a moment later (the relay holds the staff member's hello).
  {
    const p = pair();
    const staff = end('staff', p);
    await new Promise((r) => setTimeout(r, 500));
    const visitor = end('visitor', p);
    await until(() => staff.seen.states.includes('secure') && visitor.seen.states.includes('secure'), 10000, 'both secure');
    check(true, 'staff and visitor reach secure through the relay');
    check(staff.channel.send({ t: 'chat', id: 'm1', text: 'How can I help?', at: 1 }), 'staff sends a chat line');
    check(visitor.channel.send({ t: 'typing' }), 'the visitor sends typing');
    check(visitor.channel.send({ t: 'chat', id: 'm2', text: 'Mon écran 🙂', at: 2 }), 'the visitor sends a chat line');
    check(visitor.channel.send({ t: 'file', id: 'f1', name: 'a.png', size: 1234 }), 'the visitor sends a file notice');
    await until(() => visitor.seen.messages.length === 1 && staff.seen.messages.length === 3, 5000, 'messages arrive');
    check(visitor.seen.messages[0].text === 'How can I help?', 'the visitor reads the staff member\'s line');
    check(staff.seen.messages.map((m) => m.t).join() === 'typing,chat,file', 'staff reads typing, chat, file in order');
    check(staff.seen.messages[1].text === 'Mon écran 🙂', 'text other than ASCII arrives as sent');
    // 35 s with no messages: the relay drops a pair silent for 30 s, so only the heartbeat
    // keeps it.
    await new Promise((r) => setTimeout(r, 35000));
    check(!staff.seen.reason && !visitor.seen.reason, 'the pair is still open after 35 s without messages');
    check(staff.channel.send({ t: 'chat', id: 'm3', text: 'still here', at: 3 }), 'staff sends after the quiet');
    await until(() => visitor.seen.messages.length === 2, 5000, 'the line after the quiet arrives');
    check(visitor.seen.messages[1].text === 'still here', 'the line after the quiet reads right');
    visitor.channel.close();
    await until(() => staff.seen.reason && visitor.seen.reason, 5000, 'both closed');
    check(visitor.seen.reason === 'closed', `the visitor closed (${visitor.seen.reason})`);
    check(staff.seen.reason === 'bye', `staff was told goodbye (${staff.seen.reason})`);
    check(staff.seen.messages.at(-1)?.t === 'bye', 'staff got the bye message');
  }

  // 2. The visitor first, staff a moment later.
  {
    const p = pair();
    const visitor = end('visitor', p);
    await new Promise((r) => setTimeout(r, 500));
    const staff = end('staff', p);
    await until(() => staff.seen.states.includes('secure') && visitor.seen.states.includes('secure'), 10000, 'both secure');
    check(true, 'visitor first: both reach secure');
    staff.channel.close();
    await until(() => visitor.seen.reason, 5000, 'visitor closed');
    check(visitor.seen.reason === 'bye', `the visitor was told goodbye (${visitor.seen.reason})`);
  }

  // 3. A wrong secret on one end: both close with auth_failed, neither is ever secure.
  {
    const p = pair();
    const staff = end('staff', p);
    const visitor = end('visitor', { ...p, secret: b64url(randomBytes(32)) });
    await until(() => staff.seen.reason && visitor.seen.reason, 10000, 'both closed');
    check(staff.seen.reason === 'auth_failed' || staff.seen.reason === 'peer_left',
      `staff closes on a wrong secret (${staff.seen.reason})`);
    check(visitor.seen.reason === 'auth_failed' || visitor.seen.reason === 'peer_left',
      `the visitor closes on a wrong secret (${visitor.seen.reason})`);
    check(!staff.seen.states.includes('secure') && !visitor.seen.states.includes('secure'), 'neither was secure');
    check([staff.seen.reason, visitor.seen.reason].includes('auth_failed'), 'at least the first to check says auth_failed');
  }

  // 4. A wrong server key: the relay's exchange does not verify.
  {
    const p = { ...pair(), serverKey: Buffer.alloc(32, 9).toString('base64') };
    const staff = end('staff', p);
    await until(() => staff.seen.reason, 10000, 'closed');
    check(staff.seen.reason === 'relay_failed', `a forged relay is refused (${staff.seen.reason})`);
  }

  // 5. Nobody comes: the relay drops the waiting leg after 30 s, which says no_peer; reopen()
  //    with the same pair then meets the other end.
  {
    const p = pair();
    const staff = end('staff', p);
    const started = Date.now();
    await until(() => staff.seen.reason, 40000, 'closed');
    check(staff.seen.reason === 'no_peer', `a leg alone says no_peer (${staff.seen.reason}, ${Math.round((Date.now() - started) / 1000)} s)`);
    staff.channel.reopen();
    const visitor = end('visitor', p);
    await until(() => staff.seen.states.at(-1) === 'secure' && visitor.seen.states.includes('secure'), 10000, 'reopened secure');
    check(true, 'reopen() with the same pair reaches secure');
    staff.channel.close();
  }

  // 7. Phase 2 through the real core and relay: a picture of 200000 bytes in pieces and voice,
  //    WebCodecs stood in for by fake_media.js (Node has none).
  {
    const fake = fakeMedia();
    const p = pair();
    const staff = end('staff', p, { media: fake.media, name: 'Anna' });
    const visitor = end('visitor', p, { media: fake.media, group: HelpChannel.group() });
    await until(() => staff.channel.peer && visitor.channel.peer, 10000, 'secure with caps');
    const stream = fake.screenStream();
    check(await visitor.channel.startScreen(stream), 'the visitor shares a screen');
    staff.channel.attachScreen({ getContext: () => ({ drawImage() {} }) });
    stream.track.push(new fake.VideoFrame({ width: 1920, height: 1080, size: 200000, seed: 3 }));
    await until(() => fake.log.decodedVideo.length === 1, 10000, 'the picture decoded');
    const got = fake.log.decodedVideo[0].data;
    check(got.length === 200000 && got.every((b, i) => b === ((i * 7 + 3) & 0xff)) && fake.log.decodedVideo[0].type === 'key',
      'a 200000-byte key frame crosses the relay in sealed pieces, whole and in order');
    staff.channel.point(0.25, 0.75);
    await until(() => visitor.seen.messages.some((m) => m.t === 'point'), 5000, 'point');
    check(visitor.seen.messages.find((m) => m.t === 'point').by === 'Anna', 'a point crosses the relay');
    staff.channel.requestVoice();
    await until(() => visitor.channel.voice === 'asked', 5000, 'asked');
    const mic = fake.micStream();
    visitor.channel.acceptVoice(mic);
    mic.speak(2);
    await until(() => fake.log.decodedAudio.length === 2, 5000, 'sound');
    check(true, 'voice packets cross the relay after the accept');
    visitor.channel.close();
    await until(() => staff.seen.reason, 5000, 'closed');
    check(staff.channel.screen === 'off' && staff.channel.voice === 'off', 'the goodbye ends screen and voice at staff');
  }

  // 6. Bad options close at once.
  {
    const bad = end('staff', { serverKey, uuid: 'x', secret: 'short' });
    await until(() => bad.seen.reason, 2000, 'closed');
    check(bad.seen.reason === 'invalid', `bad options say invalid (${bad.seen.reason})`);
  }
} catch (e) {
  console.log(`FAIL ${e.message}`);
  console.log(log.split('\n').slice(-30).join('\n'));
  failed++;
} finally {
  relay.kill();
  await rm(dir, { recursive: true, force: true });
}
console.log(failed ? `${failed} failed` : 'all passed');
process.exit(failed ? 1 : 0);
