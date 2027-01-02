// Block-level simulation of the deployed mint contracts under synthetic load.
//
// Messages produced in one block are delivered in the next, as on a single
// shard. Gas, estimated bytes and logical time can defer a delivery.
// Minters are real W5R1 wallets; every request carries a token so its
// lifecycle can be followed through Pricing, Controller, Validator,
// Collection, pages and Item without trusting message lineage.
import assert from 'node:assert/strict';
import { Blockchain, internal } from '@ton/sandbox';
import { Address, beginCell, contractAddress, external, SendMode, toNano } from '@ton/core';
import { internal as relaxedInternal } from '@ton/core';
import { WalletContractV5R1 } from '@ton/ton';
import { getSecureRandomBytes, keyPairFromSeed } from '@ton/crypto';
import { code } from '../cli/testnet.mjs';
import { submission, validatorData, validationAllowance, canvasBudget } from '../protocol/drawing-validator.mjs';
import { registrationPlan, registrationRecord, verifiedDirectory } from '../protocol/registration-plan.mjs';
import { claimPage } from '../protocol/claim-storage.mjs';
import { directoryHashes } from '../protocol/contract-releases.mjs';
import { lookup } from './registry-fixture.mjs';
import { registryData, authorize } from '../protocol/collection-registry.mjs';
import { controllerData } from '../protocol/mint-controller.mjs';
import { pricingData, policy, itemStorage } from '../protocol/mint-pricing.mjs';
import { actionAllowance } from '../protocol/client.mjs';
import { canvasEngine } from '../build/canvas-engine.mjs';
import { accountStateSize, blockTime, economicConfig } from './network-fees.mjs';
import { chainConfig } from './chain.mjs';

export const DAY = 86_400,
  DAY_BLOCKS = DAY / blockTime,
  HOUR_BLOCKS = 3600 / blockTime;
export const PAGE_SIZE = 16000,
  FIRST_BITS = 10;
export const OP = Object.freeze({
  MintQuote: 0x514d494e,
  AcceptQuote: 0x51554f54,
  MintPrice: 0x504d494e,
  Priced: 0x50524943,
  Check: 0x43484b21,
  Decision: 0x44454349,
  ReportIssue: 0x49534654,
  Issued: 0x444f4e49,
  Calculate: 0x46414354,
  Distribution: 0x53504c54,
  Rejected: 0x52454a32,
  Declined: 0x4d464149,
  Minted: 0x4d444f4e,
  Access: 0x50414745,
  Result: 0x50414744,
  Activate: 0x494e5354,
  Sealed: 0x53454144,
  Seal: 0x5345414c,
  ContinueScan: 0x5343414e,
  FundWorkers: 0x504f4f4c,
  SweepWorkers: 0x53574550,
  NextWorker: 0x4e455854,
  Closed: 0x434c5344,
  CloseWorker: 0x434c5345,
  Delegate: 0x5844454c,
  Report: 0x58444f4e,
  More: 0x4d4f5245,
  Uninstalled: 0x4e534541,
  Reconcile: 0x5245434e,
  Resume: 0x52534d45,
  Reclaim: 0x45585021,
  Pulse: 0x50554c53,
  Recover: 0x52435652,
  Policy: 0x504f4c59,
  Drain: 0x44524149,
  SetValidator: 0x56414c32,
  SetPricing: 0x50524953,
  Authorize: 0x4354524c,
  ExpireScan: 0x45585052,
});
const OP_NAME = Object.fromEntries(Object.entries(OP).map(([k, v]) => [v, k]));
const opcode = cell => (cell?.bits.length >= 32 ? cell.beginParse().preloadUint(32) : null);
// Slice positioned after a 32-bit operation tag.
const afterOp = cell => {
  const s = cell.beginParse();
  s.loadUint(32);
  return s;
};
const isAddress = a => a instanceof Address;

let compiled, enginePromise, routedCodes;
export async function directoryArtifacts() {
  routedCodes ??= Promise.all(Object.keys(directoryHashes).map(async name => [name, await code('mint/' + name)])).then(
    Object.fromEntries,
  );
  return routedCodes;
}
export async function mintArtifacts() {
  compiled ??= Promise.all(
    [
      'mint/item',
      'mint/collection',
      'mint/controller',
      'mint/validator',
      'mint/pricing',
      'mint/initializer',
      'mint/page',
    ].map(code),
  ).then(([item, registry, controller, validator, pricing, initializer, page]) => ({
    item,
    registry,
    controller,
    validator,
    pricing,
    initializer,
    page,
  }));
  enginePromise ??= Promise.resolve().then(() => canvasEngine());
  return { codes: await compiled, engine: await enginePromise };
}

// Deterministic random so a scenario can be replayed from its seed.
export function rng(seed) {
  let s = (BigInt(seed) || 1n) & 0xffffffffffffffffn;
  const next = () => {
    s ^= s << 13n;
    s &= 0xffffffffffffffffn;
    s ^= s >> 7n;
    s ^= s << 17n;
    s &= 0xffffffffffffffffn;
    return Number(s >> 11n) / 2 ** 53;
  };
  const poisson = lambda => {
    if (lambda <= 0) return 0;
    if (lambda > 30) {
      // normal approximation for saturated blocks
      const u = next() || 1e-12,
        v = next() || 1e-12;
      return Math.max(
        0,
        Math.round(lambda + Math.sqrt(lambda) * Math.sqrt(-2 * Math.log(u)) * Math.cos(2 * Math.PI * v)),
      );
    }
    const limit = Math.exp(-lambda);
    let k = 0,
      p = 1;
    do {
      k++;
      p *= next();
    } while (p > limit);
    return k - 1;
  };
  return { next, poisson, int: n => Math.floor(next() * n), pick: a => a[Math.floor(next() * a.length)] };
}

// Drawing classes cover the validator paths: a single dot, small and
// medium staircases the primary validates alone, a large staircase near the
// wallet message limit and packed verticals delegated to workers. Every
// drawing is unique and validated by the same engine the gallery uses before
// it is quoted. Dots need even coordinates and rows 1..254.
export function drawingClasses(engine) {
  const packed = hex => Buffer.from('564d4101' + hex, 'hex');
  // Index into stroke count, then two tail lengths: thousands of unique
  // programs per class without changing its size class.
  const stairs = (lo, span, i) =>
    engine.compile_vms(
      'kl'.repeat(lo + (i % span)) + 'jk' + 'l'.repeat(((i / span) | 0) % 60) + 'j'.repeat(((i / span / 60) | 0) % 60),
    );
  const make = {
    dot: i => Buffer.from([86, 77, 65, 1, 192, 128 + 2 * (i % 64), 1 + ((i >> 6) % 127)]),
    small: i => stairs(10, 90, i),
    medium: i => stairs(200, 200, i),
    large: i => stairs(4000, 80, i),
    verticals: i => {
      const head = 'fef9ff1f0200002a',
        body = 'aa'.repeat(8191),
        at = 2 * (i % 8191);
      const pair = ['ab', 'ba', 'a9', '9a', 'ac', 'ca', 'a8', '8a'][((i / 8191) | 0) % 8];
      return packed(head + body.slice(0, at) + pair + body.slice(at + 2));
    },
  };
  const classes = {
    dot: { share: 0.5 },
    small: { share: 0.2 },
    medium: { share: 0.19 },
    large: { share: 0.1 },
    verticals: { share: 0.01 },
  };
  const seen = new Set();
  for (const [name, c] of Object.entries(classes)) {
    c.name = name;
    c.cache = new Map();
    c.bytes = i => {
      // Some program tails compile to identical or invalid drawings; step
      // to the next stroke count until the drawing is new and validates.
      let found,
        failure = 'repeats an earlier drawing';
      for (let v = i; v < i + 1000 * 50 && !found; v += 1000) {
        let b, work;
        try {
          b = make[name](v);
          work = Array.from(engine.validate_mint_vma(b, canvasBudget.bytes, canvasBudget.strokes));
        } catch (error) {
          failure = String(error.message ?? error);
          continue;
        }
        const key = BigInt('0x' + Buffer.from(engine.drawing_id(b)).toString('hex'));
        if (seen.has(key)) continue;
        seen.add(key);
        found = c.cache.get(key) ?? {
          id: key,
          bytes: b,
          work,
          allowance: validationAllowance(engine.validator_plan, b, work),
          className: name,
          size: b.length,
        };
        c.cache.set(key, found);
      }
      assert(found, `${name} has no fresh valid drawing near ${i}: ${failure}`);
      return found;
    };
  }
  return classes;
}

