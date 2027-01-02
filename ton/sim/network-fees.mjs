// Economic and capacity parameters of a TON network config that bound the
// mint contracts: per-block gas and bytes, per-transaction gas, storage prices, the
// global version an emulator must support, and raw gas fields for diffing.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdirSync, readFileSync, statSync, writeFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { Dictionary, Cell } from '@ton/core';
import { defaultConfig } from '@ton/sandbox';

export const bundledConfig = Cell.fromBase64(defaultConfig);
export const bundledConfigSeqno = 92871331;
// Single-shard timing model, not a TON guarantee. Sample: basechain
// 120393505..120495046, 101541 intervals in 40687 seconds (~401 ms).
export const blockTime = 0.4;
// Testnet can upgrade before mainnet. Keep the bundled baseline on mainnet
// economics and protocol, and require an explicit review of each network bump.
export const liveGlobalVersion = Object.freeze({ mainnet: 18, testnet: 19 });
export const configCacheDir = fileURLToPath(new URL('../../artifacts/', import.meta.url));

// The configuration cell maps parameter numbers to bare values. Neither the
// bundled snapshot nor getConfigAll includes the ConfigParamV1 number prefix.
const dict = root => Dictionary.loadDirect(Dictionary.Keys.Int(32), Dictionary.Values.Cell(), root);
const param = (root, id) => dict(root).get(id)?.beginParse() ?? null;

const storagePrices = cell =>
  [
    ...Dictionary.loadDirect(
      Dictionary.Keys.Uint(32),
      {
        parse(s) {
          if (s.loadUint(8) !== 0xcc) throw Error('Invalid storage price');
          const since = s.loadUint(32),
            bit = s.loadUintBig(64),
            cell = s.loadUintBig(64);
          s.skip(128); // masterchain rates
          s.endParse();
          return { since, bit, cell };
        },
      },
      cell,
    ).values(),
  ].sort((a, b) => a.since - b.since);

// Fixed-width gas fields: tag, then 64-bit values and a trailing byte.
const gasFields = s => {
  const tag = s.loadUint(8),
    values = [];
  while (s.remainingBits >= 64) values.push(s.loadUintBig(64));
  return { tag, values, tail: s.remainingBits };
};

const limit = s => ({ underload: s.loadUint(32), soft: s.loadUint(32), hard: s.loadUint(32) });

export function economicConfig(root) {
  const out = {};
  const p8 = param(root, 8);
  if (p8) {
    assert.equal(p8.loadUint(8), 0xc4, 'global version tag');
    out.global = { version: p8.loadUint(32), capabilities: p8.loadUintBig(64) };
  }
  const p18 = dict(root).get(18);
  if (p18) out.storage = storagePrices(p18);
  const p20 = param(root, 20);
  if (p20) {
    // gas_price, gas_limit, then special/credit/block/flat/freeze/delete fields.
    out.gas = gasFields(p20);
  }
  const p21 = param(root, 21);
  if (p21) out.gasLimits = gasFields(p21);
  // Parameter 22 is masterchain only. All mint contracts use workchain 0.
  const p23 = param(root, 23);
  if (p23) {
    // block_limits#5d then bytes, gas and lt, each block_limit_size#c3.
    assert.equal(p23.loadUint(8), 0x5d, 'block limits tag');
    const group = () => {
      assert.equal(p23.loadUint(8), 0xc3, 'block limit size tag');
      return limit(p23);
    };
    out.block = { bytes: group(), gas: group(), lt: group() };
    if (p23.remainingBits >= 104) out.block.collateral = group();
  }
  const p43 = param(root, 43);
  if (p43) {
    assert.equal(p43.loadUint(8), 2, 'size limits tag');
    // Skip message bits/cells, library cells, VM depth and external message
    // bytes/depth. max_ext_msg_size (65,535 bytes) is not an account limit.
    p43.skip(32 * 3 + 16 + 32 + 16);
    out.maxAccountCells = p43.loadUint(32);
  }
  const forward = id => {
    const p = param(root, id);
    return p ? gasFields(p) : null;
  };
  out.forwardBase = forward(40);
  out.forwardMaster = forward(41);
  return out;
}

export function cellTreeSize(cell) {
  // Validator accounting: every cell costs its data plus a 32-byte hash.
  const seen = new Set();
  let bytes = 0,
    cells = 0,
    bits = 0;
  const walk = c => {
    const key = c.hash().toString('hex');
    if (seen.has(key)) return;
    seen.add(key);
    cells++;
    bits += c.bits.length;
    bytes += Math.ceil(c.bits.length / 8) + 32;
    c.refs.forEach(walk);
  };
  walk(cell);
  return { bytes, cells, bits };
}

export function accountStateSize(contract) {
  const state = contract.account?.account?.storage?.state;
  if (state?.type !== 'active') return { bytes: 0, cells: 0, bits: 0 };
  const code = cellTreeSize(state.state.code),
    data = cellTreeSize(state.state.data);
  return { bytes: code.bytes + data.bytes, cells: code.cells + data.cells, bits: code.bits + data.bits };
}

