import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { analyzeCombinedBlock, combinedTrialSelection } from '../experiments/combined-perf.mjs';

const follow = 'dense-active-follow',
  inspect = 'dense-active-inspect';
const phase = (run, name = follow) => run.report.phases[name];
const stage = (run, name) => phase(run).after.rust.stages.find(s => s.name === name);

function setSubmittedBytes(run, name, bytesPerCallback) {
  const raw = run.captures[name];
  const submitted = raw.frameCount * bytesPerCallback;
  raw.gl = { bufferDataBytes: 100, bufferSubDataBytes: submitted - 100, bufferDataStoreBytes: submitted * 4 };
  phase(run, name).uploadMiBPerCallback = bytesPerCallback / 2 ** 20;
}

function block() {
  return [
    ['R', 'reference'],
    ['C', 'compact'],
    ['R', 'compact'],
    ['C', 'reference'],
  ].map(([liveArm, gridTrial], i) => {
    const candidate = liveArm === 'C',
      compact = gridTrial === 'compact';
    const report = {
      name: 'chrome',
      version: '157.0',
      assets: { jsSha256: 'a'.repeat(64), wasmSha256: 'b'.repeat(64) },
      passed: true,
      combinedTrial: true,
      frozenReplay: false,
      scenario: 'long',
      liveArm,
      gridTrial,
      measurement: { activeMs: 8000, inspectMs: 3000, gpuTimers: false },
      view: { css: [960, 640], backing: [1920, 1280], dpr: 2 },
      phases: {},
      denseFixture: {
        setupSha256: 'c'.repeat(64),
        replaySha256: 'd'.repeat(64),
        cell: ['42', '30'],
        half: [0, 0],
        ink: { edges: 20_321, tips: 127, spawn: true, shifted_phases: 2, edge_slots: 28_672 + i, tip_slots: 420 },
      },
    };
    const captures = {};
    const run = { directory: `${liveArm}-${gridTrial}`, report, captures };
    for (const name of [follow, inspect]) {
      const movingMap = name === follow;
      const callbacks = (movingMap ? 50 + i * 10 : 40) + 1;
      const requests = movingMap ? callbacks - 1 : 0; // Rust and probe boundaries need not match exactly.
      const before = {
        compactGrid: compact,
        runtimeErrors: [],
        live: {
          enabled: candidate,
          fault: null,
          references: 10,
          candidates: 10,
          hits: 9,
          resident_bytes: movingMap && candidate ? 87_576 : 0,
          max_output_bytes: candidate ? 329_216 : 0,
        },
        rust: {
          view: {
            logical: [960, 640],
            physical: [1920, 1280],
            camera_area: [960, 640],
            msaa_samples: 4,
            scale_factor: 2,
          },
          public: { fullmap: true, replaying: true, mode: 'canvas' },
          map_framing: movingMap ? 'follow' : 'inspect',
          map_builder: 'split_lean',
          map_view: { pitch: 9.05, settled_segments: 18_000, center: [i / 10, 0], origin: ['42', '30'] },
          public_ink_inventory: { ...report.denseFixture.ink },
        },
      };
      const after = structuredClone(before);
      if (movingMap) after.rust.map_view.center[0] += 0.25;
      after.audio = ['running'];
      after.nonzeroAudio = 8;
      after.live[candidate ? 'candidates' : 'references'] += requests;
      if (candidate) after.live.hits += requests;
      after.rust.stages = [
        ['fullmap_sample', requests, 0, 0, requests * (candidate ? 0.25 : 4)],
        ['fullmap_terrain', requests, requests, requests * (compact ? 21_000 : 2_250_000), 0],
        ['fullmap_ink', requests, 2 * requests, 2 * requests * 2_300_000, 0],
        ['fullmap_tip', callbacks, 2 * callbacks, 200 * callbacks, 0],
        ['fullmap_dynamic', callbacks, callbacks, 20 * callbacks, 0],
      ].map(([name, calls, meshes, payload_bytes, total_ms]) => ({ name, calls, meshes, payload_bytes, total_ms }));
      captures[name] = {
        frameCount: callbacks,
        admission: { blur: 0, hidden: 0 },
        frames: Array.from({ length: callbacks }, (_, j) => ({
          timestamp: j * 16 + (j === callbacks - 1 ? 55 : 0),
          cpuMs: j === callbacks - 1 ? 51 : 4,
        })),
      };
      report.phases[name] = { before, after, rafCallbackWall: { count: callbacks } };
      setSubmittedBytes(run, name, movingMap ? (compact ? 4_600_000 : 6_800_000) : 22_000);
    }
    return run;
  });
}