// Delivers one block at a time. Outbound messages wait for the next block.
// Use transaction BOC bytes and one logical time per transaction and
// outbound message as proxies. This is not a collator or a sharding model.
export class SimChain {
  constructor(blockchain, { start, gasSoft, gasHard, byteSoft = Infinity, ltSoft = Infinity } = {}) {
    this.bc = blockchain;
    this.start = start;
    this.block = 0;
    this.pending = [];
    this.gasSoft = gasSoft;
    this.gasHard = gasHard;
    this.byteSoft = byteSoft;
    this.ltSoft = ltSoft;
    this.onTx = null;
    this.onError = null;
    this.stats = {
      txs: 0,
      fees: 0n,
      fwd: 0n,
      blocks: 0,
      deferred: 0,
      errors: [],
      unfit: [],
      blockGasMax: 0n,
      limitedBlocks: 0,
    };
  }
  get now() {
    return this.start + Math.floor(this.block * blockTime);
  }
  inject(message, { mint = null, depth = 0, notBefore = this.block, wallet = null, expireAt = null } = {}) {
    this.pending.push({ message, mint, depth, notBefore, parent: null, wallet, expireAt });
  }
  // Delay undelivered messages to a destination, as an outage would.
  delay(predicate, blocks) {
    let n = 0;
    for (const item of this.pending)
      if (item.notBefore <= this.block && predicate(item.message)) {
        item.notBefore = this.block + blocks;
        n++;
      }
    return n;
  }
  async step() {
    const now = this.now;
    this.bc.now = now;
    const queue = this.pending;
    this.pending = [];
    const carried = new Map(); // destination -> deferred, keeps account order
    let gas = 0n,
      bytes = 0,
      lt = 0,
      txs = 0,
      deferred = 0,
      limited = false;
    for (let i = 0; i < queue.length; i++) {
      const item = queue[i];
      const dest = item.message.info.dest.toString();
      if (item.notBefore > this.block || limited || carried.has(dest)) {
        this.pending.push(item);
        deferred++;
        continue;
      }
      const { message } = item;
      // Nodes drop an external message whose expire_at has passed without
      // running it; the client sees the same expiry and retries.
      if (item.expireAt !== null && now >= item.expireAt) {
        const info = { block: this.block, dest, external: true, op: 'sign', exit: '13' };
        this.stats.errors.push({ ...info, error: 'expired before inclusion' });
        this.onError?.(item, info);
        continue;
      }
      const contract = await this.bc.getContract(message.info.dest);
      const snapshot =
        this.gasSoft || Number.isFinite(this.byteSoft) || Number.isFinite(this.ltSoft) ? contract.snapshot() : null;
      this.bc.increaseLt();
      let tx;
      try {
        tx = await contract.receiveMessage(message, { now });
      } catch (error) {
        const info = {
          block: this.block,
          dest,
          external: message.info.type === 'external-in',
          op: OP_NAME[opcode(message.body)] ?? '?',
          exit: /Exit code: (-?\d+)/.exec(String(error.message ?? error))?.[1] ?? '?',
        };
        this.stats.errors.push({ ...info, error: String(error.message ?? error).slice(0, 300) });
        this.onError?.(item, info);
        continue;
      }
      const gasUsed = tx.description.computePhase?.gasUsed ?? 0n;
      if (this.gasHard && gasUsed > this.gasHard) {
        // No block can ever carry this transaction. A collator skips it for
        // good; the contract's own deadlines have to refund the payer.
        await contract.loadFrom(snapshot);
        this.stats.unfit.push({
          block: this.block,
          dest,
          op: OP_NAME[opcode(message.body)] ?? '?',
          gas: gasUsed.toString(),
        });
        continue;
      }
      // A block fills up to the soft limit. One transaction may overshoot it
      // alone as long as it stays under the hard limit; a transaction that no
      // longer fits this block waits for the next one behind its own account.
      const size = Number.isFinite(this.byteSoft) ? tx.raw.toBoc({ idx: false, crc32: false }).length : 0;
      const delta = 1 + tx.outMessages.size;
      if (
        txs > 0 &&
        ((this.gasSoft && gas + gasUsed > this.gasSoft) || bytes + size > this.byteSoft || lt + delta > this.ltSoft)
      ) {
        await contract.loadFrom(snapshot);
        this.pending.push(item);
        carried.set(dest, true);
        deferred++;
        continue;
      }
      gas += gasUsed;
      bytes += size;
      lt += delta;
      txs++;
      this.stats.txs++;
      // totalFees leaves the account directly; forward fees additionally
      // leave inside each outbound message value.
      let fwd = 0n;
      for (const out of tx.outMessages.values()) if (out.info.type === 'internal') fwd += out.info.forwardFee ?? 0n;
      this.stats.fwd += fwd;
      this.stats.fees += tx.totalFees.coins + fwd;
      const record = { tx, depth: item.depth, mint: item.mint, parent: item.parent, block: this.block };
      this.onTx?.(record, this);
      for (const out of tx.outMessages.values()) {
        if (out.info.type !== 'internal') continue;
        this.pending.push({
          message: out,
          depth: item.depth + 1,
          mint: item.mint,
          parent: record,
          notBefore: this.block + 1,
          expireAt: null,
          wallet: null,
        });
      }
      if (this.gasSoft && gas >= this.gasSoft) {
        limited = true;
        this.stats.limitedBlocks++;
      }
    }
    this.stats.blocks++;
    this.stats.deferred += deferred;
    this.stats.blockGasMax = this.stats.blockGasMax > gas ? this.stats.blockGasMax : gas;
    this.block++;
    return { gas, txs, deferred, limited };
  }
}

export async function deployMintContracts(
  _chain,
  { admin, treasury, price = toNano('0.2'), codes, release = 42, distributed = false, registrarsPerNamespace } = {},
) {
  codes ??= (await mintArtifacts()).codes;
  const send = async (to, { init, value, body }) => {
    const { transactions } = await admin.send({ to, init, value, ...(body ? { body } : {}) });
    for (const tx of transactions) assert(!tx.description.aborted, 'deploy ' + to.toString());
    return transactions.reduce((s, t) => s + t.totalFees.coins, 0n);
  };
  if (distributed) {
    const releases = await directoryArtifacts();
    const terms = {
      admin: admin.address,
      treasury: treasury.address,
      network: 'testnet',
      price,
      release,
      deadline: _chain.now + 600,
      registrarsPerNamespace,
    };
    const plan = registrationPlan(releases, terms);
    let fees = 0n;
    for (const { to, ...msg } of plan.messages) fees += await send(to, msg);
    const config = await verifiedDirectory(
      releases,
      terms,
      async to => (await _chain.getContract(to)).accountState.state,
    );
    return {
      ...plan,
      config,
      fees,
      codes: {
        ...codes,
        registry: releases.directory,
        initializer: releases.installer,
        item: releases['registered-item'],
        page: releases['ledger-page'],
      },
    };
  }
  const at = (code, data) => contractAddress(0, { code, data });
  const registry = registryData(
    admin.address,
    new Address(0, Buffer.alloc(32)),
    codes.item,
    codes.initializer,
    codes.page,
    'testnet',
  );
  const collection = at(codes.registry, registry);
  const validator = at(codes.validator, validatorData(release, admin.address));
  const pricing = at(codes.pricing, pricingData(admin.address, treasury.address, price));
  const controller = at(codes.controller, controllerData(collection, admin.address, validator, pricing));
  let fees = await send(collection, { init: { code: codes.registry, data: registry }, value: toNano('0.4') });
  fees += await send(validator, {
    init: { code: codes.validator, data: validatorData(release, admin.address) },
    value: toNano('0.35'),
  });
  fees += await send(pricing, {
    init: { code: codes.pricing, data: pricingData(admin.address, treasury.address, price) },
    value: toNano('0.1'),
  });
  fees += await send(controller, {
    init: { code: codes.controller, data: controllerData(collection, admin.address, validator, pricing) },
    value: toNano('0.25'),
  });
  fees += await send(collection, { value: toNano('0.1'), body: authorize(controller) });
  return { collection, validator, pricing, controller, codes, fees };
}

