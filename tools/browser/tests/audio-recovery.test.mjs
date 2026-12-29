import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import test from 'node:test';
import vm from 'node:vm';

const html = await readFile(new URL('../../../web/canvas/index.html', import.meta.url), 'utf8');
// Exercise the shipped bootstrap (it is inline to retain the three-file site).
const bootstrap = html.match(/^    function startWithSoundRecovery\(start\) \{[\s\S]*?^    \}/m)?.[0];
assert(bootstrap, 'Audio recovery bootstrap missing');

function fixture() {
  class Context {
    state = 'interrupted';
    calls = 0;
    resume() {
      this.calls++;
      return this.pending ?? Promise.resolve();
    }
  }
  // A subclass checks that instrumentation can find the inherited method as
  // it also needs to when the browser diagnostic probe is active.
  const window = { AudioContext: class extends Context {} };
  const document = { visibilityState: 'visible' };
  const listeners = new Map();
  const canvas = { addEventListener: (event, handler) => listeners.set(event, handler) };
  const start = vm.runInNewContext(`(${bootstrap})`, { canvas, document, window });
  const event = (type, props = {}) => listeners.get(type)?.({ isTrusted: true, ...props });
  return { Context, window, document, listeners, start, event };
}

test('only observes the existing context during start, then resumes it on an admitted gesture', async () => {
  const { Context, window, document, start, event } = fixture();
  const original = Context.prototype.resume;
  const context = new window.AudioContext();
  start(() => {
    assert.notEqual(Context.prototype.resume, original);
    void context.resume();
  });
  assert.equal(Context.prototype.resume, original);
  assert.equal(context.calls, 1);

  event('keydown', { isTrusted: false });
  event('keydown', { repeat: true });
  event('keydown', { key: 'Escape' });
  window.navigator = { userActivation: { isActive: false } };
  event('keydown');
  window.navigator.userActivation.isActive = true;
  event('pointerdown', { pointerType: 'touch' });
  event('pointerup', { pointerType: 'mouse' });
  document.visibilityState = 'hidden';
  event('keydown');
  assert.equal(context.calls, 1);
  document.visibilityState = 'visible';
  let reject;
  context.pending = new Promise((_, fail) => {
    reject = fail;
  });
  event('pointerdown', { pointerType: 'mouse' });
  event('keydown');
  assert.equal(context.calls, 2, 'do not queue duplicate resumes');
  reject(new Error('transient interruption'));
  await Promise.resolve();
  context.pending = null;
  event('pointerup', { pointerType: 'touch' });
  assert.equal(context.calls, 3, 'a later gesture can retry');
  await Promise.resolve();
  context.state = 'running';
  event('keydown');
  assert.equal(context.calls, 3);
});

test('script playback waits for running audio, but not when audio is already available', () => {
  const gate = html.match(/^    function waitForPlaybackSound\(audio, setReady\) \{[\s\S]*?^    \}/m)[0];
  const listeners = new Map();
  const window = { addEventListener: (type, fn) => listeners.set(type, fn) };
  const hint = { ...window, hidden: true, firstElementChild: {} };
  let touch = false;
  const wait = vm.runInNewContext(`(${gate})`, {
    window,
    AbortController,
    matchMedia: () => ({ matches: touch }),
    document: { querySelector: () => hint },
  });
  const audio = new EventTarget();
  const calls = [];
  const ready = value => calls.push(value);
  for (const state of ['running', 'closed']) {
    audio.state = state;
    wait(audio, ready);
    assert.deepEqual(calls, []);
  }
  let resumes = 0;
  audio.resume = () => {
    resumes++;
    return Promise.resolve();
  };
  audio.state = 'suspended';
  wait(audio, ready);
  assert.equal(hint.firstElementChild.textContent, 'Press any key to start drawing.');
  const press = (type, fields) => {
    let stopped = false;
    listeners.get(type)({
      isTrusted: true,
      code: 'KeyL',
      key: 'l',
      preventDefault() {},
      stopImmediatePropagation() {
        stopped = true;
      },
      ...fields,
    });
    return stopped;
  };
  assert(!press('keydown', { key: 'Escape' }));
  assert(!press('keydown', { metaKey: true }));
  assert(!press('keydown', { ctrlKey: true }));
  assert.equal(resumes, 0);
  assert(press('keydown'));
  assert.equal(resumes, 1);
  assert.equal(hint.hidden, false);
  audio.dispatchEvent(new Event('statechange'));
  assert.deepEqual(calls, [false]);
  audio.state = 'running';
  audio.dispatchEvent(new Event('statechange'));
  assert.deepEqual(calls, [false, true]);
  assert.equal(hint.hidden, true);
  assert(press('keydown', { repeat: true }));
  assert(press('keyup'));
  assert(!press('keydown'));
  assert.equal(resumes, 1);
  touch = true;
  audio.state = 'interrupted';
  wait(audio, ready);
  assert.equal(hint.firstElementChild.textContent, 'Tap to start drawing.');
  listeners.get('click')({ isTrusted: true });
  assert.equal(resumes, 2);
  audio.state = 'running';
  audio.dispatchEvent(new Event('statechange'));
  assert.deepEqual(calls, [false, true, false, true]);
  assert.equal(hint.hidden, true);
});

test('restores the method even if startup fails and does not require Web Audio', () => {
  const { Context, window, listeners, start } = fixture();
  const original = Context.prototype.resume;
  assert.throws(
    () =>
      start(() => {
        throw new Error('start failed');
      }),
    /start failed/,
  );
  assert.equal(Context.prototype.resume, original);
  assert.equal(listeners.size, 0);
  window.AudioContext = undefined;
  let calls = 0;
  start(() => {
    calls++;
  });
  assert.equal(calls, 1);
  assert.equal(listeners.size, 0);
});
