// Offline admission and factorial contrasts for one combined closeout block.
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import path from 'node:path';
import { pathToFileURL } from 'node:url';
import { validateView } from '../lib/perf-admission.mjs';
import { attributeUploads } from './upload-attribution.mjs';

const samplerArms = ['R', 'C'];
const gridArms = ['reference', 'compact'];
const phaseNames = ['dense-active-follow', 'dense-active-inspect'];
const sha256 = /^[0-9a-f]{64}$/;

export function combinedTrialSelection(env) {
  const { VIMMER_LIVE_SAMPLER: liveArm, VIMMER_CANVAS_GRID: gridTrial, VIMMER_COMBINED_TRIAL: flag } = env;
  assert(flag === undefined || flag === '1', 'VIMMER_COMBINED_TRIAL must be unset or 1');
  assert(liveArm === undefined || samplerArms.includes(liveArm), 'Expected VIMMER_LIVE_SAMPLER=R or C');
  assert(
    gridTrial === undefined || [...gridArms, 'pixels'].includes(gridTrial),
    'Expected VIMMER_CANVAS_GRID=reference, compact, or pixels',
  );
  const combinedTrial = flag === '1';
  assert(!(liveArm !== undefined && gridTrial === 'pixels'), 'Do not combine pixels with live sampling');
  if (combinedTrial) {
    assert(
      samplerArms.includes(liveArm) && gridArms.includes(gridTrial),
      'Combined trial requires both timing selectors',
    );
  } else {
    assert(
      liveArm === undefined || gridTrial === undefined,
      'Do not combine live experiments without VIMMER_COMBINED_TRIAL=1',
    );
  }
  return { liveArm, gridTrial, combinedTrial };
}

function uint(value, label) {
  assert(Number.isSafeInteger(value) && value >= 0, `Invalid ${label} counter`);
  return value;
}

function logicalInk({ edges, tips, shifted_phases, spawn }) {
  // Hash table capacities need not match across fresh sessions.
  assert.equal(typeof spawn, 'boolean', 'Missing public ink spawn flag');
  return {
    edges: uint(edges, 'public edges'),
    tips: uint(tips, 'public tips'),
    shifted_phases: uint(shifted_phases, 'public phase'),
    spawn,
  };
}

function stage(snapshot, name) {
  const result = snapshot.rust.stages.find(s => s.name === name);
  assert(result, `Missing ${name} stage`);
  return result;
}

function summarize(samples) {
  assert(
    samples.every(n => Number.isFinite(n) && n >= 0),
    'Invalid callback trace timing',
  );
  const sorted = [...samples].sort((a, b) => a - b);
  return {
    count: sorted.length,
    p95: sorted[Math.ceil(sorted.length * 0.95) - 1],
    p99: sorted[Math.ceil(sorted.length * 0.99) - 1],
    over50: sorted.filter(n => n > 50).length,
  };
}

