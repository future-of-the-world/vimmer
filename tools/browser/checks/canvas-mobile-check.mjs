import assert from 'node:assert/strict';
import { chromium, devices } from 'playwright';
import { checkCanvasGestures } from '../lib/canvas-gestures.mjs';
import { checkMobilePlaybackSpeed } from '../lib/canvas-playback.mjs';

const base = new URL(process.env.VIMMER_URL || 'http://127.0.0.1:8000');
const browser = await chromium.launch({ channel: 'chrome', headless: true });
try {
  const context = await browser.newContext(devices['iPhone 13']);
  const viewer = await context.newPage();
  await viewer.goto(new URL('/canvas?from=gallery', base).href);
  await checkCanvasGestures(viewer);
  console.log(
    `PASS: mobile Canvas and Fullmap drag and zoom at ${base.origin}, with pinch ignored and no runtime error or page zoom.`,
  );
  if (process.env.VIMMER_GALLERY_URL) {
    const gallery = await context.newPage();
    await gallery.goto(process.env.VIMMER_GALLERY_URL);
    await gallery.getByRole('button', { name: 'Find', exact: true }).tap();
    await gallery.getByRole('textbox', { name: 'Find by name' }).fill('vimmy');
    await gallery.getByRole('listitem', { name: 'vimmy', exact: true }).tap();
    const [drawing] = await Promise.all([
      gallery.waitForEvent('popup'),
      gallery.getByRole('button', { name: 'Open in Canvas', exact: true }).tap(),
    ]);
    assert.equal(new URL(drawing.url()).origin, base.origin);
    await checkMobilePlaybackSpeed(drawing);
    console.log(`PASS: mobile drawing playback advances from 1× to 10× in Fullmap at ${base.origin}.`);
  }
} finally {
  await browser.close();
}
