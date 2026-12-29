import assert from 'node:assert/strict';
import test from 'node:test';
import { bindCanvasGestures } from '../../../web/canvas-gestures.mjs';

function fixture(moveMap) {
  const handlers = new Map(),
    captures = [],
    updates = [];
  const button = () => ({
    setAttribute(name, value) {
      this[name] = value;
    },
    getAttribute(name) {
      return this[name];
    },
    addEventListener(type, handler) {
      this[type] = handler;
    },
  });
  const zoomOut = button(),
    zoomIn = button();
  const gestures = bindCanvasGestures(
    {
      addEventListener: (type, handler) => handlers.set(type, handler),
      setPointerCapture: id => captures.push(id),
    },
    zoomOut,
    zoomIn,
    (...view) => updates.push(view),
    moveMap,
    [1, 2, 3, 5, 10, 20, 30],
  );
  const emit = (type, pointerId, clientX, clientY, isPrimary = true, pointerType = 'touch') =>
    handlers.get(type)({ pointerId, clientX, clientY, pointerType, isPrimary });
  return { emit, captures, updates, zoomOut, zoomIn, gestures };
}

test('a stale module without a camera setter leaves the viewer passive', () => {
  const surface = { addEventListener: () => assert.fail('must not capture gestures') };
  assert.equal(bindCanvasGestures(surface, null, null, undefined), false);
});

test('a tap and mouse input do not move the view, and cancellation ends a drag', () => {
  const { emit, captures, updates } = fixture();
  emit('pointerdown', 1, 120, 80, true, 'mouse');
  emit('pointermove', 1, 150, 100, true, 'mouse');
  emit('pointerdown', 2, 120, 80);
  emit('pointerup', 2, 120, 80);
  assert.deepEqual(updates, []);
  emit('pointerdown', 3, 120, 80);
  emit('pointermove', 3, 150, 70);
  emit('pointercancel', 3);
  emit('pointermove', 3, 180, 90);
  assert.deepEqual(captures, [2, 3]);
  assert.deepEqual(updates, [[-30, 10, 1]]);
});

test('a second finger cancels panning until a new primary touch', () => {
  const { emit, captures, updates } = fixture();
  emit('pointerdown', 1, 140, 90);
  emit('pointerdown', 2, 160, 90, false);
  emit('pointermove', 2, 190, 90, false);
  emit('pointermove', 1, 105, 90);
  emit('pointerup', 2, 190, 90, false);
  emit('pointermove', 1, 100, 90);
  assert.deepEqual(updates, []);
  emit('pointerup', 1, 100, 90);
  emit('pointerdown', 3, 140, 90);
  emit('pointermove', 3, 150, 100);
  assert.deepEqual(captures, [1, 3]);
  assert.deepEqual(updates, [[-10, -10, 1]]);
});

test('Fullmap gets touch deltas and zoom requests without changing the saved Canvas view', () => {
  const mapUpdates = [];
  const { emit, gestures, zoomOut, zoomIn, updates } = fixture((...request) => mapUpdates.push(request));
  zoomOut.click();
  const saved = updates.at(-1);
  gestures.setFullmap(true, false, true);
  assert.equal(zoomOut['aria-disabled'], 'true');
  assert.equal(zoomIn['aria-disabled'], 'false');
  zoomOut.click();
  emit('pointerdown', 1, 120, 80);
  emit('pointermove', 1, 150, 70);
  emit('pointerup', 1, 150, 70);
  zoomIn.click();
  assert.deepEqual(mapUpdates, [
    [-30, 10, 0],
    [0, 0, 1],
  ]);
  assert.deepEqual(updates, [saved]);
  gestures.setFullmap(false, false, false);
  assert.equal(zoomOut['aria-disabled'], 'false');
  assert.equal(zoomIn['aria-disabled'], 'false');
  emit('pointerdown', 2, 120, 80);
  emit('pointermove', 2, 150, 70);
  assert.deepEqual(updates.at(-1), [-60, 20, 0.5]);
});

test('zoom buttons change the scale around the current center and stop at both limits', () => {
  const { emit, zoomOut, zoomIn, updates } = fixture();
  emit('pointerdown', 1, 10, 10);
  emit('pointermove', 1, 30, 10);
  emit('pointerup', 1, 30, 10);
  assert.equal(zoomIn['aria-disabled'], 'true');
  zoomIn.click();
  assert.deepEqual(updates, [[-20, 0, 1]]);
  const stops = [1, 2, 3, 5, 10, 20, 30].map(factor => 1 / factor);
  for (const _ of stops) zoomOut.click();
  assert.equal(zoomOut['aria-disabled'], 'true');
  let cancelled = 0;
  for (let tap = 0; tap < 2; tap++) {
    zoomOut.touchstart({
      cancelable: true,
      preventDefault() {
        cancelled++;
      },
    });
    zoomOut.click();
  }
  assert.equal(cancelled, 2, 'extra taps at the widest stop cannot trigger a browser gesture');
  zoomOut.touchstart({
    cancelable: false,
    preventDefault() {
      assert.fail('cannot cancel this touchstart');
    },
  });
  zoomOut.touchend({
    cancelable: true,
    preventDefault() {
      cancelled++;
    },
  });
  assert.equal(cancelled, 3, 'a cancelable end still suppresses a tap with an uncancelable start');
  zoomIn.touchstart({
    cancelable: true,
    preventDefault() {
      assert.fail('an available control must still tap normally');
    },
  });
  assert.deepEqual(
    updates.map(view => view[2]),
    stops,
  );
  assert(
    updates.every(([x, y]) => x === -20 && y === 0),
    'zoom preserves the center',
  );
  emit('pointerdown', 2, 50, 50);
  emit('pointermove', 2, 65, 50);
  emit('pointerup', 2, 65, 50);
  assert.deepEqual(updates.at(-1), [-470, 0, 1 / 30]);
  for (const _ of stops) zoomIn.click();
  assert.equal(zoomOut['aria-disabled'], 'false');
  assert.equal(zoomIn['aria-disabled'], 'true');
  assert.deepEqual(
    updates.slice(8).map(view => view[2]),
    stops.slice(0, -1).reverse(),
  );
  assert.deepEqual(updates.at(-1), [-470, 0, 1]);
});
