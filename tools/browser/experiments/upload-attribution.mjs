// Reconcile existing perf-closeout captures without rerunning the browser.
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import path from 'node:path';
import { pathToFileURL } from 'node:url';

const phaseNames = ['dense-active-follow', 'dense-active-inspect'];
const fullmapStages = {
  terrain: 'fullmap_terrain',
  settledInk: 'fullmap_ink',
  tip: 'fullmap_tip',
  dynamic: 'fullmap_dynamic',
};
const uint = n => {
  assert(Number.isSafeInteger(n) && n >= 0, `Invalid counter: ${n}`);
  return n;
};
const sum = values => uint(values.reduce((a, b) => a + uint(b), 0));

export function attributeUploads(report, captures) {
  assert.equal(report.passed, true, 'Reject a failed closeout run');
  for (const name of ['jsSha256', 'wasmSha256']) assert.match(report.assets?.[name], /^[0-9a-f]{64}$/);
  const phases = Object.fromEntries(
    phaseNames.map(name => {
      const phase = report.phases?.[name];
      const raw = captures[name];
      assert(phase && raw, `Missing ${name} report or capture`);
      assert.deepEqual(raw.admission, { blur: 0, hidden: 0 });
      assert.deepEqual(phase.after.runtimeErrors, []);
      const { before, after } = phase;
      const framing = name === 'dense-active-follow' ? 'follow' : 'inspect';
      assert.deepEqual(before.rust.view, after.rust.view);
      for (const snapshot of [before.rust, after.rust]) {
        assert(snapshot.public.fullmap && snapshot.public.replaying && snapshot.map_framing === framing);
      }
      const callbacks = uint(raw.frameCount);
      assert(callbacks > 0 && callbacks === raw.frames.length, 'Expected a complete nonempty callback trace');
      assert.equal(callbacks, phase.rafCallbackWall.count, 'Report/capture callback mismatch');
      const gl = raw.gl;
      const submitted = sum([gl.bufferDataBytes, gl.bufferSubDataBytes]);
      const stores = uint(gl.bufferDataStoreBytes);
      assert(stores >= gl.bufferDataBytes, 'Store size excludes part of typed bufferData');
      assert(
        Math.abs(phase.uploadMiBPerCallback - submitted / callbacks / 2 ** 20) < 1e-9,
        'Report/capture submitted payload mismatch',
      );

      const stages = after.rust.stages;
      assert.equal(stages.length, new Set(stages.map(s => s.name)).size, 'Duplicate mesh stage');
      const categories = Object.entries(fullmapStages).map(([layer, stage]) => {
        const s = stages.find(s => s.name === stage);
        assert(s, `Missing ${stage}`);
        return [layer, { meshes: uint(s.meshes), payloadBytes: uint(s.payload_bytes) }];
      });
      const byLayer = Object.fromEntries(categories);
      const recorded = sum(stages.map(s => s.payload_bytes));
      const otherRecorded = recorded - sum(categories.map(([, s]) => s.payloadBytes));
      return [
        name,
        {
          view: after.rust.view,
          callbacks,
          api: {
            submittedBytes: submitted,
            bufferDataBytes: gl.bufferDataBytes,
            bufferSubDataBytes: gl.bufferSubDataBytes,
            bufferDataStoreBytes: stores,
          },
          cpuMesh: { ...byLayer, otherRecordedBytes: otherRecorded, totalBytes: recorded },
          // Different surfaces (mesh mutations vs all WebGL writes), not a category
          // of API traffic or evidence that these writes are associated one-to-one.
          apiMinusCpuMeshBytes: submitted - recorded,
        },
      ];
    }),
  );
  return { browser: report.name, version: report.version, arm: report.liveArm ?? null, assets: report.assets, phases };
}

async function main(directories) {
  assert(
    directories.length > 0,
    'Usage: node tools/browser/experiments/upload-attribution.mjs <closeout-directory> ...',
  );
  const readJson = async file => JSON.parse(await readFile(file, 'utf8'));
  const results = [];
  for (const directory of directories) {
    const report = await readJson(path.join(directory, 'results.json'));
    const captures = Object.fromEntries(
      await Promise.all(phaseNames.map(async name => [name, await readJson(path.join(directory, `${name}.json`))])),
    );
    results.push({ directory, ...attributeUploads(report, captures) });
  }
  console.log(JSON.stringify(results, null, 2));
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  await main(process.argv.slice(2));
}
