import assert from 'node:assert/strict';
import { test } from 'node:test';
import vm from 'node:vm';
import { combinedAdmissionDiagnostic, installProbe } from '../lib/browser-probe.mjs';

function fixture(options) {
  let callback;
  class GL {
    drawElements() {}
    drawArrays() {}
    drawElementsInstanced() {}
    drawArraysInstanced() {}
    bufferData() {}
    bufferSubData() {}
    getExtension() {
      return null;
    }
    getParameter() {
      return 'test';
    }
  }
  const events = new Map();
  const addEventListener = (name, fn, options) => {
    if (!events.has(name)) events.set(name, []);
    events.get(name).push({ fn, options });
  };
  const document = {
    visibilityState: 'visible',
    focused: true,
    hasFocus() {
      return this.focused;
    },
    addEventListener,
  };
  let ms = 0;
  const sandbox = {
    WebGL2RenderingContext: GL,
    WebAssembly: {},
    navigator: {},
    document,
    performance: { now: () => ++ms },
    requestAnimationFrame: fn => {
      callback = fn;
    },
    addEventListener,
    setTimeout,
  };
  sandbox.window = sandbox;
  vm.runInNewContext(`(${installProbe.toString()})(${JSON.stringify(options)})`, sandbox);
  const gl = new GL();
  return {
    probe: sandbox.__vimmerProbe,
    gl,
    document,
    events,
    emit(name, event) {
      for (const { fn } of events.get(name)) fn(event);
    },
    frame(timestamp) {
      sandbox.requestAnimationFrame(() => gl.drawArrays());
      callback(timestamp);
    },
  };
}

test('GL payloads distinguish allocation requests and WebGL2 element ranges', () => {
  const { probe, gl } = fixture();
  probe.beginPhase();
  gl.bufferData(0, 1024, 0);
  gl.bufferData(0, new Float32Array(16), 0, 2, 3);
  gl.bufferSubData(0, 0, new Uint16Array(16), 4, 0);
  gl.bufferSubData(0, 0, new DataView(new ArrayBuffer(16)), 3, 4);
  assert.equal(probe.gl.bufferDataStoreBytes, 1036);
  assert.equal(probe.gl.bufferDataBytes, 12);
  assert.equal(probe.gl.bufferSubDataBytes, 28);
  assert.equal(probe.gl.bufferSubDataCalls, 2);
});

test('frame observations are bounded, ordered and reset between phases', () => {
  const { probe, frame } = fixture();
  probe.beginPhase();
  for (let i = 0; i < 9000; i++) frame(i);
  assert.equal(probe.frames.length, 8192);
  const samples = probe.frameSamples();
  assert.equal(samples[0].timestamp, 808);
  assert.equal(samples.at(-1).timestamp, 8999);
  frame(8999);
  assert.equal(probe.frameCount, 9000); // Multiple callbacks at one RAF timestamp merge.
  probe.beginPhase();
  assert.equal(probe.frames.length, 0);
  assert.equal(probe.frameCount, 0);
  assert.equal(probe.gl.draws, 0);
});

test('focus and visibility interruptions stay rejected even after foreground recovery', () => {
  const { probe, document, emit } = fixture();
  emit('blur'); // Warmup does not contaminate a later phase.
  assert.equal(probe.admission.blur, 0);
  probe.beginPhase();
  emit('blur');
  document.visibilityState = 'hidden';
  emit('visibilitychange');
  document.visibilityState = 'visible';
  emit('visibilitychange');
  assert.equal(probe.admission.blur, 1);
  assert.equal(probe.admission.hidden, 1);
  probe.beginPhase();
  assert.equal(probe.admission.blur, 0);
  assert.equal(probe.admission.hidden, 0);
});