const arg = value => ({ type: 'int', value });
export async function readQuote(chain, contracts) {
  const read = async (to, method, ...args) => (await chain.runGetMethod(to, method, args.map(arg))).stack;
  const route = (await read(contracts.controller, 'get_config'))[0].value;
  const quote = await read(contracts.pricing, 'get_quote');
  const cells = (await read(contracts.collection, 'get_item_cells'))[0].value;
  return { route, revision: quote[0].value, price: quote[2].value, unit: quote[5].value, itemCells: cells };
}

export async function fundWallets(_chain, count, { funder, balance = toNano('30') } = {}) {
  const wallets = [];
  for (let i = 0; i < count; i++) {
    const pair = keyPairFromSeed(await getSecureRandomBytes(32));
    const wallet = WalletContractV5R1.create({ publicKey: pair.publicKey, walletId: { networkGlobalId: -3 } });
    const { transactions } = await funder.send({
      to: wallet.address,
      init: wallet.init,
      value: balance + toNano('0.1'),
    });
    for (const tx of transactions) assert(!tx.description.aborted, 'fund wallet');
    wallets.push({ wallet, pair, seqno: 0, address: wallet.address, balance });
  }
  return wallets;
}

// Wallets sign an absolute expire_at 60 seconds ahead, as real clients do.
export async function walletTransfer(wallet, { to, value, body, init, bounce = true, expireAt } = {}) {
  const transfer = await wallet.wallet.createTransfer({
    seqno: wallet.seqno,
    secretKey: wallet.pair.secretKey,
    authType: 'external',
    timeout: expireAt,
    messages: [relaxedInternal({ to, value, body, bounce, init })],
    sendMode: SendMode.PAY_GAS_SEPARATELY | SendMode.IGNORE_ERRORS,
  });
  wallet.seqno++;
  return external({ to: wallet.address, body: transfer });
}

// Tracks lifecycle by content, per role gas and the classes of aborted
// transactions, so a scenario can state exactly which failures it expects.
export class Tracker {
  constructor(contracts) {
    this.contracts = contracts;
    this.mints = new Map();
    this.bySeq = new Map();
    this.roles = new Map([
      [contracts.controller.toString(), 'controller'],
      [contracts.pricing.toString(), 'pricing'],
      [contracts.validator.toString(), 'validator'],
      [contracts.collection.toString(), 'collection'],
    ]);
    for (const address of contracts.parts ?? []) this.roles.set(address.toString(), 'registrar');
    this.items = new Map();
    this.pages = new Map();
    this.workers = new Map();
    this.gas = {};
    this.aborted = {};
    this.outcomes = {};
    this.codes = {};
    this.roleGas = {};
    this.roleTx = {};
    this.maxGas = {};
    this.depthHist = {};
    this.perBlock = new Map();
    this.treasuryPaid = 0n;
    this.walletFees = 0n;
    this.growth = [];
    this.sampleEvery = 0;
    this.collection = null;
    this.chain = null;
    this.settleLog = [];
  }
  role(tx) {
    const key = tx.inMessage.info.dest.toString();
    let role = this.roles.get(key);
    if (!role) {
      const op = opcode(tx.inMessage.body);
      role =
        op === OP.Access || op === 0x4f50454e || op === 0x4c475231
          ? 'page'
          : [OP.Activate, OP.Sealed, OP.Seal].includes(op)
            ? 'item'
            : [OP.Delegate, OP.Report, OP.NextWorker, OP.ContinueScan, OP.Closed].includes(op)
              ? 'worker'
              : 'other';
      if (role !== 'other') this.roles.set(key, role);
    }
    return role;
  }
  tx(record, sim) {
    const { tx, depth, mint } = record;
    const key = tx.inMessage.info.dest.toString();
    const role = this.role(tx);
    const op = opcode(tx.inMessage.body),
      body = tx.inMessage.body;
    const gas = tx.description.computePhase?.gasUsed ?? 0n;
    if (mint) {
      mint.gas ??= {};
      mint.gas[role] = (mint.gas[role] ?? 0n) + gas;
      let fwd = 0n;
      for (const out of tx.outMessages.values()) if (out.info.type === 'internal') fwd += out.info.forwardFee ?? 0n;
      mint.fees = (mint.fees ?? 0n) + tx.totalFees.coins + fwd;
      mint.txCount = (mint.txCount ?? 0) + 1;
    }
    const name = `${role}:${OP_NAME[op] ?? op?.toString(16) ?? 'none'}`;
    const e = this.gas[name] ?? (this.gas[name] = { count: 0, gas: 0n, aborted: 0 });
    e.count++;
    e.gas += gas;
    this.roleGas[role] = (this.roleGas[role] ?? 0n) + gas;
    this.roleTx[role] = (this.roleTx[role] ?? 0) + 1;
    this.maxGas[name] = this.maxGas[name] ?? 0n;
    if (gas > this.maxGas[name]) this.maxGas[name] = gas;
    if (tx.description.aborted) {
      e.aborted++;
      const exit = tx.description.computePhase?.exitCode ?? tx.description.actionPhase?.resultCode ?? -1;
      this.aborted[`${name} exit ${exit}`] = (this.aborted[`${name} exit ${exit}`] ?? 0) + 1;
    }
    if (role === 'page' && op === 0x4c475231 && !tx.description.aborted) {
      const writes = this.pages.get(key)?.writes ?? 0;
      this.pages.set(key, { writes: writes + Number(afterOp(body).skip(256).loadBit()) });
    }
    if (role === 'page' && op === OP.Access && !tx.description.aborted) {
      // Access: op, id, issuance, step, width, requester?, key, initialize, value?
      const s = afterOp(body);
      s.skip(256 + 64 + 8 + 8);
      if (s.loadBit()) s.loadAddress();
      s.skip(256);
      s.loadBit();
      const writes = this.pages.get(key)?.writes ?? 0;
      this.pages.set(key, { writes: writes + (s.loadBit() ? 1 : 0) });
    }
    if (role === 'controller') {
      if (op === OP.MintPrice && !tx.description.aborted) {
        const s = afterOp(body);
        s.skip(128);
        const payer = s.loadAddress();
        const price = s
          .loadRef()
          .beginParse()
          .skip(32 + 2 * 267)
          .loadCoins();
        const m = this.mints.get(mint?.token);
        if (m) {
          m.admitted = sim.block;
          m.price = price;
          m.payer = payer;
        }
        for (const out of tx.outMessages.values()) {
          if (out.info.type === 'internal' && opcode(out.body) === OP.Check) {
            const seq = afterOp(out.body).loadUint(64);
            if (m) {
              m.seq = seq;
              this.bySeq.set(seq, m);
            }
          }
        }
        this.count(sim.block, 'admitted');
      }
      if (op === OP.Decision) {
        const m = this.bySeq.get(afterOp(body).loadUint(64));
        if (m) m.decided = sim.block;
      }
      if (op === OP.Issued) {
        const m = this.bySeq.get(afterOp(body).loadUint(64));
        if (m) m.issued = sim.block;
      }
      if (!tx.description.aborted)
        for (const out of tx.outMessages.values()) {
          if (out.info.type !== 'internal' || out.body.bits.length < 160) continue;
          const o = out.body.beginParse(),
            oop = o.preloadUint(32);
          if (oop === OP.Minted) {
            o.loadUint(32);
            this.settle(o.loadUintBig(128), 'minted', sim.block, depth, { id: o.loadUintBig(256) });
          } else if (oop === OP.Rejected) {
            o.loadUint(32);
            const code = o.loadUint(32);
            this.codes[code] = (this.codes[code] ?? 0) + 1;
            this.settle(o.loadUintBig(128), 'rejected', sim.block, depth, { code });
          }
        }
    }
    if (role === 'pricing') {
      if (op === OP.MintQuote) {
        const m = this.mints.get(mint?.token);
        if (m) m.received = sim.block;
      }
      if (!tx.description.aborted)
        for (const out of tx.outMessages.values()) {
          if (out.info.type === 'internal' && opcode(out.body) === OP.Declined)
            this.settle(afterOp(out.body).loadUintBig(128), 'declined', sim.block, depth);
        }
    }
    if ((role === 'collection' || role === 'registrar') && op === OP.ReportIssue) {
      const s = afterOp(body);
      const m = this.bySeq.get(s.loadUint(64));
      if (m) {
        m.submitted = sim.block;
        m.id = s.loadUintBig(256);
      }
    }
    if (role === 'treasury' && tx.inMessage.info.src?.equals(this.contracts.controller))
      this.treasuryPaid += tx.inMessage.info.value.coins;
    if (role === 'wallet') {
      this.walletFees += tx.totalFees.coins;
      // Wallets send with IGNORE_ERRORS: a balance below the requested value
      // silently skips the transfer and nothing reaches Pricing.
      // Wallets send with IGNORE_ERRORS: a balance below the requested value
      // silently skips the transfer and nothing reaches Pricing. Only the
      // client's own signed message counts, not the refund it later receives.
      if (mint && op === 0x7369676e && ![...tx.outMessages.values()].some(o => o.info.type === 'internal'))
        this.onUnsent?.(mint);
    }
    if (role === 'item') this.items.set(key, true);
    if (role === 'worker') this.workers.set(key, true);
  }
  count(block, key) {
    const b = this.perBlock.get(block) ?? { minted: 0, admitted: 0, rejected: 0, declined: 0 };
    b[key]++;
    this.perBlock.set(block, b);
  }
  settle(token, outcome, block, depth, extra = {}) {
    const m = this.mints.get(token);
    if (!m || m.outcome) return;
    Object.assign(m, { outcome, settled: block, depth, ...extra });
    this.settleLog.push({ token: token.toString(), outcome, block, seq: m.seq });
    this.outcomes[outcome] = (this.outcomes[outcome] ?? 0) + 1;
    this.count(block, outcome);
    if (outcome === 'minted') {
      this.depthHist[depth] = (this.depthHist[depth] ?? 0) + 1;
      // Registry growth: the Collection directory is the only permanent
      // per-path state, so sample the whole account as mints accumulate.
      if (this.sampleEvery && this.outcomes.minted % this.sampleEvery === 0) {
        const size = accountStateSize(this.collection);
        this.growth.push({
          minted: this.outcomes.minted,
          bytes: size.bytes,
          cells: size.cells,
          bits: size.bits,
          pages: this.pages.size,
        });
      }
    }
  }
  track(token, info) {
    const m = { token, outcome: null, ...info };
    this.mints.set(token, m);
    return m;
  }
  get open() {
    return [...this.mints.values()].filter(m => m.outcome === null);
  }
}

