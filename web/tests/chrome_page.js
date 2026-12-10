// Runs a test page in a real Chrome without a screen: the page module registers window.steps (each
// run as from a person's click) and window.report; the core is replaced by fake_core.js.
// Used by view_window_test.mjs and help_media_chrome_test.mjs.

import { createServer } from 'node:http';
import { readFile, mkdtemp, rm } from 'node:fs/promises';
import { spawn } from 'node:child_process';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

export async function runPageInChrome(page, extraFiles = {}) {
  const here = dirname(fileURLToPath(import.meta.url));
  const chrome = process.env.CHROME || (process.platform === 'darwin'
    ? '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome' : 'google-chrome');

  const files = {
    '/': ['text/html', Buffer.from('<!doctype html><meta charset="utf-8"><title>test page</title><script type="module" src="/page.js"></script>')],
    '/page.js': ['text/javascript', join(here, page)],
    ...extraFiles,
    '/superremote.js': ['text/javascript', join(here, '..', 'superremote.js')],
    '/pkg/superremote_web_core.js': ['text/javascript', join(here, 'fake_core.js')],
  };
  const server = createServer(async (request, response) => {
    const file = files[request.url.split('?')[0]];
    if (!file) { response.writeHead(404).end(); return; }
    response.writeHead(200, { 'Content-Type': file[0], 'Cache-Control': 'no-store' });
    response.end(typeof file[1] === 'string' ? await readFile(file[1]) : file[1]);
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  const origin = `http://127.0.0.1:${server.address().port}`;

  const profile = await mkdtemp(join(tmpdir(), 'superremote-web-test-'));
  const browser = spawn(chrome, [
    process.env.HEADED ? '--no-startup-window' : '--headless=new', '--remote-debugging-port=0', `--user-data-dir=${profile}`,
    '--no-first-run', '--no-default-browser-check', '--autoplay-policy=no-user-gesture-required',
    '--use-fake-ui-for-media-stream', 'about:blank',
  ], { stdio: ['ignore', 'ignore', 'pipe'] });

  let failed = 0;
  try {
    const address = await new Promise((resolve, reject) => {
      let seen = '';
      browser.stderr.on('data', (data) => {
        seen += data;
        const found = seen.match(/DevTools listening on (ws:\/\/\S+)/);
        if (found) resolve(found[1]);
      });
      browser.on('exit', () => reject(new Error(`Chrome did not start: ${seen}`)));
      setTimeout(() => reject(new Error('Chrome did not say where it listens.')), 20000);
    });

    const socket = new WebSocket(address);
    await new Promise((resolve, reject) => { socket.onopen = resolve; socket.onerror = reject; });
    let last = 0;
    const waiting = new Map();
    socket.onmessage = (event) => {
      const message = JSON.parse(event.data);
      const answer = waiting.get(message.id);
      if (!answer) return;
      waiting.delete(message.id);
      message.error ? answer.reject(new Error(message.error.message)) : answer.resolve(message.result);
    };
    const ask = (method, params, sessionId) => new Promise((resolve, reject) => {
      last += 1;
      waiting.set(last, { resolve, reject });
      socket.send(JSON.stringify({ id: last, method, params, sessionId }));
    });

    const { targetId } = await ask('Target.createTarget', { url: `${origin}/` });
    const { sessionId } = await ask('Target.attachToTarget', { targetId, flatten: true });
    // Each step runs as from a person's click: a browser opens windows only then.
    const run = async (expression) => {
      const { result, exceptionDetails } = await ask('Runtime.evaluate',
        { expression, awaitPromise: true, userGesture: true, returnByValue: true }, sessionId);
      if (exceptionDetails) throw new Error(exceptionDetails.exception?.description || exceptionDetails.text);
      return result.value;
    };

    let names = [];
    for (let tries = 0; tries < 100 && !names.length; tries += 1) {
      names = await run('(window.steps || []).map((step) => step.name)');
      if (!names.length) await new Promise((resolve) => setTimeout(resolve, 100));
    }
    if (!names.length) throw new Error('The page did not load its steps.');
    for (let index = 0; index < names.length; index += 1) {
      try {
        await run(`window.steps[${index}]()`);
        console.log(`ok   ${names[index]}`);
      } catch (e) {
        failed += 1;
        console.log(`FAIL ${names[index]}\n     ${String(e.message).split('\n').slice(0, 4).join('\n     ')}`);
      }
    }
    console.log('seen:', JSON.stringify(await run('window.report')));
    socket.close();
  } catch (e) {
    failed += 1;
    console.error(e.message);
  } finally {
    browser.kill();
    server.close();
    await new Promise((resolve) => setTimeout(resolve, 300));
    await rm(profile, { recursive: true, force: true }).catch(() => {});
  }
  return failed;
}
