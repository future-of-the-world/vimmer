import test from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { resolveCheckBrowsers } from '../lib/check-browsers.mjs';

test('browser checks default to headless Chrome, Playwright Firefox, and WebKit', () => {
  assert.deepEqual(resolveCheckBrowsers([], undefined, ['safari', 'firefox-stock']), {
    headless: true, names: ['chrome', 'firefox', 'webkit'],
  });
  assert.deepEqual(resolveCheckBrowsers(['firefox'], '1', []), { headless: true, names: ['firefox'] });
  assert.deepEqual(resolveCheckBrowsers(['safari', 'firefox-stock'], '0', ['safari', 'firefox-stock']), {
    headless: false, names: ['safari', 'firefox-stock'],
  });
  assert.throws(() => resolveCheckBrowsers(['chrome'], 'false', []), /VIMMER_HEADLESS must be 0/);
  assert.throws(() => resolveCheckBrowsers(['unknown'], '0', []), /Unknown browser/);
});

for (const [check, browser] of [
  ['browser-check', 'safari'], ['browser-check', 'firefox-stock'], ['pen-check', 'safari'],
]) {
  test(`${check} rejects ${browser} without headed opt-in before fetching assets`, () => {
    const env = { ...process.env, VIMMER_URL: 'http://127.0.0.1:1/' };
    delete env.VIMMER_HEADLESS;
    const result = spawnSync(process.execPath,
      [fileURLToPath(new URL(`../checks/${check}.mjs`, import.meta.url)), 'chrome', browser],
      { env, encoding: 'utf8', timeout: 10000 });
    assert.equal(result.error, undefined);
    assert.equal(result.status, 1);
    assert.match(result.stderr, new RegExp(`${browser} requires a visible window.*VIMMER_HEADLESS=0`));
    assert.doesNotMatch(result.stderr, /fetch failed|ECONNREFUSED/);
  });
}

test('removed Journey entry rejects wide browser measurements before fetching assets', () => {
  const result = spawnSync(process.execPath, [fileURLToPath(new URL('../checks/browser-check.mjs', import.meta.url)), 'chrome'], {
    env: { ...process.env, VIMMER_JOURNEY_WIDE: '1', VIMMER_URL: 'http://127.0.0.1:1/' },
    encoding: 'utf8',
    timeout: 10000,
  });
  assert.equal(result.error, undefined);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /Journey has no player entry/);
  assert.doesNotMatch(result.stderr, /fetch failed|ECONNREFUSED/);
});