test('combinedTrialSelection explicitly enables only simultaneous timing arms and preserves standalone scenarios', () => {
  for (const [env, liveArm, gridTrial, combinedTrial] of [
    [{}, undefined, undefined, false],
    [{ VIMMER_LIVE_SAMPLER: 'C' }, 'C', undefined, false],
    [{ VIMMER_CANVAS_GRID: 'pixels' }, undefined, 'pixels', false],
    [{ VIMMER_CANVAS_GRID: 'compact' }, undefined, 'compact', false],
    [{ VIMMER_COMBINED_TRIAL: '1', VIMMER_LIVE_SAMPLER: 'R', VIMMER_CANVAS_GRID: 'reference' }, 'R', 'reference', true],
  ])
    assert.deepEqual(combinedTrialSelection(env), { liveArm, gridTrial, combinedTrial });
  for (const [env, expected] of [
    [{ VIMMER_COMBINED_TRIAL: 'true' }, /unset or 1/],
    [{ VIMMER_COMBINED_TRIAL: '1' }, /requires both/],
    [{ VIMMER_COMBINED_TRIAL: '1', VIMMER_LIVE_SAMPLER: 'R' }, /requires both/],
    [{ VIMMER_COMBINED_TRIAL: '1', VIMMER_CANVAS_GRID: 'reference' }, /requires both/],
    [{ VIMMER_COMBINED_TRIAL: '1', VIMMER_CANVAS_GRID: 'pixels' }, /requires both/],
    [{ VIMMER_LIVE_SAMPLER: 'R', VIMMER_CANVAS_GRID: 'compact' }, /without VIMMER_COMBINED_TRIAL/],
    [{ VIMMER_LIVE_SAMPLER: 'R', VIMMER_CANVAS_GRID: 'pixels' }, /pixels with live/],
    [{ VIMMER_COMBINED_TRIAL: '1', VIMMER_LIVE_SAMPLER: 'C', VIMMER_CANVAS_GRID: 'pixels' }, /pixels with live/],
  ])
    assert.throws(() => combinedTrialSelection(env), expected);
});

test('analyzeCombinedBlock normalizes raw payload by callbacks and Rust work by requests or mutations, in either order', () => {
  for (const runs of [block(), block().reverse()]) {
    const result = analyzeCombinedBlock(runs);
    assert.equal(result.passed, true, result.reason);
    assert.equal(result.status, 'passed');
    assert.deepEqual(
      result.runs.map(run => run.directory),
      runs.map(run => run.directory),
    );
    assert.deepEqual(
      result.gates.map(g => [g.metric, g.ratio, g.maximumRatio]),
      [
        ['settledBytesPerMutation', 1, 1.03],
        ['sampleMsPerRequest', 0.25 / 4, 0.8],
        ['sampleMsPerRequest', 0.25 / 4, 0.8],
        ['terrainBytesPerMutation', 21_000 / 2_250_000, 0.05],
        ['submittedWebGLBytesPerCallback', 4_600_000 / 6_800_000, 0.75],
        ['terrainBytesPerMutation', 21_000 / 2_250_000, 0.05],
        ['submittedWebGLBytesPerCallback', 4_600_000 / 6_800_000, 0.75],
      ],
    );
    const raw = result.runs.find(run => run.directory === 'R-reference').phases;
    assert.equal(raw.follow.sampleRequests, 50);
    assert.equal(raw.follow.submittedWebGLBytes, 51 * 6_800_000);
    assert.deepEqual(raw.follow.callbackWallMs, { count: 51, p95: 4, p99: 51, over50: 1 });
    assert.deepEqual(raw.follow.rafIntervalMs, { count: 50, p95: 16, p99: 71, over50: 1 });
    assert.equal(raw.inspect.sampleMsPerRequest, null);
    assert.equal(raw.inspect.settledBytesPerMutation, null);
    assert.equal(raw.inspect.submittedWebGLBytesPerCallback, 22_000);
  }
});

