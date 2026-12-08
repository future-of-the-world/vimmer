import assert from 'node:assert/strict';
import test from 'node:test';
import { bindCanvasGestures } from '../../../web/canvas-gestures.mjs';

function fixture() {
  const handlers = new Map(), captures = [], updates = [];
  bindCanvasGestures({
    addEventListener: (type, handler) => handlers.set(type, handler),
    setPointerCapture: id => captures.push(id),
    getBoundingClientRect: () => ({ left: 10, top: 20, width: 200, height: 100 }),
  }, (...view) => updates.push(view));
  const emit = (type, pointerId, clientX, clientY, pointerType = 'touch') =>
    handlers.get(type)({ pointerId, clientX, clientY, pointerType });
  return { emit, captures, updates };
}

test('a stale module without a camera setter leaves the viewer passive', () => {
  const surface = { addEventListener: () => assert.fail('must not capture gestures') };
  assert.equal(bindCanvasGestures(surface, undefined), false);
});

test('a tap and mouse input do not move the view, and cancellation ends a drag', () => {
  const { emit, captures, updates } = fixture();
  emit('pointerdown', 1, 120, 80, 'mouse');
  emit('pointermove', 1, 150, 100, 'mouse');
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

test('pinching preserves the point under its midpoint, including at the zoom limit', () => {
  const { emit, captures, updates } = fixture();
  emit('pointerdown', 1, 140, 90);
  emit('pointerdown', 2, 160, 90);
  emit('pointerdown', 3, 180, 100);
  emit('pointermove', 3, 190, 110);
  assert.deepEqual(captures, [1, 2]);
  assert.deepEqual(updates, []);
  emit('pointermove', 2, 180, 90);
  assert.deepEqual(updates.at(-1), [15, 10, 2]);
  emit('pointermove', 2, 260, 90);
  assert.deepEqual(updates.at(-1), [17.5, 15, 4]);
  emit('lostpointercapture', 2);
  assert.equal(updates.length, 2);
  emit('pointermove', 1, 160, 98);
  assert.deepEqual(updates.at(-1), [12.5, 13, 4]);
});
