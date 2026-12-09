import assert from 'node:assert/strict';
import { checkCappedTaps } from './canvas-gestures.mjs';

export async function checkMobilePlaybackSpeed(viewer) {
  await viewer.getByRole('button', { name: 'Fullmap', exact: true }).tap();
  const back = viewer.getByRole('button', { name: 'Back to Canvas', exact: true });
  await back.waitFor();
  const button = rate => viewer.getByRole('button', { name: `Playback speed: ${rate}×`, exact: true });
  for (const rate of [1, 2, 3, 5]) {
    await button(rate).tap();
  }
  await button(10).waitFor();
  await checkCappedTaps(viewer, button(10));
  assert(await button(10).isVisible(), 'extra taps do not change the last speed');
  await viewer.locator('#canvas-speed').waitFor({ state: 'hidden', timeout: 90000 });
  assert(await back.isVisible(), 'playback finishes without leaving Fullmap');
}
