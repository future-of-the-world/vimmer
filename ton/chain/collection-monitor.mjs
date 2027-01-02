import { Cell, Dictionary } from '@ton/core';
import { approvedService } from '../protocol/contract-releases.mjs';
import { tonNetwork } from '../protocol/network.mjs';
import { readTargets } from '../protocol/mint-pricing.mjs';

export function getterValues(stack) {
  return stack.map(([type, v]) =>
    type === 'num' ? (v.startsWith('-') ? -BigInt(v.slice(1)) : BigInt(v)) : Cell.fromBase64(v.bytes),
  );
}

// Config 18 is a direct dictionary of StoragePrices. Only basechain
// accounts are monitored. Keep the whole schedule for unpaid intervals.
function prices(cell) {
  const entries = cell.beginParse().loadDictDirect(Dictionary.Keys.Uint(32), {
    parse(s) {
      if (s.loadUint(8) !== 0xcc) throw Error('Invalid storage price');
      const since = s.loadUint(32),
        bit = s.loadUintBig(64),
        cell = s.loadUintBig(64);
      s.skip(128); // masterchain rates
      s.endParse();
      return { since, bit, cell };
    },
  });
  return entries.values().sort((a, b) => a.since - b.since);
}

const estimate = (engine, input) =>
  JSON.parse(
    engine.account_health(JSON.stringify(input, (_, v) => (typeof v === 'bigint' ? String(v) : v))),
    (key, v) => (/Nano$|^(cells|bits|lastTransactionLt)$/.test(key) ? BigInt(v) : v),
  );

export function accountHealth(engine, cell, address, role, schedule, now, worker, details) {
  const result = estimate(engine, {
    cell: cell.toBoc().toString('base64'),
    address: address.toRawString(),
    role,
    schedule,
    now,
    worker: worker && { ...worker, parent: worker.parent.toRawString() },
    details: !!details,
  });
  if (result.status === 'active' && !approvedService(role, result.hash))
    throw Error('Unexpected ' + role + ' code hash');
  if (details) {
    details.data = result.data;
    delete result.data;
  }
  return result;
}