test('combined admission diagnostics require exact opt-in and a supported combined engine', () => {
  const enabled = { VIMMER_COMBINED_ADMISSION_DIAG: '1' };
  assert.equal(combinedAdmissionDiagnostic({}, 'safari', true), undefined);
  assert.equal(combinedAdmissionDiagnostic(enabled, 'safari', true), 'safari-transition');
  assert.equal(combinedAdmissionDiagnostic(enabled, 'firefox-stock', true), 'firefox-setup');
  for (const value of ['', '0', 'true']) {
    assert.throws(
      () => combinedAdmissionDiagnostic({ VIMMER_COMBINED_ADMISSION_DIAG: value }, 'safari', true),
      /unset or 1/,
    );
  }
  assert.throws(() => combinedAdmissionDiagnostic(enabled, 'safari', false), /require VIMMER_COMBINED_TRIAL/);
  assert.throws(() => combinedAdmissionDiagnostic(enabled, 'chrome', true), /require firefox-stock or safari/);
  const { probe, events } = fixture();
  assert.equal(probe.admissionDiagnostic, undefined);
  assert(!events.get('keydown')?.some(({ options }) => options?.capture)); // Fixture paste is not a diagnostic.
  assert(!events.has('keyup') && !events.has('focus'));
});

test('admission trace is passive, allowlisted and survives phase resets and rejected cuts', () => {
  const { probe, document, events, emit } = fixture({ admissionDiagnostic: 'safari-transition' });
  const diagnostic = probe.admissionDiagnostic;
  const canvas = { tagName: 'CANVAS', id: 'do-not-record' };
  document.activeElement = canvas;
  diagnostic.checkpoint('follow:end');
  probe.beginPhase();
  assert(events.get('keydown')[0].options.capture && events.get('keydown')[0].options.passive);
  const key = {
    target: canvas,
    isTrusted: true,
    repeat: false,
    altKey: false,
    ctrlKey: false,
    metaKey: false,
    shiftKey: true,
    key: 'do-not-record',
  };
  emit('keydown', { ...key, code: 'KeyV' });
  emit('keydown', { ...key, code: 'KeyJ' });
  emit('keyup', { ...key, code: 'Backslash' });
  document.activeElement = { tagName: 'INPUT', value: 'do-not-record' };
  document.focused = false;
  emit('blur', { target: canvas });
  document.visibilityState = 'hidden';
  emit('visibilitychange', { target: document });
  diagnostic.checkpoint('inspect:entry', () => ({
    public: {
      mode: 'canvas',
      cell: ['2', '1'],
      half: [0, 1],
      moving: true,
      recording: false,
      replaying: true,
      fullmap: true,
      extra: 'do-not-record',
    },
    map_framing: 'follow',
  }));
  diagnostic.checkpoint('unavailable', () => {
    throw new Error('do-not-record');
  });
  const serialized = JSON.stringify(diagnostic.trace());
  assert(!serialized.includes('do-not-record'));
  const { entries, clock, dropped } = JSON.parse(serialized);
  assert.equal(clock, 'performance.now()');
  assert.equal(dropped, 0);
  assert.deepEqual(
    entries.map(e => [e.ms, e.type]),
    [
      [1, 'checkpoint'],
      [2, 'keydown'],
      [3, 'keyup'],
      [4, 'blur'],
      [5, 'visibilitychange'],
      [6, 'checkpoint'],
      [7, 'checkpoint'],
    ],
  );
  assert.deepEqual(entries[1], {
    ms: 2,
    type: 'keydown',
    focused: true,
    visibility: 'visible',
    active: 'canvas',
    target: 'canvas',
    code: 'KeyJ',
    repeat: false,
    trusted: true,
    alt: false,
    ctrl: false,
    meta: false,
    shift: true,
  });
  assert.equal(entries[2].code, 'Backslash');
  assert.deepEqual(entries[5], {
    ms: 6,
    type: 'checkpoint',
    focused: false,
    visibility: 'hidden',
    active: 'other',
    label: 'inspect:entry',
    public: {
      mode: 'canvas',
      cell: ['2', '1'],
      half: [0, 1],
      moving: true,
      recording: false,
      replaying: true,
      fullmap: true,
      map_framing: 'follow',
    },
  });
  assert.equal(entries[6].publicUnavailable, true);
  assert.equal(probe.admission.blur, 1);
  assert.equal(probe.admission.hidden, 1);
});

test('admission trace retains a bounded chronological tail', () => {
  const { probe, emit } = fixture({ admissionDiagnostic: 'firefox-setup' });
  for (let i = 0; i < 70; i++) emit('focus', { target: null });
  const { entries, dropped } = probe.admissionDiagnostic.trace();
  assert.equal(dropped, 6);
  assert.equal(entries.length, 64);
  assert.equal(entries[0].ms, 7);
  assert.equal(entries.at(-1).ms, 70);
});