function admitRun({ report, captures }) {
  const uploads = attributeUploads(report, captures);
  const { name, version, assets, liveArm, gridTrial, measurement, denseFixture } = report;
  assert.equal(report.combinedTrial, true, 'Expected a combined trial run');
  assert.equal(report.frozenReplay, false, 'Combined build must exclude frozen replay');
  assert.equal(report.scenario, 'long');
  assert(
    ['chrome', 'firefox-stock', 'safari'].includes(name) && typeof version === 'string' && version.length,
    'Missing supported engine/version identity',
  );
  assert(samplerArms.includes(liveArm) && gridArms.includes(gridTrial), 'Unknown combined arm');
  assert(
    Number.isFinite(measurement?.activeMs) &&
      measurement.activeMs >= 8000 &&
      measurement.activeMs <= 60_000 &&
      measurement.inspectMs === 3000 &&
      typeof measurement.gpuTimers === 'boolean',
    'Invalid measurement settings',
  );
  assert.match(denseFixture?.setupSha256, sha256);
  assert.match(denseFixture?.replaySha256, sha256);
  const { setupSha256, replaySha256, cell, half } = denseFixture;
  assert(
    Array.isArray(cell) &&
      cell.length === 2 &&
      cell.every(n => typeof n === 'string' && /^-?\d+$/.test(n)) &&
      Array.isArray(half) &&
      half.length === 2 &&
      half.every(n => n === 0 || n === 1),
    'Missing committed fixture endpoint',
  );
  const ink = logicalInk(denseFixture.ink);
  assert(ink.edges >= 15_000, 'Missing committed dense ink');
  const [followName] = phaseNames;
  const rustView = uploads.phases[followName].view;
  const pitch = report.phases[followName].after.rust.map_view?.pitch;
  validateView({ ...report.view, rust: rustView }, report.view?.dpr, '2');
  assert.deepEqual(report.view.backing, [1920, 1280]);
  assert.deepEqual(rustView.logical, [960, 640]);
  assert.deepEqual(rustView.camera_area, [960, 640]);
  assert.equal(rustView.scale_factor, 2);
  assert.equal(rustView.msaa_samples, 4, 'Expected 4x msaa_samples');
  assert(pitch >= 9 && pitch < 10, 'Expected wide view with grid visible');

  const phases = Object.fromEntries(
    phaseNames.map(phase => {
      const { before, after } = report.phases[phase];
      const raw = captures[phase];
      const framing = phase === followName ? 'follow' : 'inspect';
      const attributed = uploads.phases[phase];
      const {
        callbacks,
        api,
        cpuMesh: { terrain, settledInk },
      } = attributed;
      assert(callbacks >= 30 && callbacks <= 8192, `${phase}: invalid callback count`);
      for (const cut of [before, after]) {
        assert.deepEqual(cut.runtimeErrors, []);
        const { rust, live, compactGrid } = cut;
        assert.deepEqual(rust.view, rustView, 'Rendering view changed between cuts');
        assert.equal(rust.public.mode, 'canvas');
        assert.equal(rust.map_builder, 'split_lean');
        assert.equal(rust.map_view?.pitch, pitch, 'Projection pitch changed between cuts');
        assert(rust.map_view.settled_segments >= 10_000, 'Missing dense settled geometry');
        assert.deepEqual(logicalInk(rust.public_ink_inventory), ink, 'Public ink differs from committed fixture');
        assert.equal(compactGrid, gridTrial === 'compact', 'Wrong grid switch state');
        assert.equal(live?.enabled, liveArm === 'C', 'Wrong live sampler switch state');
        assert.equal(live.fault, null, 'Sampler fault');
      }

      const sample = stage(after, 'fullmap_sample');
      const requests = uint(sample.calls, 'sampler requests');
      const milliseconds = sample.total_ms;
      assert(Number.isFinite(milliseconds) && milliseconds >= 0, 'Invalid sampler total_ms');
      const submittedBytesPerCallback = api.submittedBytes / callbacks;
      if (framing === 'follow') {
        assert(requests > 30 && submittedBytesPerCallback > 2 ** 20, 'Dense Follow work not admitted');
        assert(
          terrain.meshes === requests && settledInk.meshes === 2 * requests && settledInk.payloadBytes > 0,
          'Unmatched terrain, sampling or settled mutation work',
        );
        const bytesPerTerrain = terrain.payloadBytes / terrain.meshes;
        assert(
          gridTrial === 'compact' ? bytesPerTerrain > 0 && bytesPerTerrain <= 28_968 : bytesPerTerrain > 1_000_000,
          'Terrain payload does not evidence the selected arm',
        );
        const delta = key => uint(uint(after.live[key], key) - uint(before.live[key], key), key);
        if (liveArm === 'C') {
          assert(delta('candidates') === requests && delta('references') === 0, 'Candidate sampler calls or fallbacks');
          const hits = delta('hits');
          assert(hits >= 0.8 * requests && hits <= requests, 'Warm Follow not admitted');
          assert.equal(after.live.resident_bytes, 87_576, 'Wrong Follow bank capacity');
          assert(uint(after.live.max_output_bytes, 'candidate output capacity') <= 5_604_880);
        } else {
          assert(delta('references') === requests && delta('candidates') === 0, 'Wrong reference sampler calls');
          assert.equal(after.live.resident_bytes, 0);
          assert(milliseconds > 0, 'Reference sample time must be positive');
        }
      } else {
        assert.deepEqual(before.rust.map_view, after.rust.map_view, 'Inspect projection was not fixed');
        assert.equal(requests, 0, 'Fixed Inspect made sampler requests');
        for (const layer of ['fullmap_terrain', 'fullmap_ink']) {
          const { calls, meshes, payload_bytes } = stage(after, layer);
          assert(calls === 0 && meshes === 0 && payload_bytes === 0, `Fixed Inspect mutated ${layer}`);
        }
        assert.equal(before.live.resident_bytes, 0, 'Fixed Inspect retained sampler banks');
        assert.deepEqual(after.live, before.live, 'Fixed Inspect changed sampler state');
        assert(
          after.audio?.includes('running') && after.nonzeroAudio > 0,
          'Existing Inspect audio control not admitted',
        );
      }
      const intervals = raw.frames.slice(1).map((f, i) => f.timestamp - raw.frames[i].timestamp);
      assert(
        intervals.every(n => n > 0),
        'RAF timestamps are not strictly increasing',
      );
      return [
        framing,
        {
          callbacks,
          sampleRequests: requests,
          sampleMs: milliseconds,
          sampleMsPerRequest: requests ? milliseconds / requests : null,
          terrain,
          terrainBytesPerMutation: terrain.meshes ? terrain.payloadBytes / terrain.meshes : null,
          settledInk,
          settledBytesPerMutation: settledInk.meshes ? settledInk.payloadBytes / settledInk.meshes : null,
          submittedWebGLBytes: api.submittedBytes,
          submittedWebGLBytesPerCallback: submittedBytesPerCallback,
          callbackWallMs: summarize(raw.frames.map(f => f.cpuMs)),
          rafIntervalMs: summarize(intervals),
        },
      ];
    }),
  );
  return {
    name,
    version,
    assets,
    view: { ...report.view, rust: rustView, pitch },
    measurement,
    denseFixture: { setupSha256, replaySha256, cell, half, ink },
    liveArm,
    gridTrial,
    phases,
  };
}

