// Synthetic-load scenarios for the mint contracts. The default run keeps
// every scenario short enough for `npm test` and writes each report under
// artifacts/; VIMMER_SIM_LONG=1 adds a full simulated year and
// VIMMER_SIM_SCALE stretches the short scenarios. Scenarios assume mainnet
// block limits (the bundled config at the live version, which the first test
// checks against live mainnet); the load-step test itself runs both networks.
import test from 'node:test';
import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';
import { writeFileSync, mkdirSync } from 'node:fs';
import { Cell, toNano } from '@ton/core';
import { simulate, verifyFinal, probePageCapacity, DAY_BLOCKS, HOUR_BLOCKS } from './mint-simulation.mjs';
import {
  bundledConfig,
  economicConfig,
  liveConfig,
  liveGlobalVersion,
  diffConfigs,
  describeConfig,
  maxAccountStateBytes,
} from './network-fees.mjs';
import { chainConfig } from './chain.mjs';

const LONG = process.env.VIMMER_SIM_LONG === '1';
const SCALE = Number(process.env.VIMMER_SIM_SCALE ?? 1);
const artifacts = fileURLToPath(new URL('../../artifacts/', import.meta.url));
const json = v => JSON.stringify(v, (_k, x) => (typeof x === 'bigint' ? x.toString() : x), 1);
const tons = n => `${(Number(n) / 1e9).toFixed(4)} TON`;

function summarize(t, r, extra = {}) {
  const g = r.gas;
  mkdirSync(artifacts, { recursive: true });
  writeFileSync(`${artifacts}/sim-${r.name}.json`, json({ ...r, verify: extra.verify ?? null }));
  t.diagnostic(
    `[${r.name}] requested ${r.originals}, offered ${r.offered}, minted ${r.minted}, abandoned ${r.dropped}, rejected ${r.rejected} ${JSON.stringify(r.rejectCodes)}, declined ${r.declined}, expired+retried ${r.expired ?? 0}, open ${r.openAtEnd}; ` +
      `${r.sim.txs} txs, fees ${tons(r.sim.fees)}, treasury ${tons(r.treasuryPaid)}, ${r.sim.limitedBlocks} gas-limited blocks, ${r.sim.deferred} deferred deliveries, ${r.sim.wallMs} ms`,
  );
  const dec = x => `${x.slice(0, -2)}.${x.slice(-2)}`;
  t.diagnostic(
    `[${r.name}] gas/mint ${g.total} (controller ${g.controller}, collection ${g.collection}); bounds: single shard ${dec(g.singleShardMintsPerBlock)}/block = ${dec(g.singleShardMintsPerDay)}/day, controller-only ${dec(g.controllerMintsPerBlock)}/block = ${dec(g.controllerMintsPerDay)}/day; ` +
      `observed mints/block p50 ${g.observedP50MintsPerBlock} p99 ${g.observedP99MintsPerBlock} peak ${g.observedPeakMintsPerBlock}; hops median ${g.medianHops} max ${g.maxHops}`,
  );
  for (const [cls, c] of Object.entries(r.byClass))
    t.diagnostic(
      `[${r.name}] ${cls.padEnd(10)} ${String(c.bytes).padStart(6)} B  gas ${c.gas.padStart(10)} (validator ${c.validatorGas})  fees ${tons(c.fees)}  txs ${c.txs}  hops ${c.hops}`,
    );
  const roles = r.final.roles;
  t.diagnostic(
    `[${r.name}] end balances: ${Object.entries(roles)
      .map(([k, v]) => `${k} ${tons(v.balance)} (${v.bytes} B)`)
      .join(', ')}; pages ${r.final.pages}, items ${r.final.items}; validator pool ${tons(r.final.pool.coins)}`,
  );
  if (extra.verify)
    t.diagnostic(
      `[${r.name}] verified ${extra.verify.verified}/${extra.verify.minted} items, min item balance ${tons(extra.verify.minItemBalance ?? 0)}, collection ${extra.verify.collection.bytes} B, largest page ${extra.verify.maxPage.bytes} B`,
    );
  t.diagnostic(`[${r.name}] aborted classes ${JSON.stringify(r.aborted)}`);
  if (r.growth?.length)
    t.diagnostic(
      `[${r.name}] collection growth: ${r.growth.map(x => `${x.minted}:${x.bytes}B/${x.pages}p`).join(' ')}`,
    );
  return r;
}

