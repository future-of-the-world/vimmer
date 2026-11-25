import test from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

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
