import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import test from 'node:test';
import vm from 'node:vm';
import { lessonNumber } from '../../../web/tour/scripts.mjs';

const html = await readFile(new URL('../../../web/canvas/index.html', import.meta.url), 'utf8');
const install = html.match(/^    function installInputDefaults\([^\n]*\) \{[\s\S]*?^    \}/m)?.[0];
assert(install, 'Canvas default policy missing from the shipped bootstrap');
const installVisibility = html.match(
  /^    function installPlaybackVisibility\(setPlaybackVisibility\) \{[\s\S]*?^    \}/m,
)?.[0];
assert(installVisibility, 'Playback visibility handoff missing from the shipped bootstrap');

function target(props = {}) {
  const listeners = new Map();
  return {
    ...props,
    listeners,
    addEventListener(type, handle, options) {
      listeners.set(type, { handle, options });
    },
    emit(type, fields = {}) {
      const event = {
        type,
        defaultPrevented: false,
        preventDefault() {
          this.defaultPrevented = true;
        },
        stopPropagation() {
          assert.fail('Physical input must keep propagating');
        },
        stopImmediatePropagation() {
          assert.fail('Backend listeners must still run');
        },
        ...fields,
      };
      listeners.get(type)?.handle(event);
      return event.defaultPrevented;
    },
  };
}

function fixture(search = '') {
  const window = target();
  const canvas = target({
    focus() {
      document.activeElement = canvas;
    },
    getBoundingClientRect() {
      return { left: 14.5, top: 20.25, width: 480, height: 320 };
    },
  });
  const document = target({ activeElement: canvas, hasFocus: () => true, visibilityState: 'visible' });
  const calls = [];
  const pastes = [];
  const imageReads = [];
  const images = [];
  const navigation = [];
  const location = { search, assign: url => navigation.push(url) };
  const state = { clear: 0, accept: false, scope: 4, imageTicket: 17 };
  const params = new URLSearchParams(search);
  const lesson = lessonNumber(params.get('from'));
  vm.runInNewContext(`(${install})`, { canvas, document, window, location, params, lesson, lessonNumber })(
    (...args) => {
      calls.push(args);
      return state.accept;
    },
    () => {
      state.clear++;
    },
    text => {
      pastes.push(text);
      return !text.startsWith('https:');
    },
    size => {
      imageReads.push(size);
      return state.imageTicket;
    },
    (ticket, bytes) => images.push([ticket, Array.from(bytes)]),
    () => state.scope,
  );
  return { canvas, document, window, calls, pastes, imageReads, images, navigation, state };
}

test('playback receives the initial page visibility and tab transitions, not window blur', () => {
  const document = target({ visibilityState: 'hidden' });
  const window = target();
  const reports = [];
  vm.runInNewContext(`(${installVisibility})`, { document, window })(visible => reports.push(visible));
  window.emit('blur');
  document.visibilityState = 'visible';
  document.emit('visibilitychange');
  window.emit('focus');
  document.visibilityState = 'hidden';
  document.emit('visibilitychange');
  assert.deepEqual(reports, [false, true, false]);
});

function shortcut(canvas, event, owned) {
  const { code } = event;
  assert.equal(canvas.emit('keydown', event), owned, `down ${JSON.stringify(event)}`);
  assert.equal(canvas.emit('keydown', { ...event, repeat: true }), owned, `repeat ${JSON.stringify(event)}`);
  // Match the press even if the user released every modifier first.
  assert.equal(canvas.emit('keyup', { code }), owned, `up ${JSON.stringify(event)}`);
}