function expectClean(t, { report }, { allowedAborted = [] } = {}) {
  const unexpected = Object.keys(report.aborted).filter(k => !allowedAborted.some(a => k.startsWith(a)));
  if (report.openInController)
    t.diagnostic('controller still holds a request the tracker settled: ' + JSON.stringify(report.openInController));
  if (report.untrackedRequests.length)
    t.diagnostic(`untracked controller requests: ${report.untrackedRequests.join(',')}`);
  assert.deepEqual(unexpected, [], 'unexpected aborted transaction classes');
  assert.deepEqual(report.unexpectedErrors, [], 'undeliverable messages');
  assert.equal(report.openAtEnd, 0, 'every admitted request settles');
  assert.equal(report.final.escrow, 0n, 'no escrow left');
  assert.equal(report.untrackedRequests.length, 0, 'every Controller request is tracked');
  assert.equal(report.openInController, null, 'no settled request remains in the Controller');
  for (const [role, v] of Object.entries(report.final.roles)) {
    assert.equal(v.state, 'active', `${role} stays active`);
    assert.equal(v.due, 0n, `${role} has no storage debt`);
    assert.ok(v.bytes <= maxAccountStateBytes, `${role} within the account state limit`);
  }
}

test('the default sandbox config runs at the live version with mainnet economics; testnet differs where it does', async t => {
  const bundled = economicConfig(bundledConfig),
    suite = economicConfig(chainConfig('bundled'));
  t.diagnostic(describeConfig(bundledConfig, { label: 'bundled @ton/sandbox as shipped' }));
  t.diagnostic(describeConfig(chainConfig('bundled'), { label: 'suite default: bundled at the live version' }));
  assert.ok(bundled.block.gas.soft > 0 && bundled.storage.length > 0 && bundled.gas.values[0] > 0);
  assert.equal(suite.global.version, liveGlobalVersion.mainnet, 'suite default is raised to the live version');
  for (const network of ['testnet', 'mainnet']) {
    const root = Cell.fromBase64(liveConfig(network).boc),
      e = economicConfig(root);
    t.diagnostic(describeConfig(root, { label: `live ${network}` }));
    for (const line of diffConfigs(chainConfig('bundled'), root))
      t.diagnostic(`  ${network} vs suite default: ${line}`);
    assert.equal(
      e.global.version,
      liveGlobalVersion[network],
      `${network} moved to a new global version; update liveGlobalVersion`,
    );
    assert.ok(e.block.gas.soft > 0 && e.block.bytes.soft > 0, `${network} block limits`);
    assert.ok(e.storage.at(-1).cell > 0, `${network} storage prices`);
  }
  const testnet = economicConfig(Cell.fromBase64(liveConfig('testnet').boc)),
    mainnet = economicConfig(Cell.fromBase64(liveConfig('mainnet').boc));
  assert.equal(mainnet.block.gas.soft, 1000000, 'mainnet block gas soft limit');
  assert.equal(testnet.block.gas.soft, 100000, 'testnet block gas soft limit is one tenth of mainnet');
});

test('steady mixed minting settles every request under mainnet limits', async t => {
  const days = 0.25 * SCALE;
  const run = await simulate({ name: 'steady', days, rate: 300, wallets: 20, sampleEvery: 50 });
  summarize(t, run.report, { verify: await verifyFinal(run.ctx) });
  expectClean(t, run);
  assert.equal(run.report.rejected, 0);
  assert.equal(run.report.declined, 0);
  assert.equal(
    run.report.minted + run.report.dropped,
    run.report.originals,
    'every requested drawing minted or abandoned after retries',
  );
  assert.ok(run.report.minted > 0);
});