// Live public configuration only. Emulation and signing never leave the
// process. A copy fetched within the last hour is reused so the suite's runs
// agree; otherwise it is fetched again and a failure is an error, because a
// stale copy is not the actual network. VIMMER_TON_OFFLINE=1 accepts the
// cached copy when there is no network.
export function liveConfig(
  network,
  { cacheDir = configCacheDir, ttl = 3600_000, offline = process.env.VIMMER_TON_OFFLINE === '1' } = {},
) {
  assert(['mainnet', 'testnet'].includes(network), 'network');
  const cache = cacheDir && `${cacheDir}/config-${network}.json`;
  const read = () => JSON.parse(readFileSync(cache, 'utf8'));
  const cached = () => {
    try {
      return statSync(cache).mtimeMs;
    } catch {
      return 0;
    }
  };
  if (offline) {
    assert(cached(), `No cached ${network} configuration under ${cacheDir}; run once with network access`);
    return read();
  }
  if (cache && cached() && Date.now() - cached() < ttl) return read();
  const here = new URL('.', import.meta.url).pathname;
  for (let attempt = 1; attempt <= 2; attempt++) {
    try {
      const out = JSON.parse(
        execFileSync(process.execPath, [`${here}../gallery/wallet-live-config.mjs`, network], {
          encoding: 'utf8',
          stdio: ['ignore', 'pipe', 'ignore'],
        }),
      );
      const result = { network, fetched: new Date().toISOString(), ...out };
      if (cache) {
        mkdirSync(cacheDir, { recursive: true });
        writeFileSync(cache, JSON.stringify(result));
      }
      return result;
    } catch (error) {
      if (attempt === 2) {
        const age = cached()
          ? `the cached copy is ${Math.round((Date.now() - cached()) / 3600_000)} hours old; set VIMMER_TON_OFFLINE=1 to accept it`
          : 'there is no cached copy';
        throw new Error(
          `Could not fetch the live ${network} configuration from TON Center (${String(error.message ?? error)
            .split('\n')[0]
            .slice(0, 160)}); ${age}`,
        );
      }
    }
  }
}

const blockLine = b =>
  `gas soft ${b.gas.soft} hard ${b.gas.hard}; bytes soft ${b.bytes.soft} hard ${b.bytes.hard}; lt soft ${b.lt.soft}`;

export function describeConfig(root, { label } = {}) {
  const e = economicConfig(root);
  const lines = [`== ${label} ==`];
  if (e.global) lines.push(`global version ${e.global.version} capabilities 0x${e.global.capabilities.toString(16)}`);
  if (e.storage)
    for (const p of e.storage) lines.push(`storage since ${p.since}: bit ${p.bit} cell ${p.cell} nanotons/second`);
  if (e.gas)
    lines.push(
      `gas p20 #${e.gas.tag.toString(16)}: price ${e.gas.values[0]} per-tx limit ${e.gas.values[1]} [${e.gas.values.join(',')}]`,
    );
  if (e.gasLimits) lines.push(`gas limits p21 #${e.gasLimits.tag.toString(16)}: [${e.gasLimits.values.join(',')}]`);
  if (e.block) lines.push(`basechain block p23: ${blockLine(e.block)}`);
  for (const [name, f] of [
    ['forward p40', e.forwardBase],
    ['forward p41', e.forwardMaster],
  ]) {
    if (f) lines.push(`${name} #${f.tag.toString(16)}: [${f.values.join(',')}]`);
  }
  return lines.join('\n');
}

export function diffConfigs(bundled, live) {
  const a = economicConfig(bundled),
    b = economicConfig(live),
    lines = [];
  const same = (x, y) =>
    JSON.stringify(x, (_k, v) => (typeof v === 'bigint' ? v.toString() : v)) ===
    JSON.stringify(y, (_k, v) => (typeof v === 'bigint' ? v.toString() : v));
  if (!same(a.global, b.global))
    lines.push(
      `global: bundled v${a.global?.version} vs live v${b.global?.version} (capabilities 0x${a.global?.capabilities.toString(16)} vs 0x${b.global?.capabilities.toString(16)})`,
    );
  if (!same(a.storage, b.storage))
    lines.push(
      `storage p18 differs: bundled has ${a.storage?.length} schedule(s) from ${a.storage?.map(p => p.since).join(',')}; live has ${b.storage?.length} from ${b.storage?.map(p => p.since).join(',')}; latest cell price ${a.storage?.at(-1)?.cell} vs ${b.storage?.at(-1)?.cell}`,
    );
  if (!same(a.gas, b.gas)) lines.push(`gas p20 differs: [${a.gas?.values.join(',')}] vs [${b.gas?.values.join(',')}]`);
  if (!same(a.gasLimits, b.gasLimits))
    lines.push(`gas limits p21 differ: [${a.gasLimits?.values.join(',')}] vs [${b.gasLimits?.values.join(',')}]`);
  if (!same(a.block, b.block))
    lines.push(`basechain block limits p23 differ: bundled ${blockLine(a.block)}; live ${blockLine(b.block)}`);
  if (!same(a.forwardBase, b.forwardBase)) lines.push('forward fees p40 differ');
  if (!same(a.forwardMaster, b.forwardMaster)) lines.push('forward fees p41 differ');
  if (!lines.length) lines.push('economic parameters identical');
  return lines;
}