export function analyzeCombinedBlock(runs) {
  try {
    assert(runs.length === 4, 'Expected one four-run block');
    const admitted = runs.map((run, index) => {
      const directory = run.directory ?? `run ${index + 1}`;
      try {
        return { directory, ...admitRun(run) };
      } catch (error) {
        throw new Error(`${directory}: ${error.message}`, { cause: error });
      }
    });
    const first = admitted[0];
    const arms = new Map();
    for (const run of admitted) {
      const arm = `${run.liveArm}/${run.gridTrial}`;
      assert(!arms.has(arm), `Duplicate arm ${arm}`);
      arms.set(arm, run.phases.follow);
      for (const key of ['name', 'version', 'assets', 'view', 'measurement', 'denseFixture']) {
        assert.deepEqual(run[key], first[key], `${run.directory}: unmatched ${key}`);
      }
    }
    const { name, version, assets, view, measurement, denseFixture } = first;
    const gates = [];
    const gate = (metric, candidate, reference, maximumRatio, contrast) => {
      const ratio = candidate / reference;
      gates.push({ metric, contrast, candidate, reference, ratio, maximumRatio, passed: ratio <= maximumRatio });
    };
    const settled = [...arms.values()].map(phase => phase.settledBytesPerMutation);
    gate('settledBytesPerMutation', Math.max(...settled), Math.min(...settled), 1.03, 'max/min across all arms');
    for (const grid of gridArms) {
      gate(
        'sampleMsPerRequest',
        arms.get(`C/${grid}`).sampleMsPerRequest,
        arms.get(`R/${grid}`).sampleMsPerRequest,
        0.8,
        `C/R at ${grid}`,
      );
    }
    for (const sampler of samplerArms) {
      const compact = arms.get(`${sampler}/compact`),
        reference = arms.get(`${sampler}/reference`);
      for (const [metric, limit] of [
        ['terrainBytesPerMutation', 0.05],
        ['submittedWebGLBytesPerCallback', 0.75],
      ]) {
        gate(metric, compact[metric], reference[metric], limit, `compact/reference at ${sampler}`);
      }
    }
    const passed = gates.every(g => g.passed);
    return {
      status: passed ? 'passed' : 'failed',
      passed,
      name,
      version,
      assets,
      view,
      measurement,
      denseFixture,
      runs: admitted.map(({ directory, liveArm, gridTrial, phases }) => ({ directory, liveArm, gridTrial, phases })),
      gates,
    };
  } catch (error) {
    return { status: 'rejected', passed: false, reason: error.message };
  }
}

async function main(directories) {
  let result;
  try {
    assert(
      directories.length === 4,
      'Usage: node tools/browser/experiments/combined-perf.mjs <closeout-dir> <closeout-dir> <closeout-dir> <closeout-dir> (one engine/block)',
    );
    const runs = [];
    for (const directory of directories) {
      const readJson = async file => JSON.parse(await readFile(path.join(directory, file), 'utf8'));
      const report = await readJson('results.json');
      assert.equal(
        report.passed,
        true,
        `${directory}: failed closeout: ${report.failure ?? report.cleanup ?? 'no detail'}`,
      );
      const captures = Object.fromEntries(
        await Promise.all(phaseNames.map(async phase => [phase, await readJson(`${phase}.json`)])),
      );
      runs.push({ directory, report, captures });
    }
    result = analyzeCombinedBlock(runs);
  } catch (error) {
    result = { status: 'rejected', passed: false, reason: error.message };
  }
  console.log(JSON.stringify(result, null, 2));
  if (!result.passed) process.exitCode = 1;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  await main(process.argv.slice(2));
}