test('bursts queue behind heavy validations and expire in wallets like on a congested shard', async t => {
  const days = 0.25 * SCALE;
  const run = await simulate({ name: 'burst', days, rate: 200, burst: 40, bursts: 3, wallets: 30 });
  summarize(t, run.report, { verify: await verifyFinal(run.ctx) });
  expectClean(t, run);
  assert.equal(run.report.rejected, 0);
  assert.equal(run.report.declined, 0);
  assert.equal(run.report.minted, run.report.originals);
  assert.ok(run.report.sim.deferred > 0, 'burst deliveries wait for later blocks');
});

test('adversarial traffic, policy changes, rotation, drain and an outage all settle without loss', async t => {
  const days = 0.25 * SCALE;
  const events = [];
  const run = await simulate({
    name: 'adversarial',
    days,
    rate: 300,
    wallets: 25,
    adversarial: true,
    policyChanges: [{ day: days * 0.3, newPrice: toNano('0.3') }],
    rotations: [{ day: days * 0.5, release: 43 }],
    drain: { from: days * 0.7, to: days * 0.8 },
    outages: [{ day: days * 0.6, hours: 0.5 }],
    onEvent: (type, block) => events.push(`${type}@${block}`),
  });
  t.diagnostic(`[adversarial] events ${events.join(', ')}`);
  summarize(t, run.report, { verify: await verifyFinal(run.ctx) });
  expectClean(t, run, { allowedAborted: ['validator:Check exit ', 'controller:MintPrice exit 416'] });
  assert.ok(run.report.rejected > 0, 'duplicates and invalid drawings are refunded');
  assert.ok(run.report.declined > 0, 'stale quotes are declined');
});

test('an idle year of storage rent leaves every service active and still mints', async t => {
  const probes = Array.from({ length: 12 }, (_, i) => (i + 1) * 30);
  const run = await simulate({
    name: 'idle-year',
    days: 365,
    rate: 0,
    wallets: 3,
    probes,
    finalMints: 2,
    share: { dot: 1 },
    checkEveryDays: 30,
  });
  summarize(t, run.report, { verify: await verifyFinal(run.ctx) });
  expectClean(t, run);
  assert.equal(run.report.minted, 2);
  const first = run.report.series[0],
    last = run.report.series.at(-1);
  // Twelve monitor pings of 0.05 TON each fund a year of storage and gas.
  for (const role of ['controller', 'pricing', 'validator', 'collection']) {
    const paid = 12n * toNano('0.05') - (last.roles[role].balance - first.roles[role].balance);
    t.diagnostic(
      `[idle-year] ${role}: ${tons(first.roles[role].balance)} -> ${tons(last.roles[role].balance)}; storage and gas for a year about ${tons(paid)}`,
    );
  }
});