test('analyzeCombinedBlock fails nonpassing contrasts independently instead of pooling arms', () => {
  const runs = block();
  const sample = stage(runs[1], 'fullmap_sample');
  sample.total_ms = 3.3 * sample.calls; // Only C/compact misses its sampler comparison.
  const settled = stage(runs[2], 'fullmap_ink');
  settled.payload_bytes = settled.meshes * 2_370_000;
  setSubmittedBytes(runs[2], follow, 5_200_000); // Only R/compact misses its WebGL comparison.
  const result = analyzeCombinedBlock(runs);
  assert.equal(result.status, 'failed', result.reason);
  assert.equal(result.passed, false);
  assert.deepEqual(
    result.gates.filter(g => !g.passed).map(g => g.contrast),
    ['max/min across all arms', 'C/R at compact', 'compact/reference at R'],
  );
});

test('analyzeCombinedBlock accepts exact gate endpoints', () => {
  const runs = block();
  const sample = stage(runs[1], 'fullmap_sample');
  sample.total_ms = 3.2 * sample.calls;
  const settled = stage(runs[2], 'fullmap_ink');
  settled.payload_bytes = settled.meshes * 2_369_000;
  setSubmittedBytes(runs[2], follow, 5_100_000);
  const result = analyzeCombinedBlock(runs);
  assert.equal(result.passed, true, result.reason);
});

