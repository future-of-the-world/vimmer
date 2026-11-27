import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import test from 'node:test';
import vm from 'node:vm';

const html = await readFile(new URL('../../../web/canvas/index.html', import.meta.url), 'utf8');
const install = html.match(/^    function installInputDefaults\(admitFullmapMenu, clearWebInput, queuePaste\) \{[\s\S]*?^    \}/m)?.[0];
assert(install, 'Canvas default policy missing from the shipped bootstrap');

function target(props = {}) {
  const listeners = new Map();
  return {
    ...props,
    listeners,
    addEventListener(type, handle, options) { listeners.set(type, { handle, options }); },
    emit(type, fields = {}) {
      const event = {
        type, defaultPrevented: false,
        preventDefault() { this.defaultPrevented = true; },
        stopPropagation() { assert.fail('Physical input must keep propagating'); },
        stopImmediatePropagation() { assert.fail('Backend listeners must still run'); },
        ...fields,
      };
      listeners.get(type)?.handle(event);
      return event.defaultPrevented;
    },
  };
}

function fixture() {
  const window = target();
  const canvas = target({
    focus() { document.activeElement = canvas; },
    getBoundingClientRect() { return { left: 14.5, top: 20.25, width: 480, height: 320 }; },
  });
  const document = target({ activeElement: canvas, hasFocus: () => true, visibilityState: 'visible' });
  const calls = [];
  const pastes = [];
  const state = { clear: 0, accept: false };
  vm.runInNewContext(`(${install})`, { canvas, document, window })(
    (...args) => { calls.push(args); return state.accept; },
    () => { state.clear++; },
    text => pastes.push(text),
  );
  return { canvas, document, window, calls, pastes, state };
}

test('ordinary canvas defaults stay canceled on both edges, including copy and Tab', () => {
  const { canvas, document, window } = fixture();
  for (const type of ['keydown', 'keyup']) {
    for (const props of [
      { code: 'KeyH' }, { code: 'ArrowUp' }, { code: 'Backslash' },
      { code: 'Equal', key: '+', shiftKey: true }, { code: 'Minus' }, { code: 'Escape' },
      { code: 'Backspace' }, { code: 'Tab' }, { code: 'Tab', shiftKey: true },
      { code: 'KeyC', metaKey: true }, { code: 'KeyV', key: 'v' },
      { code: 'KeyV', key: 'v', ctrlKey: true, metaKey: true },
      { code: 'KeyV', key: 'V', ctrlKey: true, shiftKey: true },
      { code: 'Digit0', metaKey: true }, { code: 'Numpad1', metaKey: true },
      { code: 'Digit1', ctrlKey: true }, { code: 'Digit1', metaKey: true, ctrlKey: true },
      { code: 'Digit1', metaKey: true, altKey: true }, { code: 'Digit1', metaKey: true, shiftKey: true },
      { code: 'F10' }, { code: 'F10', shiftKey: true, altKey: true },
    ]) {
      assert(canvas.emit(type, props), `${type} ${JSON.stringify(props)}`);
    }
    assert(!document.emit(type, { code: 'Tab' }));
    assert(!window.emit(type, { code: 'Tab' }));
  }
  assert.equal(canvas.listeners.get('wheel').options.passive, false);
  assert(canvas.emit('wheel'));
  assert(!document.emit('wheel'));
  assert.match(html, /canvas\s*\{[^}]*touch-action: none;[^}]*user-select: none;/);
  document.activeElement = null;
  assert(!canvas.emit('pointerdown'));
  assert.equal(document.activeElement, canvas);
});