test('load steps find the sustained throughput ceiling under mainnet and testnet block limits', async t => {
  const steps = { mainnet: [0.5, 1, 2, 4, 6], testnet: [0.05, 0.2, 0.5, 1] };
  for (const [label, plateaus] of Object.entries(steps)) {
    const config = Cell.fromBase64(liveConfig(label).boc);
    const hours = (plateaus.length * (HOUR_BLOCKS / 8)) / HOUR_BLOCKS;
    const run = await simulate({
      name: `saturate-${label}`,
      config,
      days: hours / 24,
      ramp: { plateaus },
      wallets: 80,
      share: { dot: 0.6, small: 0.3, medium: 0.1 },
      checkEveryDays: 0,
    });
    const { report } = run;
    const span = Math.round(HOUR_BLOCKS / 8);
    // Settled and refused per step from the per-block tally.
    const tally = plateaus.map(lambda => ({ lambda, offered: 0, minted: 0, rejected: 0, declined: 0 }));
    for (const [block, b] of run.ctx.tracker.perBlock.entries()) {
      const x = tally[Math.min(plateaus.length - 1, Math.floor(Number(block) / span))];
      x.minted += b.minted;
      x.rejected += b.rejected;
      x.declined += b.declined;
    }
    const offeredPer = plateaus.map(() => 0);
    for (const m of run.ctx.tracker.mints.values())
      if (m.sent < span * plateaus.length) offeredPer[Math.min(plateaus.length - 1, Math.floor(m.sent / span))]++;
    for (const [i, x] of tally.entries()) x.offered = offeredPer[i];
    for (const x of tally)
      t.diagnostic(
        `[saturate-${label}] offered ${x.lambda} mints/block: ${x.offered} requested, ${x.minted} minted, ${x.rejected} refused (${((100 * x.rejected) / Math.max(1, x.offered)).toFixed(1)}%), ${x.declined} declined; sustained about ${(x.minted / span).toFixed(2)}/block = ${Math.round((x.minted / span) * DAY_BLOCKS)}/day`,
      );
    const unfit = {};
    for (const u of report.sim.unfit) {
      const k = `${u.op} ${u.gas} gas`;
      unfit[k] = (unfit[k] ?? 0) + 1;
    }
    t.diagnostic(
      `[saturate-${label}] transactions no ${label} block can carry (gas > hard ${report.sim.gasHardLimit}): ${JSON.stringify(unfit)}; gas-limited blocks ${report.sim.limitedBlocks}; recovery pings ${report.recovery.pings}`,
    );
    summarize(t, report);
    expectClean(t, run, {
      allowedAborted: [
        'collection:ReportIssue exit 412',
        'validator:Check exit ',
        'controller:MintPrice exit 41',
        'controller:MintPrice exit 416',
        'pricing:MintQuote exit ',
        'controller:Recover exit ',
      ],
    });
    assert.ok(report.minted > 0);
    if (label === 'mainnet') assert.equal(report.sim.unfit.length, 0, 'every mint transaction fits a mainnet block');
    else
      assert.ok(
        report.sim.unfit.some(u => u.op === 'Check'),
        'small drawings cannot be validated in a testnet block',
      );
  }
});

test('registry pages hold a few hundred entries on chain, not PAGE_SIZE', async t => {
  for (const kind of ['drawings', 'names']) {
    const p = await probePageCapacity({ kind, upTo: 1000, step: 250 });
    t.diagnostic(
      `[page capacity] ${kind}: ${p.samples
        .filter(x => x.bytes)
        .map(x => `${x.entries}:${x.bytes}B/${x.cells}c`)
        .join(
          ' ',
        )}; ${p.bytesPerEntry} B/entry, fits about ${p.capacityEntries} entries under ${maxAccountStateBytes} B; write gas ${p.firstGas} -> ${p.lastGas}; PAGE_SIZE is ${p.pageSize}`,
    );
    assert.ok(p.bytesPerEntry > 0 && p.capacityEntries < p.pageSize, `${kind} page cannot reach PAGE_SIZE on chain`);
    assert.ok(
      p.samples.some(x => x.bytes > maxAccountStateBytes),
      `${kind} page exceeds the state limit well before PAGE_SIZE`,
    );
  }
});

test('long synthetic year under steady load', { skip: LONG ? false : 'set VIMMER_SIM_LONG=1' }, async t => {
  const days = Number(process.env.VIMMER_SIM_DAYS ?? 365),
    rate = Number(process.env.VIMMER_SIM_RATE ?? 100);
  const run = await simulate({
    name: 'year',
    days,
    rate,
    wallets: 40,
    sampleEvery: 1000,
    checkEveryDays: 7,
    adversarial: true,
    policyChanges: [{ day: 120, newPrice: toNano('0.25') }],
    rotations: [{ day: 200, release: 43 }],
    outages: [
      { day: 80, hours: 2 },
      { day: 300, hours: 3 },
    ],
    probes: [50, 150, 250, 350],
  });
  const verify = await verifyFinal(run.ctx, { sample: 500 });
  summarize(t, run.report, { verify });
  expectClean(t, run, { allowedAborted: ['validator:Check exit ', 'controller:MintPrice exit 416'] });
  mkdirSync(artifacts, { recursive: true });
  writeFileSync(`${artifacts}/sim-year-${rate}pd.json`, json({ ...run.report, verify }));
});