test('browser shortcuts and unused keys pass through in canvas, full map, and Doom', () => {
  const { canvas, state } = fixture();
  for (const scope of [4, 2 | 4, 1 | 2 | 4]) {
    state.scope = scope;
    for (const event of [
      { code: 'KeyT', metaKey: true },
      { code: 'KeyT', ctrlKey: true },
      { code: 'KeyT', metaKey: true, shiftKey: true },
      { code: 'KeyT', ctrlKey: true, shiftKey: true },
      { code: 'Tab', ctrlKey: true },
      { code: 'Tab', ctrlKey: true, shiftKey: true },
      { code: 'Tab', metaKey: true },
      { code: 'Tab', shiftKey: true },
      { code: 'ArrowLeft', altKey: true },
      { code: 'ArrowRight', metaKey: true, altKey: true },
      { code: 'BracketLeft', metaKey: true, shiftKey: true },
      { code: 'BracketRight', metaKey: true, shiftKey: true },
      { code: 'PageUp', ctrlKey: true },
      { code: 'PageDown', ctrlKey: true },
      { code: 'KeyR', metaKey: true },
      { code: 'KeyL', ctrlKey: true },
      { code: 'KeyC', metaKey: true, shiftKey: true },
      { code: 'KeyC', ctrlKey: true, altKey: true },
      { code: 'KeyC', metaKey: true, ctrlKey: true },
      { code: 'Escape', metaKey: true },
      { code: 'KeyV', metaKey: true },
      { code: 'KeyV', ctrlKey: true },
      { code: 'Digit1', ctrlKey: true },
      { code: 'Numpad1', metaKey: true },
      ...Array.from({ length: 9 }, (_, i) => ({ code: `Digit${i + 1}`, metaKey: true })),
      { code: 'KeyT' },
      { code: 'F10', shiftKey: true },
      { code: 'ContextMenu' },
      { code: 'ShiftLeft' },
    ])
      shortcut(canvas, event, false);
  }
});

test('only bindings for the active Vimmer mode are claimed', () => {
  const { canvas, state } = fixture();
  const expect = (codes, owned) => {
    for (const code of codes) shortcut(canvas, { code }, owned);
  };
  expect(
    [
      'Tab',
      'KeyH',
      'KeyJ',
      'KeyK',
      'KeyL',
      'KeyA',
      'KeyS',
      'KeyD',
      'KeyF',
      'KeyG',
      'KeyM',
      'KeyC',
      'Quote',
      'Equal',
      'Minus',
      'NumpadAdd',
      'NumpadSubtract',
      'Backspace',
      'Delete',
    ],
    true,
  );
  expect(['ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight', 'Backslash', 'KeyI', 'KeyO'], true);
  shortcut(canvas, { code: 'KeyO', metaKey: true }, false);
  shortcut(canvas, { code: 'KeyI', ctrlKey: true }, false);
  expect(['Escape', 'Space', 'KeyW', 'Digit1'], false);
  shortcut(canvas, { code: 'Equal', key: '+', shiftKey: true }, true);
  shortcut(canvas, { code: 'KeyC', metaKey: true }, true);
  shortcut(canvas, { code: 'KeyC', ctrlKey: true }, true);
  state.scope = 2 | 4;
  expect(['KeyI', 'KeyO'], false);
  expect(['Escape', 'ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight', 'Backslash'], true);
  shortcut(canvas, { code: 'Escape', shiftKey: true }, false);
  state.scope = 1 | 2 | 4;
  expect(
    [
      'Tab',
      'Escape',
      'KeyW',
      'KeyA',
      'KeyS',
      'KeyD',
      'KeyE',
      'KeyL',
      'KeyM',
      'KeyR',
      'Space',
      'ArrowUp',
      'ArrowDown',
      'ArrowLeft',
      'ArrowRight',
      'Digit1',
      'Digit8',
    ],
    true,
  );
  expect(['Digit9', 'Equal', 'KeyH', 'Backslash', 'Delete'], false);
  shortcut(canvas, { code: 'Escape', shiftKey: true }, true);
  shortcut(canvas, { code: 'KeyC', metaKey: true }, false);
  state.scope = 8;
  expect(['Escape'], true);
  expect(['Backspace', 'Delete', 'ArrowDown'], false);
});

test('only physical semicolons are claimed when typed links are available', () => {
  const { canvas, document, state } = fixture();
  for (const scope of [4 | 32, 2 | 4 | 32]) {
    state.scope = scope;
    shortcut(canvas, { code: 'Semicolon', key: ';' }, true);
    shortcut(canvas, { code: 'Digit0', key: ')', shiftKey: true }, false);
    shortcut(canvas, { code: 'BracketRight', key: ';' }, false);
    for (const key of ['ж', 'ك', 'm', 'ö']) shortcut(canvas, { code: 'Semicolon', key }, true);
    shortcut(canvas, { code: 'Digit9', key: '9' }, false);
    shortcut(canvas, { code: 'Digit0', key: '0' }, false);
    shortcut(canvas, { code: 'Semicolon', key: ';', isComposing: true }, false);
    for (const modifier of ['metaKey', 'ctrlKey', 'altKey']) {
      shortcut(canvas, { code: 'Semicolon', key: ';', [modifier]: true }, false);
    }
  }
  for (const scope of [0, 4, 2 | 4, 1 | 4]) {
    state.scope = scope;
    shortcut(canvas, { code: 'Semicolon', key: ';' }, false);
  }
  state.scope = 4 | 32;
  document.activeElement = null;
  shortcut(canvas, { code: 'Semicolon', key: ';' }, false);
});