export async function checkpoint(ctx, { strict = true } = {}) {
  ctx.ledger.strict = strict;
  const { chain, sim, tracker, contracts, ledger, series } = ctx;
  ledger.fees = sim.stats.fees + ledger.adminFees;
  // Value carried by messages still in flight has left its sender.
  ledger.inflight = sim.pending.reduce(
    (s, item) => s + (item.message.info.type === 'internal' ? item.message.info.value.coins : 0n),
    0n,
  );
  const money = await ledger.check();
  const read = async (to, method, ...args) => (await chain.runGetMethod(to, method, args.map(arg))).stackReader;
  const escrow = (await read(contracts.controller, 'get_escrow')).readBigNumber();
  const expected = tracker.open.filter(m => m.admitted != null).reduce((s, m) => s + (m.price ?? 0n), 0n);
  if (strict) assert.equal(escrow, expected, 'controller escrow equals the open admitted requests');
  const pool = await (async () => {
    const s = await read(contracts.validator, 'get_pool');
    return { slot: s.readNumber(), free: s.readNumber(), coins: s.readBigNumber(), funded: s.readNumber() };
  })();
  const roles = {};
  for (const [role, address] of Object.entries(contracts)) {
    if (!isAddress(address)) continue;
    const c = await chain.getContract(address);
    roles[role] = {
      balance: c.balance,
      state: c.accountState.type,
      size: accountStateSize(c),
      due: c.account?.account?.storage?.due_payment ?? 0n,
    };
  }
  const point = {
    day: Number((sim.block / DAY_BLOCKS).toFixed(3)),
    escrowMismatch: escrow !== expected,
    total: money.total,
    residual: money.residual,
    inflight: money.inflight,
    fees: ledger.fees,
    escrow,
    open: tracker.open.length,
    pool,
    outcomes: { ...tracker.outcomes },
    items: tracker.items.size,
    pages: tracker.pages.size,
    workers: tracker.workers.size,
    treasuryPaid: tracker.treasuryPaid,
    roles: Object.fromEntries(
      Object.entries(roles).map(([k, v]) => [
        k,
        { balance: v.balance, state: v.state, bytes: v.size.bytes, cells: v.size.cells, due: v.due },
      ]),
    ),
  };
  series.push(point);
  return point;
}