test('analyzeCombinedBlock rejects incomplete or unmatched evidence and violations of the live admission controls', () => {
  for (const [mutate, expected] of [
    [r => r.pop(), /four-run block/],
    [
      r => {
        r[1] = r[0];
      },
      /Duplicate arm/,
    ],
    [
      r => {
        r[0].report.passed = false;
      },
      /failed closeout/,
    ],
    [
      r => {
        r[0].report.combinedTrial = false;
      },
      /combined trial/,
    ],
    [
      r => {
        r[0].report.frozenReplay = true;
      },
      /exclude frozen replay/,
    ],
    [
      r => {
        r[0].report.name = 'safari';
      },
      /unmatched name/,
    ],
    [
      r => {
        r[0].report.version = '158';
      },
      /unmatched version/,
    ],
    [
      r => {
        r[0].report.assets.jsSha256 = 'e'.repeat(64);
      },
      /unmatched assets/,
    ],
    [
      r => {
        r[0].report.assets.wasmSha256 = 'e'.repeat(64);
      },
      /unmatched assets/,
    ],
    [
      r => {
        r[0].report.measurement.activeMs++;
      },
      /unmatched measurement/,
    ],
    [
      r => {
        r[0].report.measurement.activeMs = 7999;
      },
      /Invalid measurement/,
    ],
    [
      r => {
        r[0].report.denseFixture.setupSha256 = 'e'.repeat(64);
      },
      /unmatched denseFixture/,
    ],
    [
      r => {
        phase(r[0]).after.rust.public_ink_inventory.tips++;
      },
      /Public ink differs/,
    ],
    [
      r => {
        phase(r[0]).after.rust.map_view.pitch += 0.1;
      },
      /pitch changed/,
    ],
    [
      r => {
        phase(r[0], inspect).after.rust.map_view.center[0]++;
      },
      /Inspect projection was not fixed/,
    ],
    [
      r => {
        phase(r[0]).after.rust.view.msaa_samples++;
      },
      /msaa_samples/,
    ],
    [
      r => {
        r[0].captures[follow].admission.blur++;
      },
      /blur/,
    ],
    [
      r => {
        r[0].captures[follow].frames.pop();
      },
      /complete nonempty/,
    ],
    [
      r => {
        delete r[0].captures[inspect];
      },
      /Missing dense-active-inspect/,
    ],
    [
      r => {
        r[0].captures[follow].gl.bufferSubDataBytes++;
      },
      /submitted payload mismatch/,
    ],
    [
      r => {
        phase(r[0]).before.compactGrid = null;
      },
      /Wrong grid switch/,
    ],
    [
      r => {
        phase(r[0], inspect).before.live.enabled = true;
      },
      /Wrong live sampler/,
    ],
    [
      r => {
        phase(r[1]).after.live.references++;
      },
      /fallbacks/,
    ],
    [
      r => {
        phase(r[1]).after.live.fault = 'ordering';
      },
      /Sampler fault/,
    ],
    [
      r => {
        phase(r[1]).after.live.hits -= 30;
      },
      /Warm Follow/,
    ],
    [
      r => {
        stage(r[1], 'fullmap_terrain').payload_bytes *= 2;
      },
      /Terrain payload/,
    ],
    [
      r => {
        stage(r[0], 'fullmap_ink').meshes--;
      },
      /Unmatched terrain/,
    ],
    [
      r => {
        phase(r[0], inspect).after.rust.stages[0].calls++;
      },
      /Inspect made sampler requests/,
    ],
    [
      r => {
        phase(r[0], inspect).after.rust.stages[2].meshes++;
      },
      /Inspect mutated fullmap_ink/,
    ],
    [
      r => {
        phase(r[1], inspect).before.live.resident_bytes = 87_576;
      },
      /Inspect retained sampler banks/,
    ],
  ]) {
    const runs = block();
    mutate(runs);
    const result = analyzeCombinedBlock(runs);
    assert.equal(result.status, 'rejected', `Expected rejection for ${expected}`);
    assert.match(result.reason, expected);
  }
});

test('combined-perf CLI returns structured results and sets exit status for passed, failed and rejected blocks', async t => {
  const cli = fileURLToPath(new URL('../experiments/combined-perf.mjs', import.meta.url));
  const runCli = (dirs, expectedExit) => {
    const { status, stdout, stderr } = spawnSync(process.execPath, [cli, ...dirs], { encoding: 'utf8' });
    assert.equal(status, expectedExit, stderr || stdout);
    return JSON.parse(stdout);
  };
  const rejected = runCli([], 1);
  assert.equal(rejected.passed, false);
  assert.equal(rejected.status, 'rejected');
  assert.match(rejected.reason, /one engine\/block/);

  const output = fileURLToPath(new URL('../../../target/perf-combined/', import.meta.url));
  await mkdir(output, { recursive: true });
  const temp = await mkdtemp(path.join(output, 'cli-test-'));
  t.after(() => rm(temp, { recursive: true, force: true }));
  const runs = block();
  const writeJson = (dir, file, data) => writeFile(path.join(dir, `${file}.json`), JSON.stringify(data));
  const dirs = await Promise.all(
    runs.map(async ({ directory, report, captures }) => {
      const dir = path.join(temp, directory);
      await mkdir(dir);
      await writeJson(dir, 'results', report);
      for (const [name, capture] of Object.entries(captures)) await writeJson(dir, name, capture);
      return dir;
    }),
  );
  assert.equal(runCli(dirs, 0).status, 'passed');
  const sample = stage(runs[1], 'fullmap_sample');
  sample.total_ms = sample.calls * 5;
  await writeJson(dirs[1], 'results', runs[1].report);
  assert.equal(runCli(dirs, 1).status, 'failed');
});
