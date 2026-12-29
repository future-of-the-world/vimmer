import assert from 'node:assert/strict';
import { test } from 'node:test';
import { attributeUploads } from '../experiments/upload-attribution.mjs';

function fixture() {
  const report = { passed: true, assets: { wasmSha256: 'a'.repeat(64), jsSha256: 'b'.repeat(64) }, phases: {} };
  const captures = {};
  for (const framing of ['follow', 'inspect']) {
    const name = `dense-active-${framing}`;
    const stages = [
      ['fullmap_terrain', 2, 200],
      ['fullmap_ink', 4, 400],
      ['fullmap_tip', 4, 40],
      ['fullmap_dynamic', 2, 20],
      ['an_unrelated_stage', 2, 40],
    ].map(([stage, meshes, payload_bytes]) => ({ name: stage, meshes, payload_bytes }));
    const rust = { public: { fullmap: true, replaying: true }, map_framing: framing, view: {}, stages };
    report.phases[name] = {
      before: { rust },
      after: { rust: structuredClone(rust), runtimeErrors: [] },
      rafCallbackWall: { count: 2 },
      uploadMiBPerCallback: 800 / 2 / 2 ** 20,
    };
    captures[name] = {
      admission: { blur: 0, hidden: 0 },
      frameCount: 2,
      frames: [{}, {}],
      gl: { bufferDataBytes: 100, bufferSubDataBytes: 700, bufferDataStoreBytes: 1500 },
    };
  }
  return { report, captures, raw: captures['dense-active-follow'], reportPhase: report.phases['dense-active-follow'] };
}

test('attributes CPU layer payload and separates submitted bytes from stores', () => {
  const { report, captures } = fixture();
  const p = attributeUploads(report, captures).phases['dense-active-follow'];
  assert.deepEqual(p.api, {
    submittedBytes: 800,
    bufferDataBytes: 100,
    bufferSubDataBytes: 700,
    bufferDataStoreBytes: 1500,
  });
  assert.deepEqual(p.cpuMesh, {
    terrain: { meshes: 2, payloadBytes: 200 },
    settledInk: { meshes: 4, payloadBytes: 400 },
    tip: { meshes: 4, payloadBytes: 40 },
    dynamic: { meshes: 2, payloadBytes: 20 },
    otherRecordedBytes: 40,
    totalBytes: 700,
  });
  assert.equal(p.apiMinusCpuMeshBytes, 100);
});

test('rejects failed, unfocused, mismatched and incomplete observations', () => {
  for (const [mutate, message] of [
    [
      f => {
        f.report.passed = false;
      },
      /failed closeout/,
    ],
    [
      f => {
        f.raw.admission.hidden++;
      },
      /hidden/,
    ],
    [
      f => {
        f.raw.frames.pop();
      },
      /complete nonempty/,
    ],
    [
      f => {
        f.reportPhase.rafCallbackWall.count++;
      },
      /callback mismatch/,
    ],
    [
      f => {
        f.raw.gl.bufferDataBytes++;
      },
      /payload mismatch/,
    ],
    [
      f => {
        f.reportPhase.after.rust.view = { logical: [640, 480] };
      },
      /logical/,
    ],
    [
      f => {
        f.reportPhase.after.rust.stages.pop();
        f.reportPhase.after.rust.stages.pop();
      },
      /Missing fullmap_dynamic/,
    ],
  ]) {
    const f = fixture();
    mutate(f);
    assert.throws(() => attributeUploads(f.report, f.captures), message);
  }
});

test('does not clamp the signed API-minus-mesh boundary difference', () => {
  const { report, captures, reportPhase } = fixture();
  reportPhase.after.rust.stages[0].payload_bytes += 150;
  assert.equal(attributeUploads(report, captures).phases['dense-active-follow'].apiMinusCpuMeshBytes, -50);
});