export async function simulate(options) {
  const {
    name = 'scenario',
    days = 1,
    rate = 300,
    burst = 0,
    bursts = 0,
    wallets = 20,
    seed = 11,
    config = chainConfig('bundled'),
    start = 1_900_000_000,
    price = toNano('0.2'),
    share = { dot: 0.5, small: 0.2, medium: 0.19, large: 0.1, verticals: 0.01 },
    adversarial = false,
    ramp = null,
    walletBalance = toNano('30'),
    checkEveryDays = 1,
    drain = null,
    policyChanges = [],
    rotations = [],
    outages = [],
    probes = [],
    finalMints = 0,
    onEvent = null,
  } = options;
  const t0 = Date.now();
  if (options.perSecond != null) {
    assert(Number.isFinite(options.perSecond) && options.perSecond >= 0 && !ramp, 'invalid constant arrival rate');
  }
  const { codes, engine } = await mintArtifacts();
  const econ = economicConfig(config);
  const chain = await Blockchain.create({ config });
  chain.now = start;
  const [admin, treasury, funder] = await Promise.all(['admin', 'treasury', 'funder'].map(n => chain.treasury(n)));
  const contracts = await deployMintContracts(chain, {
    admin,
    treasury,
    price,
    codes,
    distributed: options.distributed,
    registrarsPerNamespace: options.registrarsPerNamespace,
  });
  const ledger = {
    strict: options.strictLedger ?? true,
    fees: contracts.fees,
    inflight: 0n,
    adminFees: contracts.fees,
    deposits: 0n,
    async total() {
      let s = 0n;
      for (const c of chain.storage.knownContracts()) s += c.balance;
      return s;
    },
    async open() {
      this.constant = await this.total();
    },
    async topup(address, amount) {
      (await chain.getContract(address)).balance += amount;
      this.deposits += amount;
    },
    // The first observation fixes the baseline for fees the sandbox queue
    // does not itemize (deployment forward fees); later observations must agree.
    async check() {
      const total = await this.total();
      const residual = this.constant + this.deposits - total - this.inflight - this.fees;
      if (this.baseline === undefined) this.baseline = residual;
      else if (this.strict) assert.equal(residual, this.baseline, 'value conservation');
      return { total, inflight: this.inflight, fees: this.fees, deposits: this.deposits, residual };
    },
  };
  const tracker = new Tracker(contracts);
  tracker.roles.set(treasury.address.toString(), 'treasury');
  tracker.sampleEvery = options.sampleEvery ?? 0;
  tracker.collection = await chain.getContract(contracts.collection);
  const sim = new SimChain(chain, {
    start,
    gasSoft: BigInt(econ.block.gas.soft),
    gasHard: BigInt(econ.block.gas.hard),
    byteSoft: econ.block.bytes.soft,
    ltSoft: econ.block.lt.soft,
  });
  sim.onTx = record => tracker.tx(record, sim);
  const classes = drawingClasses(engine);
  const classList = Object.entries(share).map(([k, s]) => ({ name: k, share: s }));
  const dotAllowance = classes.dot.bytes(0).allowance;
  const random = rng(seed);
  const walletsList = await fundWallets(chain, wallets, { funder, balance: walletBalance });
  for (const w of walletsList) tracker.roles.set(w.address.toString(), 'wallet');
  await ledger.open();
  let quote = await readQuote(chain, contracts);
  const stale = { ...quote };
  const series = [];
  assert(econ.maxAccountCells > 0, 'missing basechain account cell limit');
  const ctx = {
    chain,
    sim,
    tracker,
    contracts,
    ledger,
    series,
    admin,
    treasury,
    maxAccountCells: econ.maxAccountCells,
  };
  const events = [];
  const unexpected = [];
  const push = (block, type, payload = {}) => events.push({ block, type, ...payload });
  if (ramp?.plateaus) {
    // Offered load per block in steps, so the knee between "all settle" and
    // "the controller refuses" is visible per step.
    const blocks = ramp.span ?? Math.round(HOUR_BLOCKS / 8);
    ramp.plateaus.forEach((lambda, i) => {
      push(Math.round(i * blocks), 'plateau', { lambda, index: i, until: Math.round((i + 1) * blocks) });
    });
  } else if (ramp) {
    const { from, to, hours = 1 } = ramp;
    for (let b = 0; b < hours * HOUR_BLOCKS; b++)
      push(b, 'rate', { lambda: from + (to - from) * (b / (hours * HOUR_BLOCKS)) });
  }
  for (const p of policyChanges) push(Math.round(p.day * DAY_BLOCKS), 'policy', p);
  for (const r of rotations) push(Math.round(r.day * DAY_BLOCKS), 'rotate', r);
  for (const o of outages) push(Math.round(o.day * DAY_BLOCKS), 'outage', o);
  for (const d of probes) push(Math.round(d * DAY_BLOCKS), 'probe', {});
  if (drain) {
    push(Math.round(drain.from * DAY_BLOCKS), 'drain', { paused: true });
    push(Math.round(drain.to * DAY_BLOCKS), 'drain', { paused: false });
  }
  for (let i = 0; i < bursts; i++)
    push(Math.round(((i + 0.5) / bursts) * days * DAY_BLOCKS), 'burst', { count: burst });
  events.sort((a, b) => a.block - b.block);
  const hourly = new Map();
  const mintedDrawings = [];
  const retries = [];
  let originals = 0,
    dropped = 0,
    outageUntil = 0,
    lambda = (rate * blockTime) / DAY;
  let mintIndex = 0,
    walletIndex = 0,
    token = 1n,
    offered = 0,
    ei = 0;
  // A wallet message that expires before inclusion is a client retry, not a
  // loss. Anything else that cannot be delivered is a simulation failure.
  // The client notices nothing left the wallet and retries after topping up.
  tracker.onUnsent = m => {
    tracker.outcomes.unsent = (tracker.outcomes.unsent ?? 0) + 1;
    if ((m.retries ?? 0) < 3)
      retries.push({
        block: sim.block + HOUR_BLOCKS + random.int(60),
        wallet: m.walletObj,
        drawing: m.drawing,
        kind: m.kind,
        attempt: m.retries ?? 0,
      });
    else dropped++;
    tracker.mints.delete(m.token);
  };
  sim.onError = (item, info) => {
    const m = item.mint;
    if (!m || !info.external) {
      unexpected.push(info);
      return;
    }
    if (item.wallet) item.wallet.seqno--;
    // An expired reclaim leaves the original mint in escrow. Keep it open
    // for the next recovery round rather than retrying the mint itself.
    if (m.admitted != null && item.expireAt !== null && sim.now >= item.expireAt) return;
    tracker.outcomes.expired = (tracker.outcomes.expired ?? 0) + 1;
    if ((m.retries ?? 0) < 3)
      retries.push({
        block: sim.block + 60 + random.int(240),
        wallet: item.wallet,
        drawing: m.drawing,
        kind: m.kind,
        attempt: m.retries ?? 0,
      });
    else dropped++;
    tracker.mints.delete(m.token);
  };
  const adminSend = async (to, { init, value, body }) => {
    chain.now = sim.now;
    const { transactions } = await admin.send({ to, init, value, ...(body ? { body } : {}) });
    for (const tx of transactions) assert(!tx.description.aborted, `admin ${OP_NAME[opcode(body)] ?? 'deploy'}`);
    ledger.adminFees += transactions.reduce(
      (s, t) =>
        s +
        t.totalFees.coins +
        [...t.outMessages.values()].reduce(
          (f, o) => f + (o.info.type === 'internal' ? (o.info.forwardFee ?? 0n) : 0n),
          0n,
        ),
      0n,
    );
  };
  const pickClass = () => {
    let r = random.next(),
      acc = 0;
    for (const c of classList) {
      acc += c.share;
      if (r < acc) return classes[c.name];
    }
    return classes[classList.at(-1).name];
  };
  // A retry keeps the wallet, drawing and name of the expired attempt.
  const mint = (kind, reuse = {}) => {
    const wallet = reuse.wallet ?? walletsList[walletIndex % walletsList.length];
    const i = reuse.drawing ? reuse.drawing.index : mintIndex++;
    if (!reuse.drawing) walletIndex++;
    let drawing;
    if (reuse.drawing) drawing = reuse.drawing;
    else if (kind === 'duplicate' && mintedDrawings.length) drawing = mintedDrawings[random.int(mintedDrawings.length)];
    else if (kind === 'invalid')
      drawing = {
        id: 0n,
        bytes: Buffer.from('564d410100000000', 'hex'),
        allowance: dotAllowance,
        className: 'invalid',
        size: 7,
      };
    else {
      // Single dots have 8,128 distinct coordinates; beyond that the load
      // falls back to the smallest staircase of the same byte budget.
      const c = pickClass();
      drawing = (c.name === 'dot' && i >= 8000 ? classes.small : c).bytes(i);
      drawing.index = i;
      mintedDrawings.push(drawing);
    }
    const q = kind === 'stale' ? stale : quote;
    const body = submission(drawing.bytes, contracts.controller, {
      id: drawing.id,
      handle: 'Art' + i,
      route: q.route,
      revision: q.revision,
      token: token++,
    });
    const value = q.price + drawing.allowance + itemStorage(body, q.unit, q.itemCells);
    const record = tracker.track(afterOp(body).loadUintBig(128), {
      className: drawing.className ?? 'invalid',
      bytes: drawing.bytes.length,
      sent: sim.block,
      wallet: wallet.address,
      walletObj: wallet,
      handle: 'Art' + i,
      value,
      drawing,
      kind,
      retries: reuse.retries ?? 0,
    });
    const expireAt = sim.now + 60;
    return walletTransfer(wallet, { to: contracts.pricing, value, body, expireAt }).then(message => ({
      message,
      mint: record,
      wallet,
      expireAt,
    }));
  };
  // Minters top up from their own funds when a wallet cannot afford the
  // largest class (price, the 5.3 TON validation reserve and storage).
  const reserve = quote.price + classes.large.bytes(0).allowance + toNano('1');
  const walletToppedUp = async w => {
    if ((await chain.getContract(w.address)).balance < reserve + toNano('2'))
      await ledger.topup(w.address, toNano('25'));
  };
  const endBlock = Math.round(days * DAY_BLOCKS);
  ctx.endBlock = endBlock;
  const lastDay = -1;
  let idleBlocks = 0;
  while (sim.block < endBlock || sim.pending.length) {
    if (sim.block >= endBlock && sim.pending.length) {
      // Nothing has been deliverable for two simulated days: stop quiescing.
      if (idleBlocks > 2 * DAY_BLOCKS) break;
    }
    const now = sim.block;
    let kind = null;
    while (events[ei]?.block === now) {
      const ev = events[ei++];
      if (ev.type === 'rate' || ev.type === 'plateau') lambda = ev.lambda;
      else if (ev.type === 'burst') kind = { burst: ev.count };
      else if (ev.type === 'policy') {
        await adminSend(contracts.pricing, {
          value: actionAllowance,
          body: policy(treasury.address, ev.newPrice, false),
        });
        quote = await readQuote(chain, contracts);
        onEvent?.('policy', now);
      } else if (ev.type === 'rotate') {
        const init = { code: codes.validator, data: validatorData(ev.release ?? 43, admin.address) };
        const to = contractAddress(0, init);
        await adminSend(to, { init, value: toNano('0.35') });
        await adminSend(contracts.controller, {
          value: actionAllowance,
          body: beginCell().storeUint(OP.SetValidator, 32).storeAddress(to).endCell(),
        });
        quote = await readQuote(chain, contracts);
        onEvent?.('rotate', now);
      } else if (ev.type === 'drain') {
        await adminSend(contracts.controller, {
          value: actionAllowance,
          body: beginCell().storeUint(OP.Drain, 32).storeUint(quote.route, 64).storeBit(ev.paused).endCell(),
        });
        quote = await readQuote(chain, contracts);
        onEvent?.('drain', now);
      } else if (ev.type === 'outage') {
        // Messages to the Validator wait for the whole window, including
        // those that arrive during it, as a stuck Validator would make them.
        outageUntil = now + Math.round(ev.hours * HOUR_BLOCKS);
        onEvent?.('outage', now);
      } else if (ev.type === 'probe') {
        // A monitor ping is an ordinary transfer from an operator wallet.
        for (const to of [contracts.controller, contracts.pricing, contracts.validator, contracts.collection])
          await adminSend(to, { value: toNano('0.05') });
      }
    }
    // Constant-rate runs distribute integral requests over the entire
    // interval, without a synthetic opening burst.
    let n =
      options.perSecond == null
        ? random.poisson(lambda)
        : Math.floor((now + 1) * blockTime * options.perSecond) - Math.floor(now * blockTime * options.perSecond);
    if (kind?.burst) n += kind.burst;
    if (now >= endBlock) n = 0;
    if (now === endBlock - 1 && finalMints) n += finalMints;
    const kinds = Array.from({ length: n }, () => 'valid');
    if (adversarial)
      for (let i = 0; i < kinds.length; i++) {
        const r = random.next();
        if (r < 0.1) kinds[i] = 'duplicate';
        else if (r < 0.13) kinds[i] = 'invalid';
        else if (r < 0.15) kinds[i] = 'stale';
      }
    originals += n;
    for (const k of kinds) {
      const { message, mint: record, wallet: w, expireAt } = await mint(k);
      sim.inject(message, { mint: record, wallet: w, expireAt });
      offered++;
    }
    if (sim.block < outageUntil) sim.delay(m => m.info.dest.equals(contracts.validator), outageUntil - sim.block);
    // Users whose wallet message expired in a full block rebuild and resend
    // it, but not after the load horizon.
    for (let i = retries.length - 1; i >= 0; i--)
      if (retries[i].block <= sim.block && now < endBlock) {
        const { wallet: ow, drawing, kind: ok, attempt } = retries[i];
        retries.splice(i, 1);
        const { message, mint: record, expireAt } = await mint(ok, { wallet: ow, drawing, retries: attempt + 1 });
        walletToppedUp(ow);
        sim.inject(message, { mint: record, wallet: ow, expireAt });
        offered++;
      }
    if (sim.pending.length) {
      const r = await sim.step();
      idleBlocks = r.txs ? 0 : idleBlocks + 1;
    } else sim.block++;
    const hour = Math.floor(sim.block / HOUR_BLOCKS);
    const h = hourly.get(hour) ?? { hour, offered: 0, minted: 0, rejected: 0, declined: 0 };
    h.offered += n;
    const p = tracker.perBlock.get(now);
    if (p) {
      h.minted += p.minted;
      h.rejected += p.rejected;
      h.declined += p.declined;
    }
    hourly.set(hour, h);
    if (sim.block % HOUR_BLOCKS === 0) for (const w of walletsList) await walletToppedUp(w);
    const day = Math.floor(sim.block / DAY_BLOCKS);
    if (day !== lastDay && checkEveryDays && day % checkEveryDays === 0 && series.at(-1)?.day !== day)
      await checkpoint(ctx);
  }
  const recovery = await settleOpen(ctx);
  // Reconcile with the Controller's own request table.
  const maxSeq = Math.max(0, ...tracker.bySeq.keys());
  const untracked = [],
    openInController = [];
  let openInfo = null;
  for (let seq = 1; seq <= maxSeq + 40; seq++) {
    const { stackReader } = await chain
      .runGetMethod(contracts.controller, 'get_mint_request', [arg(BigInt(seq))])
      .catch(() => ({ stackReader: null }));
    if (!stackReader) continue;
    openInController.push(seq);
    if (!tracker.bySeq.has(seq)) untracked.push(seq);
  }
  if (openInController.length) {
    // A request the Controller still holds must be open in the tracker too.
    const tracked = tracker.bySeq.get(openInController[0]);
    openInfo = {
      seq: openInController[0],
      record: tracked
        ? {
            outcome: tracked.outcome,
            settled: tracked.settled,
            sent: tracked.sent,
            admitted: tracked.admitted,
            seq: tracked.seq,
            retries: tracked.retries,
            handle: tracked.handle,
            token: tracked.token.toString(),
          }
        : null,
      settles: tracker.settleLog.filter(x => tracked && x.token === tracked.token.toString()),
    };
  }
  const final = await checkpoint(ctx, { strict: false });
  const during = tracker.settleLog.filter(m => m.outcome === 'minted' && m.block < endBlock);
  const half = Math.floor(endBlock / 2);
  const report = {
    registration: contracts.parts ? 'distributed' : 'collection',
    offeredPerSecond: options.perSecond,
    observation: {
      blockSeconds: blockTime,
      submissionSeconds: endBlock * blockTime,
      mintedDuringSubmission: during.length,
      finalHalfPerSecond: during.filter(m => m.block >= half).length / Math.max(1, (endBlock - half) * blockTime),
      drainSeconds: Math.max(0, sim.block - endBlock) * blockTime,
    },
    name,
    days,
    rate,
    burst,
    bursts,
    wallets,
    offered,
    originals,
    dropped,
    untrackedRequests: untracked,
    openInController: openInfo,
    walletReserve: reserve.toString(),
    openRecords: tracker.open.map(m => ({
      handle: m.handle,
      kind: m.kind,
      className: m.className,
      sent: m.sent,
      received: m.received,
      admitted: m.admitted,
      seq: m.seq?.toString(),
      submitted: m.submitted,
      decided: m.decided,
      issued: m.issued,
      retries: m.retries,
      txCount: m.txCount,
      gas: m.gas,
    })),
    ...tracker.outcomes,
    rejected: tracker.outcomes.rejected ?? 0,
    declined: tracker.outcomes.declined ?? 0,
    minted: tracker.outcomes.minted ?? 0,
    openAtEnd: tracker.open.length,
    rejectCodes: tracker.codes,
    gas: gasSummary(tracker, econ),
    byClass: byClass(tracker),
    maxGas: tracker.maxGas,
    aborted: tracker.aborted,
    unexpectedErrors: unexpected,
    growth: tracker.growth,
    sim: {
      blocks: sim.block,
      txs: sim.stats.txs,
      fees: sim.stats.fees + ledger.adminFees,
      forwardFees: sim.stats.fwd,
      maxAccountCells: econ.maxAccountCells,
      gasHardLimit: econ.block.gas.hard.toString(),
      limitedBlocks: sim.stats.limitedBlocks,
      deferred: sim.stats.deferred,
      blockGasMax: sim.stats.blockGasMax,
      errors: sim.stats.errors.slice(0, 5),
      unfit: sim.stats.unfit,
      wallMs: Date.now() - t0,
      gasSoftLimit: econ.block.gas.soft.toString(),
    },
    hourly: [...hourly.values()],
    series,
    final,
    recovery,
    treasuryPaid: tracker.treasuryPaid.toString(),
    walletFees: tracker.walletFees.toString(),
  };
  return { report, ctx };
}

