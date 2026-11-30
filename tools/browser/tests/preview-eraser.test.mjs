import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import test from 'node:test';
import vm from 'node:vm';

const source = await readFile(new URL('../../../web/vimmer-preview-core.mjs', import.meta.url), 'utf8');
const trace = vm.runInNewContext(`(${source.match(/^function traceWithEraser\([^\n]*\) \{[\s\S]*?^\}/m)?.[0]})`, {
  addDot(dots, x, y) { dots.push([x, y]); },
});

function inkAt(elapsed, eraseFlags = 9, stampX = 3) {
  const records = new Float64Array([
    0, 0,  6, 0, 1,  // Draw a horizontal stroke.
    3, -1, 3, 1, 1,  // Draw a perpendicular crossing.
    stampX, 0,  5, 0, 6,  // Stamp a dot inside the cut and one outside.
    4, 0,  2, 0, eraseFlags,  // Cut the middle, in reverse direction.
    2, 0,  4, 0, 1,  // Retracing later can restore the ink.
  ]);
  const segments = [];
  const dots = [];
  const lines = {
    moveTo(x, y) { segments.push([x, y]); },
    lineTo(x, y) { segments.at(-1).push(x, y); },
  };
  trace({ records, xToPixel: x => x, yToPixel: y => y }, [1, 2, 3, 4, 5], 5, elapsed, lines, dots, 1);
  return { segments, dots };
}

test('endpoint-only erase preserves the middle stamp and line', () => {
  for (const endpoint of [2, 4]) assert.deepEqual(inkAt(4, 14, endpoint).dots, [[5, 0]]);
  assert.deepEqual(inkAt(4, 14), { segments: [[0, 0, 6, 0], [3, -1, 3, 1]], dots: [[3, 0], [5, 0]] });
});

test('Vimmerscript preview cuts only overlapping ink as the eraser advances', () => {
  const crossing = [3, -1, 3, 1];
  assert.deepEqual(inkAt(3.5), { segments: [[0, 0, 3, 0], [4, 0, 6, 0], crossing], dots: [[5, 0]] });
  assert.deepEqual(inkAt(4), { segments: [[0, 0, 2, 0], [4, 0, 6, 0], crossing], dots: [[5, 0]] });
  assert.deepEqual(inkAt(5), { segments: [[0, 0, 2, 0], [4, 0, 6, 0], [2, 0, 4, 0], crossing], dots: [[5, 0]] });
});