// Pin all reads, including route discovery, to one masterchain block. This
// is an RPC snapshot, not an independent proof of the returned chain state.
export async function monitor(
  network,
  { engine, fetcher = fetch, apiKey, wait = ms => new Promise(resolve => setTimeout(resolve, ms)) } = {},
) {
  const { origin, testOnly } = tonNetwork(network);
  const format = address => address.toString({ testOnly, bounceable: false });
  let next = 0;
  async function read(path, params = {}) {
    const post = path === 'runGetMethod';
    const now = Date.now();
    const delay = next - now;
    if (delay > 0) await wait(delay);
    next = Date.now() + (apiKey ? 110 : 1100);
    const url = new URL((path === 'transactions' ? '/api/v3/' : '/api/v2/') + path, origin);
    if (!post) url.search = new URLSearchParams(params);
    const res = await fetcher(url, {
      redirect: 'manual',
      signal: AbortSignal.timeout(15000),
      headers: { ...(apiKey ? { 'X-API-Key': apiKey } : {}), ...(post ? { 'Content-Type': 'application/json' } : {}) },
      ...(post ? { method: 'POST', body: JSON.stringify(params) } : {}),
    });
    if (!res.ok) throw Error(`Monitoring ${path} HTTP ${res.status}`);
    const reply = await res.json();
    if (path === 'transactions') return reply;
    if (reply.ok !== true || !reply.result) throw Error('Monitoring unavailable: ' + path);
    return reply.result;
  }
  const { last } = await read('getMasterchainInfo');
  const { workchain, shard, seqno } = last;
  if (workchain !== -1 || !Number.isSafeInteger(seqno) || seqno <= 0) throw Error('Invalid masterchain block');
  const { id, gen_utime: time } = await read('getBlockHeader', { workchain, shard, seqno });
  if (id.seqno !== seqno || id.root_hash !== last.root_hash || !Number.isSafeInteger(time) || time <= 0) {
    throw Error('Inconsistent monitoring block');
  }
  const { config } = await read('getConfigParam', { param: 18, seqno });
  const schedule = prices(Cell.fromBase64(config.bytes));
  const rate = schedule.findLast(p => p.since <= time);
  if (!rate) throw Error('Missing active storage price');
  const block = { network, seqno, time, rate };
  function reprice(info) {
    return estimate(engine, { info, schedule, now: time });
  }
  async function health(address, role, worker, details) {
    const { bytes } = await read('getShardAccountCell', { address: address.toRawString(), seqno });
    return accountHealth(engine, Cell.fromBase64(bytes), address, role, schedule, time, worker, details);
  }
  async function getter(address, method, stack = []) {
    const result = await read('runGetMethod', { address: address.toRawString(), method, stack, seqno });
    if (![0, 1].includes(result.exit_code)) throw Error('Monitoring getter failed: ' + method);
    return getterValues(result.stack);
  }
  async function claimRoot(parent, key) {
    const result = await read('runGetMethod', {
      address: parent.toRawString(),
      method: 'locate',
      stack: [['num', key.toString()]],
      seqno,
    });
    if (![0, 1].includes(result.exit_code) || result.stack.length !== 3 || result.stack[2][0] !== 'num')
      throw Error('Missing storage binding');
    const generation = BigInt(result.stack[2][1]);
    const [type, data] = result.stack[1];
    if (['null', 'tvm.null'].includes(type) && generation === 0n) return null;
    if (generation <= 0n || !['slice', 'cell'].includes(type)) throw Error('Invalid storage binding');
    return { generation, address: Cell.fromBase64(data.bytes).beginParse().loadAddress() };
  }
  async function capacity(address, known) {
    const validator = known ?? (await health(address, 'validator'));
    const report = { block, address: format(address), health: validator };
    if (validator.status !== 'active') return report;
    const [active, maxJobs, reservedCells, cellBudget, oldest, expires] = await getter(address, 'get_capacity');
    const [slot, count, workerReserveNano, funded, retired] = await getter(address, 'get_pool');
    if (
      count < 0n ||
      count > 3n ||
      slot !== BigInt(validator.slot) ||
      workerReserveNano !== validator.workerEarmarkNano ||
      active !== BigInt(validator.active) ||
      reservedCells !== BigInt(validator.reservedCells)
    ) {
      throw Error('Inconsistent Validator snapshot');
    }
    const workers = [];
    for (let i = 1n; i <= count; i++) {
      const [cell] = await getter(address, 'get_worker', [['num', String(i)]]);
      const child = cell.beginParse().loadAddress();
      const worker = { slot: Number(i), parent: address, hash: validator.hash };
      workers.push({
        slot: i,
        address: format(child),
        funded: !!(funded & (1n << (i - 1n))),
        health: await health(child, 'validator', worker),
      });
    }
    return {
      ...report,
      slot,
      retired: retired !== 0n,
      workerReserveNano,
      workers,
      active,
      maxJobs,
      reservedCells,
      cellBudget,
      oldestJob: oldest || null,
      expiresAt: expires ? new Date(Number(expires) * 1000).toISOString() : null,
    };
  }
  async function collectionStatus(address) {
    const accounts = { collection: await health(address, 'collection') };
    const report = { block, address: format(address), health: accounts };
    if (accounts.collection.status !== 'active') return report;
    const [issuer] = await getter(address, 'get_mint_controller');
    const controller = issuer.beginParse().loadAddress();
    accounts.controller = await health(controller, 'controller');
    report.controller = format(controller);
    if (accounts.controller.status !== 'active') return report;
    const [route, admin, pricer, validator, collection, draining] = await getter(controller, 'get_config');
    if (!collection.beginParse().loadAddress().equals(address)) throw Error('Controller for wrong collection');
    const pricing = pricer.beginParse().loadAddress(),
      primary = validator.beginParse().loadAddress();
    Object.assign(report, {
      route,
      admin: format(admin.beginParse().loadAddress()),
      draining: draining !== 0n,
      pricing: format(pricing),
      validator: format(primary),
    });
    accounts.validator = await health(primary, 'validator');
    if (accounts.validator.slot) throw Error('Expected primary Validator');
    accounts.pricing = await health(pricing, 'pricing');
    if (accounts.pricing.status !== 'active') return report;
    const [revision, treasury, mintFeeNano, paused, reserveNano, storageUnitNano, years, allocation, targets] =
      await getter(pricing, 'get_quote');
    const [itemCodeCells] = await getter(address, 'get_item_cells');
    const split = allocation.beginParse();
    const fundingNano = Object.fromEntries(
      ['collection', 'controller', 'validator', 'workers', 'pricing', 'drawings', 'names'].map(key => [
        key,
        split.loadCoins(),
      ]),
    );
    return {
      ...report,
      revision,
      treasury: format(treasury.beginParse().loadAddress()),
      mintFeeNano,
      reserveNano,
      storageUnitNano,
      years,
      itemCodeCells,
      fundingNano,
      targets: targets ? readTargets(targets) : null,
      paused: paused !== 0n,
    };
  }
  const history = (account, lt, limit) =>
    read('transactions', {
      account,
      start_lt: String(BigInt(lt) + 1n),
      sort: 'asc',
      limit: String(limit),
    });
  async function account(address) {
    const { bytes } = await read('getShardAccountCell', { address: address.toRawString(), seqno });
    return Cell.fromBase64(bytes);
  }
  return { block, health, collectionStatus, capacity, history, getter, reprice, account, schedule, claimRoot };
}