// Requests still open at the horizon are settled the way the chain would:
// nothing happens until a message reaches the Controller (its wake handles
// one expired request per message) or the payer reclaims an unsubmitted
// request after expiry. Measure how long that takes without new mints.
export async function settleOpen(ctx) {
  const { sim, tracker, contracts, admin } = ctx;
  const rounds = [];
  let pings = 0;
  while (tracker.open.length && pings < 40) {
    pings++;
    const due = Math.max(sim.block + 1, ...tracker.open.map(m => (m.admitted ?? sim.block) + HOUR_BLOCKS + 1));
    sim.block = due;
    ctx.chain.now = sim.now;
    // A monitor ping: an ordinary transfer from the operator wallet.
    const { transactions } = await admin.send({ to: contracts.controller, value: toNano('0.05') });
    ctx.ledger.adminFees += transactions.reduce((s, t) => s + t.totalFees.coins, 0n);
    // Payers reclaim requests that were never submitted.
    for (const m of tracker.open.filter(
      x => x.admitted != null && x.seq != null && x.submitted == null && x.walletObj,
    )) {
      sim.inject(
        await walletTransfer(m.walletObj, {
          to: contracts.controller,
          value: actionAllowance,
          body: beginCell().storeUint(OP.Reclaim, 32).storeUint(m.seq, 64).endCell(),
          expireAt: sim.now + 60,
        }),
        { mint: m, wallet: m.walletObj, expireAt: sim.now + 60 },
      );
    }
    let guard = 0;
    while (sim.pending.length && guard++ < 2 * DAY_BLOCKS) await sim.step();
    rounds.push({ ping: pings, block: sim.block, open: tracker.open.length });
  }
  const late = [...tracker.mints.values()].filter(m => m.settled != null && m.settled >= ctx.endBlock);
  return {
    pings,
    rounds,
    openLeft: tracker.open.length,
    lateSettlements: late.length,
    lateLatencyBlocks: late.length ? Math.round(late.reduce((a, m) => a + (m.settled - m.sent), 0) / late.length) : 0,
  };
}

