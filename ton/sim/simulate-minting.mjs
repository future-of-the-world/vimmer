// Runs one long synthetic-load scenario and writes its report.
//
//   node simulate-minting.mjs [--days 365] [--rate 100] [--wallets 40]
//   node simulate-minting.mjs --distributed --seconds 60 --per-second 30 --network mainnet
//     [--network bundled|mainnet|testnet] [--adversarial 0|1] [--sample 1000]
//     [--mix default|light] [--out ../../artifacts]
//
// The scenario mirrors the opt-in year test: steady traffic with policy
// changes, a Validator rotation, two outages and periodic monitor pings.
import assert from 'node:assert/strict';
import { mkdirSync, writeFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { toNano, Cell } from '@ton/core';
import { simulate, verifyFinal } from './mint-simulation.mjs';
import { bundledConfig, liveConfig } from './network-fees.mjs';

const args = Object.fromEntries(
  process.argv
    .slice(2)
    .flatMap((x, i, arr) =>
      x.startsWith('--') ? [[x.slice(2), arr[i + 1]?.startsWith('--') ? true : arr[i + 1]]] : [],
    ),
);
const distributed = !!args.distributed;
const perSecond = args['per-second'] == null ? undefined : Number(args['per-second']);
if (perSecond != null && (!args.seconds || !(Number(args.seconds) > 0)))
  throw Error('Use --seconds for a constant-rate run');
const days = args.seconds ? Number(args.seconds) / 86400 : Number(args.days ?? 365),
  rate = Number(args.rate ?? 100),
  wallets = Number(args.wallets ?? 40);
const adversarial = args.adversarial == null ? perSecond == null : args.adversarial !== '0',
  sample = Number(args.sample ?? 1000);
// The light mix keeps a year of load tractable: 70% dots, no packed verticals.
const share =
  perSecond != null && !args.mix
    ? { dot: 0.6, small: 0.3, medium: 0.1 }
    : args.mix === 'light'
      ? { dot: 0.7, small: 0.2, medium: 0.09, large: 0.01 }
      : undefined;
const out = fileURLToPath(new URL(args.out ?? '../../artifacts', import.meta.url));
const artifacts = fileURLToPath(new URL('../../artifacts/', import.meta.url));
const config =
  args.network && args.network !== 'bundled'
    ? Cell.fromBase64(liveConfig(args.network, { cacheDir: artifacts }).boc)
    : bundledConfig;
const json = v => JSON.stringify(v, (_k, x) => (typeof x === 'bigint' ? x.toString() : x), 1);
const tons = n => `${(Number(n) / 1e9).toFixed(4)} TON`;

const t0 = Date.now();
const run = await simulate({
  name: `${distributed ? 'distributed-' : ''}${perSecond == null ? '' : perSecond + 'ps-'}${args.network ?? 'bundled'}-${days}d-${rate}pd${args.mix ? '-' + args.mix : ''}`,
  days,
  perSecond,
  distributed,
  rate,
  wallets,
  config,
  adversarial,
  share,
  sampleEvery: sample,
  checkEveryDays: 7,
  policyChanges: [{ day: 120, newPrice: toNano('0.25') }],
  rotations: [{ day: 200, release: 43 }],
  outages: [
    { day: 80, hours: 2 },
    { day: 300, hours: 3 },
  ],
  probes: [50, 150, 250, 350],
});
const verify = await verifyFinal(run.ctx, { sample: 500 });
const r = run.report;
console.log(r.registration, json(r.observation));
mkdirSync(out, { recursive: true });
writeFileSync(`${out}/sim-${r.name}.json`, json({ ...r, verify }));
const unexpected = Object.keys(r.aborted).filter(
  k => !['validator:Check exit ', 'controller:MintPrice exit 416'].some(a => k.startsWith(a)),
);
console.log(
  `[${r.name}] ${days} days at ${perSecond == null ? rate + ' mints/day' : perSecond + ' mints/s'} offered, ${r.sim.blocks} blocks, ${r.sim.txs} transactions, ${((Date.now() - t0) / 1000).toFixed(0)} s wall`,
);
console.log(
  `requested ${r.originals}, offered ${r.offered}, minted ${r.minted}, rejected ${r.rejected} ${JSON.stringify(r.rejectCodes)}, declined ${r.declined}, expired+retried ${r.expired ?? 0}, abandoned ${r.dropped}, open ${r.openAtEnd}, untracked ${r.untrackedRequests.length}`,
);
console.log(
  `fees ${tons(r.sim.fees)}, treasury ${tons(r.treasuryPaid)}, gas-limited blocks ${r.sim.limitedBlocks}, deferred ${r.sim.deferred}, unfit ${r.sim.unfit.length}`,
);
const dec = x => `${x.slice(0, -2)}.${x.slice(-2)}`;
console.log(
  `gas/mint ${r.gas.total}; single-shard bound ${dec(r.gas.singleShardMintsPerBlock)}/block (${dec(r.gas.singleShardMintsPerDay)}/day), controller bound ${dec(r.gas.controllerMintsPerBlock)}/block (${dec(r.gas.controllerMintsPerDay)}/day); observed p50 ${r.gas.observedP50MintsPerBlock} p99 ${r.gas.observedP99MintsPerBlock} peak ${r.gas.observedPeakMintsPerBlock}; hops median ${r.gas.medianHops} max ${r.gas.maxHops}`,
);
for (const [cls, c] of Object.entries(r.byClass))
  console.log(
    `  ${cls.padEnd(10)} ${String(c.bytes).padStart(6)} B  gas ${c.gas.padStart(10)}  fees ${tons(c.fees)}  txs ${c.txs}  hops ${c.hops}`,
  );
for (const [role, v] of Object.entries(r.final.roles))
  console.log(`  ${role.padEnd(11)} ${tons(v.balance).padStart(12)}  ${v.state}  ${v.bytes} B`);
console.log(
  `end: escrow ${tons(r.final.escrow)}, validator pool ${tons(r.final.pool.coins)}, pages ${r.final.pages}, items ${r.final.items}, recovery pings ${r.recovery.pings}, late settlements ${r.recovery.lateSettlements}`,
);
console.log(
  `verified ${verify.verified}/${verify.minted} items; collection ${verify.collection.bytes} B; largest page ${verify.maxPage.bytes} B (limit ${verify.pageLimit})`,
);
console.log(`aborted classes ${JSON.stringify(r.aborted)}; unexpected errors ${r.unexpectedErrors.length}`);
assert.deepEqual(unexpected, [], 'unexpected aborted transaction classes');
assert.deepEqual(r.unexpectedErrors, [], 'undeliverable messages');
assert.equal(r.openAtEnd, 0);
assert.equal(r.final.escrow, 0n);
assert.equal(r.untrackedRequests.length, 0);
console.log(`report: ${out}/sim-${r.name}.json`);