test('plain Cmd top-row digits and keyboard menus pass, even after modifier-first release', () => {
  const { canvas, window, document, state } = fixture();
  for (let digit = 1; digit <= 9; digit++) {
    const code = `Digit${digit}`;
    assert(!canvas.emit('keydown', { code, metaKey: true }));
    assert(!canvas.emit('keydown', { code, metaKey: true, repeat: true }));
    assert(canvas.emit('keyup', { code: 'MetaLeft' }));
    assert(!canvas.emit('keyup', { code }));
    assert(canvas.emit('keydown', { code }));
    assert(canvas.emit('keyup', { code }));
  }
  assert(!canvas.emit('keydown', { code: 'ContextMenu' }));
  assert(!canvas.emit('keyup', { key: 'ContextMenu' }));
  assert(!canvas.emit('keydown', { code: 'F10', shiftKey: true }));
  assert(!canvas.emit('keyup', { code: 'F10' }));
  assert(!canvas.emit('keydown', { code: 'Digit1', metaKey: true }));
  assert(canvas.emit('keydown', { code: 'Digit1', repeat: true }));
  assert(!canvas.emit('keyup', { code: 'Digit1' }));
  assert(!canvas.emit('keydown', { code: 'Digit1', metaKey: true }));
  assert(canvas.emit('keydown', { code: 'Digit1' })); // New press, not the missing paired release.
  assert(canvas.emit('keyup', { code: 'Digit1' }));

  for (const [target, type] of [[canvas, 'blur'], [window, 'blur'], [document, 'visibilitychange']]) {
    assert(!canvas.emit('keydown', { code: 'Digit8', metaKey: true }));
    target.emit(type);
    assert(canvas.emit('keyup', { code: 'Digit8' }));
  }
  assert.equal(state.clear, 3);
});

test('browser paste shortcuts stay native and only focused canvas text is forwarded', () => {
  const { canvas, document, pastes } = fixture();
  for (const modifier of ['ctrlKey', 'metaKey']) {
    assert(!canvas.emit('keydown', { code: 'KeyV', key: 'v', [modifier]: true }));
    assert(!canvas.emit('keyup', { code: 'KeyV', key: 'v' }));
  }
  const clipboardData = { getData(type) { assert.equal(type, 'text/plain'); return 'fl'; } };
  assert(document.emit('paste', { clipboardData }));
  assert(document.emit('paste', { clipboardData: { getData: () => '' } }));
  assert(!document.emit('paste'));
  document.activeElement = null;
  assert(!document.emit('paste', { clipboardData }));
  document.activeElement = canvas;
  document.hasFocus = () => false;
  assert(!document.emit('paste', { clipboardData }));
  document.hasFocus = () => true;
  document.visibilityState = 'hidden';
  assert(!document.emit('paste', { clipboardData }));
  assert.deepEqual(pastes, ['fl']);
});

test('only the trusted unmodified secondary menu asks Rust to admit an Inspect intent', () => {
  const { canvas, document, calls, state } = fixture();
  const mouse = { isTrusted: true, cancelable: true, button: 2, pointerType: 'mouse', clientX: 214.5, clientY: 120.25 };
  const menu = overrides => canvas.emit('contextmenu', { ...mouse, ...overrides });
  canvas.emit('pointerdown', mouse);
  canvas.emit('pointerup', mouse);
  for (const props of [
    { isTrusted: false }, { cancelable: false }, { button: 0 }, { button: -1 },
    { pointerType: 'touch' }, { pointerType: 'pen' }, { pointerType: '', sourceCapabilities: { firesTouchEvents: true } },
    { button: 0, ctrlKey: true }, { ctrlKey: true }, { metaKey: true }, { altKey: true }, { shiftKey: true },
  ]) {
    assert(!menu(props), JSON.stringify(props));
  }
  document.activeElement = null;
  assert(!menu());
  document.activeElement = canvas;
  document.hasFocus = () => false;
  assert(!menu());
  document.hasFocus = () => true;
  document.visibilityState = 'hidden';
  assert(!menu());
  document.visibilityState = 'visible';
  assert.deepEqual(calls, []);

  assert(!menu()); // Rust rejects an inactive map or a point outside content.
  assert.deepEqual(calls, [[200, 100, 480, 320]]);
  state.accept = true;
  assert(menu());
  assert(menu({ pointerType: undefined })); // Legacy MouseEvent.
  assert(menu({ pointerType: '' }));
  assert.deepEqual(calls, Array(4).fill([200, 100, 480, 320]));
});