function byClass(tracker) {
  const out = {};
  for (const m of tracker.mints.values()) {
    if (m.outcome !== 'minted') continue;
    const c =
      out[m.className] ??
      (out[m.className] = {
        minted: 0,
        bytes: m.bytes,
        gas: 0n,
        validatorGas: 0n,
        controllerGas: 0n,
        collectionGas: 0n,
        fees: 0n,
        hops: 0,
        txs: 0,
        depthMax: 0,
      });
    c.minted++;
    c.gas += Object.values(m.gas ?? {}).reduce((a, b) => a + b, 0n);
    c.validatorGas += m.gas?.worker ?? 0n;
    c.validatorGas += m.gas?.validator ?? 0n;
    c.controllerGas += m.gas?.controller ?? 0n;
    c.collectionGas += (m.gas?.collection ?? 0n) + (m.gas?.registrar ?? 0n);
    c.fees += m.fees ?? 0n;
    c.hops += m.depth ?? 0;
    c.txs += m.txCount ?? 0;
    c.depthMax = Math.max(c.depthMax, m.depth ?? 0);
  }
  for (const c of Object.values(out)) {
    const n = BigInt(c.minted);
    for (const k of ['gas', 'validatorGas', 'controllerGas', 'collectionGas', 'fees']) c[k] = (c[k] / n).toString();
    c.hops = +(c.hops / c.minted).toFixed(1);
    c.txs = +(c.txs / c.minted).toFixed(1);
  }
  return out;
}

function gasSummary(tracker, econ) {
  const n = BigInt(Math.max(1, tracker.outcomes.minted ?? 0));
  const perRole = Object.fromEntries(Object.entries(tracker.roleGas).map(([k, v]) => [k, (v / n).toString()]));
  const mintRoles = ['controller', 'pricing', 'validator', 'collection', 'registrar', 'page', 'item', 'worker'];
  const total = mintRoles.reduce((s, r) => s + (tracker.roleGas[r] ?? 0n), 0n) / n;
  const soft = BigInt(econ.block.gas.soft);
  const depths = Object.entries(tracker.depthHist)
    .map(([d, c]) => [Number(d), c])
    .sort((a, b) => a[0] - b[0]);
  const count = depths.reduce((s, [, c]) => s + c, 0);
  let acc = 0,
    median = 0;
  for (const [d, c] of depths) {
    acc += c;
    if (acc >= count / 2) {
      median = d;
      break;
    }
  }
  const perBlock = [...tracker.perBlock.values()]
    .filter(b => b.minted > 0)
    .map(b => b.minted)
    .sort((a, b) => a - b);
  const pct = q => perBlock[Math.min(perBlock.length - 1, Math.floor(perBlock.length * q))] ?? 0;
  // Bounds with two decimals: one block's soft gas budget over the gas a
  // mint costs the whole shard, or just the serial Controller account.
  const bound = (gas, per) => ((soft * BigInt(per) * 100n) / (gas || 1n)).toString().padStart(3, '0');
  const perDay = gas => ((soft * BigInt(DAY_BLOCKS) * 100n) / (gas || 1n)).toString();
  return {
    perRole,
    total: total.toString(),
    controller: perRole.controller ?? '0',
    collection: perRole.collection ?? '0',
    singleShardMintsPerBlock: bound(total, 1),
    controllerMintsPerBlock: bound(BigInt(perRole.controller ?? '1'), 1),
    singleShardMintsPerDay: perDay(total),
    controllerMintsPerDay: perDay(BigInt(perRole.controller ?? '1')),
    medianHops: median,
    maxHops: depths.at(-1)?.[0] ?? 0,
    observedPeakMintsPerBlock: perBlock.at(-1) ?? 0,
    observedP99MintsPerBlock: pct(0.99),
    observedP50MintsPerBlock: pct(0.5),
  };
}

// Walk the two independent ledgers from their pinned roots, not from
// transaction traces. Count exactly one claim in each direction per sale.
async function verifyLedgers({ chain, tracker, contracts }, read, minted) {
  const storage = [];
  for (const index of [contracts.issuers, contracts.names]) {
    const seen = new Set(),
      pending = [];
    for (const [slot, parent] of index) {
      const key = BigInt(slot) << 252n;
      const root = await read(parent, 'locate', key);
      assert.equal(root.readCellOpt(), null);
      const address = root.readAddressOpt(),
        generation = root.readBigNumber();
      if (address) pending.push({ address, generation, parent, key, depth: 4 });
      else assert.equal(generation, 0n);
    }
    while (pending.length) {
      const ref = pending.pop(),
        account = await chain.getContract(ref.address);
      assert.equal(account.accountState.type, 'active');
      const { entries, pages } = claimPage(ref, account.accountState.state);
      storage.push(accountStateSize(account));
      pending.push(...pages);
      for (const [key, record] of entries) {
        const sale = tracker.bySeq.get(Number(record.request));
        assert.equal(sale?.outcome, 'minted');
        assert(!seen.has(record.request), 'repeated issuance');
        seen.add(record.request);
        const name = BigInt(
          '0x' + beginCell().storeStringTail(sale.handle.toLowerCase()).endCell().hash().toString('hex'),
        );
        const drawing = index === contracts.issuers;
        assert.equal(key, drawing ? sale.id : name);
        assert.equal(record.counterpart, drawing ? name : sale.id);
      }
    }
    assert.equal(seen.size, minted, 'missing permanent claim');
  }
  return storage;
}

