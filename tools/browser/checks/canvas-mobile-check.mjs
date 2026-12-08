import { chromium, devices } from 'playwright';
import { checkCanvasGestures } from '../lib/canvas-gestures.mjs';

const base = new URL(process.env.VIMMER_URL || 'http://127.0.0.1:8000');
const browser = await chromium.launch({ channel: 'chrome', headless: true });
try {
  const viewer = await browser.newPage(devices['iPhone 13']);
  await viewer.goto(new URL('/canvas?from=vimmers', base).href);
  await checkCanvasGestures(viewer);
  console.log(`PASS: mobile Canvas drag and zoom buttons through 10× zoom-out at ${base.origin}, with pinch ignored and no runtime error or page zoom.`);
} finally {
  await browser.close();
}