test('only a fresh unmodified Escape in normal Canvas returns to the site', () => {
  const { canvas, document, navigation, state } = fixture();
  assert(!canvas.emit('keydown', { code: 'Escape' })); // Recording or playback.
  for (const scope of [1, 2, 8]) {
    state.scope = scope;
    assert(canvas.emit('keydown', { code: 'Escape' })); // An in-game owner.
  }
  state.scope = 4 | 16;
  for (const fields of [
    { shiftKey: true },
    { ctrlKey: true },
    { metaKey: true },
    { altKey: true },
    { repeat: true },
    { isComposing: true },
  ]) {
    assert(!canvas.emit('keydown', { code: 'Escape', ...fields }));
  }
  document.activeElement = null;
  assert(!canvas.emit('keydown', { code: 'Escape' }));
  assert.deepEqual(navigation, []);
  document.activeElement = canvas;
  assert(canvas.emit('keydown', { code: 'Escape' }));
  assert.deepEqual(navigation, ['/?from=canvas']);
});

test('Canvas site exit accepts only tour lesson numbers', () => {
  for (const lesson of ['1', '8', '10', '11', '12', '', '0', '13', '08', '1.5', '//example.org']) {
    const { canvas, navigation, state } = fixture(`?from=lesson-${encodeURIComponent(lesson)}`);
    state.scope = 16;
    assert(canvas.emit('keydown', { code: 'Escape' }));
    assert.deepEqual(navigation, [
      ['1', '8', '10', '11'].includes(lesson) ? `/tour?lesson=${lesson}` : '/?from=canvas',
    ]);
  }
});

test('ownership follows the press across mode and modifier changes, and clears on focus loss', () => {
  const { canvas, document, window, state } = fixture();
  assert(!canvas.emit('keydown', { code: 'Digit1', metaKey: true }));
  state.scope = 1;
  assert(!canvas.emit('keydown', { code: 'Digit1', repeat: true }));
  assert(!canvas.emit('keyup', { code: 'Digit1' }));
  assert(canvas.emit('keydown', { code: 'Digit1' }));
  state.scope = 4;
  assert(canvas.emit('keyup', { code: 'Digit1' }));
  assert(canvas.emit('keydown', { code: 'KeyL' }));
  assert(!canvas.emit('keydown', { code: 'KeyL', metaKey: true, repeat: true }));
  assert(canvas.emit('keyup', { code: 'KeyL' }));
  for (const [target, type] of [
    [canvas, 'blur'],
    [window, 'blur'],
    [document, 'visibilitychange'],
  ]) {
    assert(canvas.emit('keydown', { code: 'Tab' }));
    target.emit(type);
    assert(!canvas.emit('keydown', { code: 'Tab', repeat: true }));
    assert(!canvas.emit('keyup', { code: 'Tab' }));
  }
  assert.equal(state.clear, 3);
  assert(!document.emit('keydown', { code: 'Tab' }));
  assert(!window.emit('keydown', { code: 'Tab' }));
  document.activeElement = null;
  shortcut(canvas, { code: 'Tab' }, false);
  assert(!canvas.emit('pointerdown'));
  assert.equal(document.activeElement, canvas);
  assert.equal(canvas.listeners.get('wheel').options.passive, false);
  assert(canvas.emit('wheel'));
  assert(!document.emit('wheel'));
  assert.match(html, /canvas\s*\{[^}]*touch-action: none;[^}]*user-select: none;/);
});

test('held paste reads once per physical press, not once per keyboard repeat', () => {
  const { canvas, document, pastes } = fixture();
  for (const modifier of ['metaKey', 'ctrlKey']) {
    const chord = { code: 'KeyV', key: 'v', [modifier]: true };
    const press = repeat => {
      if (!canvas.emit('keydown', { ...chord, repeat })) {
        document.emit('paste', { clipboardData: { getData: () => 'fl' } });
      }
    };
    for (let i = 0; i < 2; i++) {
      press(false);
      for (let n = 0; n < 30; n++) press(true);
      assert(!canvas.emit('keyup', chord));
    }
    assert(!canvas.emit('keydown', { ...chord, key: 'x', repeat: true }));
    assert(!canvas.emit('keydown', { ...chord, altKey: true, repeat: true }));
    document.activeElement = null;
    assert(!canvas.emit('keydown', { ...chord, repeat: true }));
    document.activeElement = canvas;
  }
  assert.deepEqual(pastes, ['fl', 'fl', 'fl', 'fl']);
});