// Verify the terminal state: every minted Item is active and owned by its
// minter, names and drawings resolve, pages are within the state limit.
export async function verifyFinal(ctx, { sample = 200 } = {}) {
  const { chain, tracker, contracts } = ctx;
  const read = async (to, method, ...args) => (await chain.runGetMethod(to, method, args.map(arg))).stackReader;
  const find = (key, name = false) =>
    contracts.parts
      ? registrationRecord(
          async (a, m, args) => {
            const result = await read(a, m, ...args);
            return [result.readCellOpt(), result.readAddressOpt(), result.readBigNumber()];
          },
          contracts,
          key,
          name,
        )
      : lookup(chain, contracts.collection, key, name);
  const minted = [...tracker.mints.values()].filter(m => m.outcome === 'minted');
  const random = rng(99);
  const chosen =
    minted.length <= sample ? minted : Array.from({ length: sample }, () => minted[random.int(minted.length)]);
  const itemCells = (await read(contracts.collection, 'get_item_cells')).readBigNumber();
  let minItem = null;
  for (const m of chosen) {
    const address = (await read(contracts.collection, 'get_nft_address_by_index', m.id)).readAddress();
    const item = await chain.getContract(address);
    assert.equal(item.accountState.type, 'active', `item ${m.handle} active`);
    // TEP-62: is_inited, index, collection, owner, content.
    const data = await read(address, 'get_nft_data');
    data.readNumber();
    data.readBigNumber();
    data.readAddress();
    assert(data.readAddress().equals(m.wallet), `item ${m.handle} owner`);
    assert(item.balance > 0n, 'item holds rent');
    minItem = minItem === null ? item.balance : item.balance < minItem ? item.balance : minItem;
    if (random.next() < 0.2) {
      const name = BigInt('0x' + beginCell().storeStringTail(m.handle.toLowerCase()).endCell().hash().toString('hex'));
      assert.equal(await find(name, true), m.id, 'name resolves to the drawing');
      assert.equal(await find(m.drawing.id), 2n, 'drawing is settled');
    }
  }
  const pages = contracts.parts ? await verifyLedgers(ctx, read, minted.length) : [];
  if (!contracts.parts)
    for (const key of tracker.pages.keys()) pages.push(accountStateSize(await chain.getContract(Address.parse(key))));
  const registrars = [];
  for (const address of contracts.parts ?? []) registrars.push(accountStateSize(await chain.getContract(address)));
  pages.sort((a, b) => b.cells - a.cells);
  const collection = accountStateSize(await chain.getContract(contracts.collection));
  const maxPage = pages[0] ?? { bytes: 0, cells: 0 };
  return {
    minted: minted.length,
    verified: chosen.length,
    minItemBalance: minItem,
    itemCells,
    items: tracker.items.size,
    pages: pages.length,
    maxPage,
    collection,
    pageLimit: ctx.maxAccountCells,
    collectionWithinLimit: collection.cells <= ctx.maxAccountCells,
    pagesWithinLimit: maxPage.cells <= ctx.maxAccountCells && registrars.every(r => r.cells <= ctx.maxAccountCells),
    ...(contracts.parts ? { verifiedClaimPairs: minted.length, registrars: registrars.length } : {}),
  };
}

// Fill one page through the Collection's own Access message. The page only
// checks the sender, so this measures the real capacity of a page against
// the network's account state limit without minting sixteen thousand
// drawings. Keys are built with the page's own 10-bit prefix; values use the
// production Receipt (drawings) or a 256-bit drawing id (names).
export async function probePageCapacity({
  config = chainConfig('bundled'),
  start = 1_900_000_000,
  kind = 'drawings',
  upTo = PAGE_SIZE,
  step = 250,
  prefix = 0x155,
} = {}) {
  const { codes } = await mintArtifacts();
  const chain = await Blockchain.create({ config });
  chain.now = start;
  const admin = await chain.treasury('admin');
  const treasury = await chain.treasury('treasury');
  const contracts = await deployMintContracts(chain, { admin, treasury, codes });
  const { maxAccountCells } = economicConfig(config);
  const name = kind === 'names';
  const path = ((name ? 3n : 2n) << BigInt(FIRST_BITS)) | BigInt(prefix);
  const init = {
    code: codes.page,
    data: beginCell()
      .storeAddress(contracts.collection)
      .storeUint(path, 248)
      .storeUint(0, 16)
      .storeDict(null)
      .endCell(),
  };
  const to = contractAddress(0, init);
  const samples = [];
  let firstGas = null,
    lastTx = null;
  for (let i = 0; i < upTo; i++) {
    const key = (BigInt(prefix) << (256n - BigInt(FIRST_BITS))) | BigInt(i + 1);
    const value = name
      ? beginCell()
          .storeUint(BigInt(i + 1) << 200n, 256)
          .endCell()
      : beginCell()
          .storeUint(i % 16384, 14)
          .storeUint(1_000_000_000, 41)
          .storeAddress(contracts.controller)
          .storeUint(BigInt(i + 1), 64)
          .storeUint(1n, 64)
          .storeUint((3n << 246n) | BigInt(i % 1024), 248)
          .endCell();
    const body = beginCell()
      .storeUint(OP.Access, 32)
      .storeUint(key, 256)
      .storeUint(BigInt(i + 1), 64)
      .storeUint(name ? 3 : 4, 8)
      .storeUint(FIRST_BITS, 8)
      .storeAddress(null)
      .storeUint(key, 256)
      .storeBit(true)
      .storeBit(true)
      .storeRef(value)
      .endCell();
    const message = internal({
      from: contracts.collection,
      to,
      value: toNano('0.3'),
      body,
      stateInit: i === 0 ? init : undefined,
    });
    const contract = await chain.getContract(to);
    chain.increaseLt();
    let tx;
    try {
      tx = await contract.receiveMessage(message, { now: chain.now });
    } catch (error) {
      samples.push({ entries: i, error: String(error.message ?? error).slice(0, 160) });
      break;
    }
    if (tx.description.aborted) {
      samples.push({ entries: i, aborted: true, exit: tx.description.computePhase?.exitCode });
      break;
    }
    lastTx = tx;
    firstGas ??= tx.description.computePhase?.gasUsed ?? 0n;
    if ((i + 1) % step === 0 || i + 1 === upTo) {
      const size = accountStateSize(contract);
      samples.push({
        entries: i + 1,
        bytes: size.bytes,
        cells: size.cells,
        bits: size.bits,
        gas: (tx.description.computePhase?.gasUsed ?? 0n).toString(),
        withinLimit: size.cells <= maxAccountCells,
        boc: contract.accountState.state.data.toBoc().length,
      });
      if (size.cells > maxAccountCells) break;
    }
  }
  const contract = await chain.getContract(to);
  const final = accountStateSize(contract);
  return {
    kind,
    pageSize: PAGE_SIZE,
    firstGas: firstGas?.toString(),
    lastGas: (lastTx?.description.computePhase?.gasUsed ?? 0n).toString(),
    samples,
    final,
    limit: maxAccountCells,
    bytesPerEntry:
      samples.length > 1
        ? (samples.at(-1).bytes - samples[0].bytes) / (samples.at(-1).entries - samples[0].entries)
        : null,
  };
}
