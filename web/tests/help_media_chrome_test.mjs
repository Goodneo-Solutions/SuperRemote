#!/usr/bin/env node
// Screen sharing and voice of the help channel, and voice of a desktop session, with Chrome's own
// WebCodecs and WebAudio (DESIGN.md §3.7, §3.8): node web/tests/help_media_chrome_test.mjs
//
// Nothing to install: Node 22 or newer and Chrome (CHROME names another one). The core is
// replaced by fake_core.js (its help relay pairs the two ends without cryptography); the screen
// is a canvas's stream and the microphones are oscillators.

import { runPageInChrome } from './chrome_page.js';

const failed = await runPageInChrome('help_media_page.js');
console.log(failed ? `${failed} failed` : 'all passed');
process.exit(failed ? 1 : 0);