test('browser paste shortcuts stay native and only focused canvas text is forwarded', () => {
  const { canvas, document, pastes } = fixture();
  for (const modifier of ['ctrlKey', 'metaKey']) {
    assert(!canvas.emit('keydown', { code: 'KeyV', key: 'v', [modifier]: true }));
    assert(!canvas.emit('keyup', { code: 'KeyV', key: 'v' }));
  }
  const clipboardData = {
    getData(type) {
      assert.equal(type, 'text/plain');
      return 'fl';
    },
  };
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

test('a focused paste prefers accepted text and otherwise reads only real clipboard image bytes', async () => {
  const { canvas, document, pastes, imageReads, images, state } = fixture();
  let reads = 0;
  const file = {
    type: 'image/png',
    size: 3,
    arrayBuffer: async () => {
      reads++;
      return new Uint8Array([1, 2, 3]).buffer;
    },
  };
  const paste = clipboardData => document.emit('paste', { clipboardData });
  assert(paste({ getData: () => 'fl', files: [file] }));
  assert.equal(reads, 0);
  assert(paste({ getData: () => 'https://example.com/photo.png', files: [file] }));
  await Promise.resolve();
  assert.deepEqual(pastes, ['fl', 'https://example.com/photo.png']);
  assert.deepEqual(images, [[17, [1, 2, 3]]]);
  assert.deepEqual(imageReads, [3]);
  assert.equal(reads, 1);

  // Firefox or WebKit can expose items instead of files; ignore non-image items.
  const items = [
    {
      kind: 'string',
      type: 'image/png',
      getAsFile() {
        assert.fail('string is not an image file');
      },
    },
    { kind: 'file', type: 'image/png', getAsFile: () => file },
  ];
  assert(paste({ getData: () => '', items }));
  await Promise.resolve();
  assert.equal(reads, 2);
  state.imageTicket = 0; // Rust declines a busy slot or an oversized file.
  assert(paste({ getData: () => '', files: [file] }));
  assert.equal(reads, 2);
  state.scope = 1;
  assert(paste({ getData: () => '', files: [file] }));
  state.scope = 4;
  document.activeElement = null;
  assert(!paste({ getData: () => '', files: [file] }));
  document.activeElement = canvas;
  assert.deepEqual(imageReads, [3, 3, 3]);

  state.imageTicket = 18;
  const broken = {
    ...file,
    arrayBuffer: async () => {
      throw new Error('read failed');
    },
  };
  assert(paste({ getData: () => '', files: [broken] }));
  await Promise.resolve();
  assert.deepEqual(images, [
    [17, [1, 2, 3]],
    [17, [1, 2, 3]],
    [18, []],
  ]);

  const svg = '<svg xmlns="http://www.w3.org/2000/svg"/>';
  assert(paste({ types: ['image/svg+xml'], getData: type => (type === 'image/svg+xml' ? svg : '') }));
  assert.equal(pastes.at(-1), svg);
  assert.equal(reads, 2);
});

test('only the trusted unmodified secondary menu asks Rust to admit an Inspect intent', () => {
  const { canvas, document, calls, state } = fixture();
  const mouse = { isTrusted: true, cancelable: true, button: 2, pointerType: 'mouse', clientX: 214.5, clientY: 120.25 };
  const menu = overrides => canvas.emit('contextmenu', { ...mouse, ...overrides });
  canvas.emit('pointerdown', mouse);
  canvas.emit('pointerup', mouse);
  for (const props of [
    { isTrusted: false },
    { cancelable: false },
    { button: 0 },
    { button: -1 },
    { pointerType: 'touch' },
    { pointerType: 'pen' },
    { pointerType: '', sourceCapabilities: { firesTouchEvents: true } },
    { button: 0, ctrlKey: true },
    { ctrlKey: true },
    { metaKey: true },
    { altKey: true },
    { shiftKey: true },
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
