#!/usr/bin/env node
// A desktop session's view in a window of its own (DesktopSession.popOut, pictureInPicture,
// popIn), run in a real Chrome without a screen: node web/tests/view_window_test.mjs
//
// Nothing to install: Node 22 or newer and Chrome (CHROME names another one). The core is
// replaced by fake_core.js, so no build is needed; the pictures are the browser's own VP8.

import { runPageInChrome } from './chrome_page.js';

const failed = await runPageInChrome('view_window_page.js');
console.log(failed ? `${failed} failed` : 'all passed');
process.exit(failed ? 1 : 0);
