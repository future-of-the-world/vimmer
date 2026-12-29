import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import test from 'node:test';
import vm from 'node:vm';

const html = await readFile(new URL('../../../web/canvas/index.html', import.meta.url), 'utf8');
const bootstrap = html.match(/^    function releaseRendererOnDiscard\(canvas\) \{[\s\S]*?^    \}/m)?.[0];
assert(bootstrap, 'Canvas renderer cleanup missing');

function fixture(supported = true) {
  const requests = [];
  const extensions = [];
  let cleanup;
  let released = 0;
  const gl = {
    getExtension(name) {
      extensions.push(name);
      return supported
        ? {
            loseContext() {
              released++;
            },
          }
        : null;
    },
  };
  class Canvas {
    getContext(...args) {
      assert.equal(this, canvas);
      requests.push(args);
      return args[0] === 'webgl2' && args[1]?.ready ? gl : null;
    }
  }
  const canvas = new Canvas();
  const window = {
    addEventListener(name, callback) {
      assert.equal(name, 'pagehide');
      assert.equal(cleanup, undefined, 'register once after the real WebGL context exists');
      cleanup = callback;
    },
  };
  const install = vm.runInNewContext(`(${bootstrap})`, { window });
  return {
    canvas,
    gl,
    requests,
    extensions,
    install,
    get released() {
      return released;
    },
    hide(persisted) {
      cleanup?.({ persisted });
    },
  };
}

test('only observes the actual WebGL context and restores the canvas method', () => {
  const { canvas, gl, requests, extensions, hide, install } = fixture();
  const original = canvas.getContext;
  const unavailable = install(canvas);
  hide(false);
  assert.deepEqual(requests, [], 'do not create a context on an early departure');
  assert.equal(canvas.getContext('2d'), null);
  assert.equal(unavailable(), false);
  assert.equal(canvas.getContext('webgl2'), null);
  assert.equal(unavailable(), true);
  assert.notEqual(canvas.getContext, original, 'wait for a successful WebGL request');
  const options = Object.freeze({ ready: true, antialias: false });
  assert.equal(canvas.getContext('webgl2', options), gl);
  assert.equal(unavailable(), false, 'a successful retry clears the fallback');
  assert.deepEqual(
    requests.map(([type]) => type),
    ['2d', 'webgl2', 'webgl2'],
  );
  assert.equal(requests[0].length, 1, 'other context requests pass through unchanged');
  assert.deepEqual({ ...requests[1][1] }, { depth: false });
  assert.deepEqual({ ...requests[2][1] }, { ...options, depth: false });
  assert.equal(canvas.getContext, original);
  assert(!Object.hasOwn(canvas, 'getContext'));
  assert.deepEqual(extensions, [], 'leave the graphics driver alone during startup');
});

test('honors an explicit depth request from the renderer', () => {
  const f = fixture();
  f.install(f.canvas);
  assert.equal(f.canvas.getContext('webgl2', { ready: true, depth: true }), f.gl);
  assert.equal(f.requests[0][1].depth, true);
});

test('keeps the renderer for back/forward restoration, and releases it on discard', () => {
  const f = fixture();
  const original = f.canvas.getContext;
  Object.defineProperty(f.canvas, 'getContext', { value: original, writable: true, configurable: true });
  const previous = Object.getOwnPropertyDescriptor(f.canvas, 'getContext');
  f.install(f.canvas);
  f.canvas.getContext('webgl2', { ready: true });
  assert.deepEqual(Object.getOwnPropertyDescriptor(f.canvas, 'getContext'), previous);
  f.hide(true);
  assert.deepEqual(f.extensions, []);
  assert.equal(f.released, 0);
  f.hide(false);
  assert.deepEqual(f.extensions, ['WEBGL_lose_context']);
  assert.equal(f.released, 1);
});

test('a missing WebGL context-loss extension is harmless', () => {
  const f = fixture(false);
  f.install(f.canvas);
  f.canvas.getContext('webgl2', { ready: true });
  assert.doesNotThrow(() => f.hide(false));
  assert.equal(f.released, 0);
});
