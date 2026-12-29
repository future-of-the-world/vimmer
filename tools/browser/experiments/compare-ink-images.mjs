// Pixel comparison of deterministic GPU --smoke-ink[-offscreen] captures.
// Callers record the renderer/target build provenance; this tool compares pixels.
import assert from 'node:assert/strict';
import { readFile, readdir, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { chromium } from 'playwright';
import { pixelDifference } from '../lib/pixel-diff.mjs';

const [reference, candidate] = process.argv.slice(2).map(name => path.resolve(name));
assert(reference && candidate && reference !== candidate, 'Supply distinct reference/candidate image directories');
const names = (await readdir(reference)).filter(name => name.endsWith('.png')).sort();
assert(names.length > 0);
assert.deepEqual((await readdir(candidate)).filter(name => name.endsWith('.png')).sort(), names);
const browser = await chromium.launch({ channel: 'chrome', headless: true });
const page = await browser.newPage();
const results = [];
try {
  for (const name of names) {
    const images = await Promise.all(
      [reference, candidate].map(async dir => (await readFile(path.join(dir, name))).toString('base64')),
    );
    const difference = await page.evaluate(pixelDifference, images);
    results.push({ name, ...difference });
    if (difference.pixels) console.log(name, difference);
  }
} finally {
  await browser.close();
  await writeFile(
    process.env.VIMMER_IMAGE_RESULTS || 'target/ink-native-comparison.json',
    JSON.stringify({ reference, candidate, results }, null, 2) + '\n',
  );
}
console.log(`${results.length} image pairs, ${results.filter(r => r.pixels).length} with differing pixels`);
assert(
  results.every(result => result.pixels === 0),
  'Native reference pixels differ; investigate before accepting fidelity.',
);
