import { execFileSync } from 'node:child_process';
import {
  collectionHashes,
  checkPeer,
  serviceLayout,
  geometryValidators,
  supportsGeometryMint,
} from '../protocol/contract-releases.mjs';
import { checkedCode, checkPool, checkQuote, checkRoute } from '../protocol/verify-contracts.mjs';
import { readFileSync } from 'node:fs';
import { join, posix } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { Address, beginCell, Cell, contractAddress, storeStateInit, toNano } from '@ton/core';
import { runTolkCompiler } from '@ton/tolk-js';
import { tonNetwork } from '../protocol/network.mjs';
import { nodeEngine } from '../build/data-engine.mjs';
import { monitor, getterValues } from '../chain/collection-monitor.mjs';
import { registryData, registryLookup, authorize, resume, setPreview } from '../protocol/collection-registry.mjs';
import { controllerData, setPricing } from '../protocol/mint-controller.mjs';
import { pricingData, policy, itemStorage } from '../protocol/mint-pricing.mjs';
import { canvasEngine } from '../build/canvas-engine.mjs';
import {
  canvasBudget,
  submission,
  validationAllowance,
  validatorData,
  expireScan,
} from '../protocol/drawing-validator.mjs';
import {
  acceptAdminBody,
  acceptOfferBody,
  actionAllowance,
  cancelOfferBody,
  collectionData,
  nominateAdminBody,
  offerAllowance,
  placeOfferBody,
  reclaimBody,
  retryAckBody,
  setConfigBody,
  setItemTemplateBody,
  setValidatorBody,
  validName,
  nameRule,
} from '../protocol/client.mjs';
import {
  checkTargets,
  createTonRpc,
  adminCommands,
  validatorRolloutCommand,
  walletVersions,
} from './testnet-local-sign.mjs';

const help = `Usage: node ton/testnet.mjs COMMAND [OPTIONS]
  plan-collection TREASURY ADMIN VALIDATOR_RELEASE MINT_TON [FUNDING]
  plan-controller COLLECTION ADMIN VALIDATOR TREASURY MINT_TON [FUNDING]
  plan-services COLLECTION ADMIN TREASURY MINT_TON INSTANCE SOURCE [FUNDING]
      Testnet only. Use a fresh nonzero uint32 INSTANCE on every replacement.
      SOURCE: HEAD or a Git commit hash. Compiled service hashes must be approved for the Collection.
      Checks Collection and unused service addresses. Verify deployment before handover.
      Use the new get_quote revision, not the previous quote or an assumed 1.
  plan-authorize COLLECTION CONTROLLER   Verify the replacement or use the zero address to revoke
  plan-policy PRICING TREASURY MINT_TON MINT_PAUSED [FUNDING [TARGETS]]
      FUNDING: YEARS COLLECTION CONTROLLER VALIDATOR WORKERS PRICING DRAWINGS NAMES (amounts in GRAM)
      Defaults: 100 Item years; ceilings 0.005 0.001 0.003 0.005 0.001 0.0175 0.0175 (0.05 GRAM total).
      TARGETS: COLLECTION CONTROLLER VALIDATOR WORKERS PRICING THRESHOLD_PERCENT MARGIN_PERCENT REGISTRY_YEARS
      Defaults: 1.1 0.25 0.10 0.25 0.10 75 10 100. Omitted settings are retained on policy updates.
      Older fixed-split services pay the full allocations and cannot accept TARGETS.
  plan-set-pricing CONTROLLER PRICING
  plan-validator VALIDATOR_RELEASE ADMIN
  plan-set-validator CONTROLLER VALIDATOR
  plan-drain CONTROLLER ROUTE PAUSED
  plan-handover COLLECTION OLD_CONTROLLER NEW_CONTROLLER   Read frozen permits; one hour window
  plan-retire SERVICE SUCCESSOR           Final, same-role replacement only; repeat for late surplus
      Drain and settle Controller, pause Pricing, finish scans, then retire unused services.
      Check validator-capacity until funded slots clear. Retry after busy workers finish.
  validator-capacity VALIDATOR             Read reservations, worker addresses and funding health
      Query each worker address separately; expire a job on the account that holds it.
  plan-expire-scan VALIDATOR JOB           Release an expired validation and request its refund
      Attaches 0.05 TON; any depleted cleanup reserve (up to 0.02 TON) and fees come from it.
  plan-preview COLLECTION HTTPS_PREFIX EXTENSION
  plan-mint CONTROLLER ROUTE PRICING REVISION MINT_FEE_TON UNIT_NANO ITEM_CODE_CELLS NAME FILE.vma
      Use storageUnitNano and itemCodeCells from collection-status. Rechecks the live testnet route and quote.
      Validate canonical VMA and derive its geometry ID with Wasm; require one wallet message.
  plan-resume COLLECTION DRAWING_ID
  plan-recover CONTROLLER REQUEST_SEQ    Fund an overdue recovery on the original Controller
  collection-status COLLECTION                  Read the current mint route, terms and funding health
      Both reports use nanoGRAM. Coverage assumes unchanged rent and account size, without new funding.
  drawing-claim COLLECTION DRAWING_ID
  resolve-name COLLECTION NAME
  plan-* commands are unsigned testnet plans only. Authorize after deployment.
  Set VIMMER_TON_COLLECTION_CODE_HASH to the collection codeHash returned by plan-collection.
  Legacy collection commands:
  deploy TREASURY ADMIN [VALIDATOR_RELEASE [MINT_TON [PLACEMENT_TON [SALE_BPS]]]] [--only collection]
  deploy-validator RELEASE [ENTRY]        Deploy only a validator; default entry is validator-v1
  deploy-and-set-validator COLLECTION RELEASE [ENTRY]
                                          Deploy, verify and switch with one recovery phrase prompt
  set-validator COLLECTION VALIDATOR      Admin only; affects new on-chain mint requests
  validator COLLECTION                    Read the active validator address
  status COLLECTION
  claim COLLECTION DRAWING_ID
  resolve COLLECTION NAME
  mint-request COLLECTION REQUEST_SEQ
  market ITEM
  next-offer ITEM [AFTER_KEY]
  config COLLECTION TREASURY MINT_TON PLACEMENT_TON SALE_BPS MINT_PAUSED OFFERS_PAUSED
  nominate-admin COLLECTION SUCCESSOR
  accept-admin COLLECTION
  set-item-template COLLECTION [CODE.boc]  Future mints only; defaults to compiling item.tolk
  reclaim-mint COLLECTION REQUEST_SEQ      Reclaim a timed-out validation (not an offer)
  retry-ack COLLECTION DRAWING_ID          Retry acknowledgment from an initialized item
  offer COLLECTION DRAWING_ID NONCE OWNER_EPOCH REVISION PRICE_TON PLACEMENT_FEE_TON
  accept ITEM OFFER_KEY
  cancel ITEM OFFER_KEY
Pause flags are 0 or 1. IDs/keys can be decimal or 0x-prefixed hex.
Deploy defaults: validator release 1, mint fee 1 TON, placement fee 0.02 TON, sale fee 500 bps.
The release selects the validator deployment address.
The sale fee goes to the treasury (500 bps = 5% of a sale); it is not an NFT royalty.
Validator entries are names such as validator-v2 (without .tolk) and must preserve Check/Verdict.
An older collection without validator rotation needs a fresh deployment before using set-validator.
Item templates must preserve the collection/item ABI; deploy a new release for breaking changes.
VIMMER_TON_NETWORK selects testnet (default) or mainnet. Plans are unsigned by default.
Mainnet requires mainnet-friendly addresses. --send uses real TON on mainnet.
--send requests a wallet signature using your public
HTTPS TONCONNECT_MANIFEST_URL and optional TONCONNECT_WALLET (default Tonkeeper).
Testnet only: local signing for deploy, deploy-validator, nominate-admin, accept-admin and set-validator:
  --local-sign --signer TESTNET_ADDRESS [--wallet-version w5r1|v4r2] --broadcast
  Use testnet-only friendly addresses for signing and for collection admin commands.
  Review and confirm in the terminal, then enter the 24 recovery words one at a time (hidden).
  Requires an already active wallet. Default: w5r1 (default testnet wallet configuration).
  V4R2 signatures are not network-bound; use a dedicated testnet wallet.
  Never pass a phrase as an argument.
deploy-and-set-validator is testnet only; use the same local-sign flags to send.
  Both transactions come from the collection admin. If the expected validator is active,
  skip deployment. If verification fails, do not switch. --send is not supported.
--only collection skips validator deployment; signing requires the expected validator to be active.
A full deploy submits both messages together, then checks each contract separately for up to 60 seconds.
Use --verify with the same deploy arguments (and no signing options) to check again without sending.`;
const dir = fileURLToPath(new URL('..', import.meta.url));
const cliNetwork = () => tonNetwork(process.env.VIMMER_TON_NETWORK ?? 'testnet');
function parseAddress(value, network) {
  if (!network.testOnly && (!Address.isFriendly(value) || Address.parseFriendly(value).isTestOnly)) {
    throw Error('Use a mainnet friendly address on mainnet');
  }
  return Address.parse(value);
}
const boc = c => c.toBoc().toString('base64');
const uint = (value, bits) => {
  if (!/^(?:[0-9]+|0x[0-9a-f]+)$/i.test(value) || BigInt(value) >= 1n << BigInt(bits))
    throw Error(`Expected uint${bits}`);
  return BigInt(value);
};
const coins = s => {
  if (!/^\d+(?:\.\d{1,9})?$/.test(s)) throw Error('Invalid TON amount');
  return toNano(s);
};
const flag = s => {
  if (s !== '0' && s !== '1') throw Error('Pause flags must be 0 or 1');
  return s === '1';
};
export function code(name) {
  return compile(name, f => readFileSync(join(dir, f), 'utf8'));
}

async function compile(name, fsReadCallback) {
  const r = await runTolkCompiler({ entrypointFileName: `contracts/nft/${name}.tolk`, fsReadCallback });
  if (r.status !== 'ok') throw Error(r.message);
  return Cell.fromBase64(r.codeBoc64);
}
// Resolve once so every import comes from the same tree. Only Tolk source
// is read from the selected commit; the compiler and tooling stay local.
async function compileServices(ref, collection) {
  if (ref !== 'HEAD' && !/^[0-9a-f]{7,40}$/i.test(ref)) throw Error('Expected HEAD or a Git commit hash');
  const git = (...args) => execFileSync('git', ['--no-replace-objects', ...args], { cwd: dir, encoding: 'utf8' });
  const commit = git('rev-parse', '--verify', '--end-of-options', ref + '^{commit}').trim();
  const sources = new Map();
  function source(file) {
    const path = posix.normalize(file);
    if (!path.startsWith('contracts/nft/') || !path.endsWith('.tolk')) throw Error('Unexpected contract path');
    if (!sources.has(path)) sources.set(path, git('cat-file', 'blob', commit + ':ton/' + path));
    return sources.get(path);
  }
  // Historical service plans must use the source layout at the selected commit.
  const directory = git('ls-tree', '--full-tree', '-d', '--name-only', commit, 'ton/contracts/nft/mint').trim()
    ? 'mint'
    : 'core';
  const binaries = {},
    hashes = {};
  for (const role of ['validator', 'pricing', 'controller']) {
    binaries[role] = await compile(directory + '/' + role, source);
    hashes[role] = binaries[role].hash().toString('hex');
  }
  return { ...binaries, ...serviceLayout(collection, hashes) };
}

// Compile local trust anchors, never candidate code received from an RPC.
let anchors;
function mintCode() {
  return (anchors ??= Promise.all(
    ['initializer', 'page', 'item'].map(async role => [role, (await code('mint/' + role)).hash().toString('hex')]),
  ).then(Object.fromEntries));
}

export async function plan([cmd, ...args], { only, network = 'testnet', read = getter, getState } = {}) {
  if (cmd === 'plan-core') cmd = 'plan-collection'; // Existing deployment scripts.
  const target = tonNetwork(network);
  const str = (address, bounceable = true) => address.toString({ testOnly: target.testOnly, bounceable });
  const parse = value => parseAddress(value, target);
  if (only !== undefined && (cmd !== 'deploy' || only !== 'collection'))
    throw Error('--only collection is supported only for deploy');
  if (cmd.startsWith('plan-') && !target.testOnly) throw Error('Deployment plans are testnet-only');
  const arity = {
    'plan-collection': [4, 12],
    'plan-services': [6, 14],
    'plan-controller': [5, 13],
    'plan-authorize': [2],
    'plan-policy': [4, 12, 20],
    'plan-preview': [3],
    'plan-mint': [9],
    'plan-set-pricing': [2],
    'plan-validator': [2],
    'plan-set-validator': [2],
    'plan-drain': [3],
    'plan-handover': [3],
    'plan-retire': [2],
    'plan-expire-scan': [2],
    'plan-resume': [2],
    'plan-recover': [2],
    deploy: [2, 3, 4, 5, 6],
    config: [7],
    'deploy-validator': [1, 2],
    'set-validator': [2],
    'nominate-admin': [2],
    'accept-admin': [1],
    'set-item-template': [1, 2],
    'reclaim-mint': [2],
    'retry-ack': [2],
    offer: [7],
    accept: [2],
    cancel: [2],
  };
  if (!Object.hasOwn(arity, cmd) || !arity[cmd].includes(args.length)) throw Error(help);
  const [a, b, c, d, e, f, g] = args,
    messages = [],
    contracts = {};
  function funding(start) {
    if (args.length === start) return undefined;
    const years = Number(uint(args[start], 16));
    const [collection, controller, validator, workers, pricing, drawings, names] = args
      .slice(start + 1, start + 8)
      .map(coins);
    return { years, collection, controller, validator, workers, pricing, drawings, names };
  }
  const state = getState ?? createTonRpc(network).getState;
  const verify = async (value, role) => checkedCode(await state(parse(value)), role);
  // Prior byte-keyed claims cannot be migrated by a service rotation.
  async function checkIdentity(controller) {
    const [active] = await read(controller, 'get_validator');
    const hash = await verify(str(active.beginParse().loadAddress()), 'validator');
    if (!geometryValidators.includes(hash)) throw Error('Use a fresh collection for geometry IDs');
  }
  async function route(root, replacement) {
    const io = { state, read: (address, method) => read(str(address), method), expected: await mintCode() };
    const result = await checkRoute(root, io, replacement);
    if (!result.geometryMint) throw Error('Validator does not support VMA 1 geometry identity');
    if (result.mintPaused) throw Error('Controller is draining or Pricing is paused');
    return result;
  }
  const send = (body, value = actionAllowance) =>
    messages.push({ address: str(parse(a)), amount: value.toString(), payload: boc(body) });
  function deploy(name, init, value) {
    const address = contractAddress(0, init);
    contracts[name] = { address: str(address), codeHash: init.code.hash().toString('hex') };
    messages.push({
      address: str(address, false),
      amount: coins(value).toString(),
      stateInit: boc(beginCell().store(storeStateInit(init)).endCell()),
    });
    return address;
  }
  const deployValidator = (validatorCode, release) =>
    deploy('validator', { code: validatorCode, data: beginCell().storeUint(release, 32).endCell() }, '0.15');
  switch (cmd) {
    case 'plan-collection': {
      const [validatorCode, itemCode, registry, controller, pricer, initializer, page] = await Promise.all(
        [
          'mint/validator',
          'mint/item',
          'mint/collection',
          'mint/controller',
          'mint/pricing',
          'mint/initializer',
          'mint/page',
        ].map(code),
      );
      const validator = deploy(
        'validator',
        { code: validatorCode, data: validatorData(uint(c, 32), parse(b)) },
        '0.35',
      );
      const pricing = deploy(
        'pricing',
        { code: pricer, data: pricingData(parse(b), parse(a), coins(d), funding(4)) },
        '0.1',
      );
      // No issuer until the admin explicitly authorizes the deployed controller.
      const collection = deploy(
        'collection',
        {
          code: registry,
          data: registryData(parse(b), new Address(0, Buffer.alloc(32)), itemCode, initializer, page, network),
        },
        '0.4',
      );
      deploy(
        'controller',
        { code: controller, data: controllerData(collection, parse(b), validator, pricing) },
        '0.25',
      );
      break;
    }
    case 'plan-services': {
      const root = parse(a),
        admin = parse(b),
        treasury = parse(c),
        price = coins(d);
      const instance = uint(e, 32);
      if (!instance) throw Error('Use a fresh nonzero deployment instance');
      const policy = funding(6);
      const collection = await state(root);
      if (collection.state !== 'active' || !collection.code) throw Error('Incompatible Collection');
      const expected = Cell.fromBase64(collection.code).hash().toString('hex');
      if (!collectionHashes.includes(expected)) throw Error('Incompatible Collection');
      const release = await compileServices(f, expected);
      // Layouts without a dedicated field use the initial Pricing revision.
      // No policy or quote format depends on the deployment order.
      const field = release.instanceField ? instance : null;
      const revision = release.instanceField ? 1n : instance + 1n;
      const dynamic = release.settlement;
      const validator = deploy(
        'validator',
        { code: release.validator, data: validatorData(instance, admin, dynamic ? undefined : 60_000_000n) },
        dynamic ? '0.35' : '0.15',
      );
      const pricing = deploy(
        'pricing',
        {
          code: release.pricing,
          data: pricingData(admin, treasury, price, policy, field, revision, dynamic ? undefined : null),
        },
        dynamic ? '0.1' : '0.15',
      );
      deploy(
        'controller',
        { code: release.controller, data: controllerData(root, admin, validator, pricing, field, release.recovery) },
        dynamic ? '0.25' : '0.4',
      );
      const targets = Object.entries(contracts).map(([name, value]) => ({ name, address: parse(value.address) }));
      await checkTargets({ messages: targets }, state);
      break;
    }
    case 'plan-controller': {
      await verify(a, 'collection');
      const checker = await verify(c, 'validator');
      if (!supportsGeometryMint(checker)) throw Error('Incompatible Validator identity');
      checkPeer((await code('mint/controller')).hash().toString('hex'), 'validator', checker);
      checkPool(await read(c, 'get_pool'), await read(c, 'get_limits'), checker);
      const pricing = deploy(
        'pricing',
        { code: await code('mint/pricing'), data: pricingData(parse(b), parse(d), coins(e), funding(5)) },
        '0.1',
      );
      deploy(
        'controller',
        { code: await code('mint/controller'), data: controllerData(parse(a), parse(b), parse(c), pricing) },
        '0.25',
      );
      break;
    }
    case 'plan-validator':
      deploy('validator', { code: await code('mint/validator'), data: validatorData(uint(a, 32), parse(b)) }, '0.35');
      break;
    case 'plan-set-validator': {
      const checker = await verify(b, 'validator');
      checkPeer(await verify(a, 'controller'), 'validator', checker);
      if (!supportsGeometryMint(checker)) throw Error('Incompatible Validator identity');
      checkPool(await read(b, 'get_pool'), await read(b, 'get_limits'), checker);
      await checkIdentity(a);
      send(setValidatorBody(parse(b)));
      break;
    }
    case 'plan-drain':
      await verify(a, 'controller');
      send(beginCell().storeUint(0x44524149, 32).storeUint(uint(b, 64), 64).storeBit(flag(c)).endCell());
      break;
    case 'plan-retire': {
      const source = parse(a),
        dest = parse(b);
      if (source.equals(dest) || dest.workChain !== 0) throw Error('Expected a different basechain successor');
      const [role, scope] = await read(a, 'get_migration');
      const [next, target, retired] = await read(b, 'get_migration');
      if (
        !role ||
        role !== next ||
        retired !== 0n ||
        !scope.beginParse().loadAddress().equals(target.beginParse().loadAddress())
      ) {
        throw Error('Incompatible retirement destination');
      }
      const component = new Map([
        [0x4354524cn, 'controller'],
        [0x50524943n, 'pricing'],
        [0x56414c32n, 'validator'],
      ]).get(role);
      if (!component) throw Error('Unknown migration role');
      await verify(a, component);
      await verify(b, component);
      if (component === 'controller') {
        const collection = scope.beginParse().loadAddress();
        await verify(str(collection), 'collection');
        const [live] = await read(str(collection), 'get_mint_controller');
        if (!live.beginParse().loadAddress().equals(dest)) throw Error('Successor is not the active Controller');
      }
      send(beginCell().storeUint(0x52455452, 32).storeAddress(dest).endCell());
      break;
    }
    case 'plan-handover': {
      const current = parse(b),
        next = parse(c),
        root = parse(a);
      const address = cell => cell.beginParse().loadAddress();
      await verify(b, 'controller');
      const [epoch, , chainTime] = await read(a, 'get_handover');
      if (current.equals(next) || !address((await read(a, 'get_mint_controller'))[0]).equals(current)) {
        throw Error('Unexpected current controller');
      }
      await route(root, next);
      await checkIdentity(b);
      const [paused, snapshot] = await read(b, 'get_drain');
      if (paused !== -1n) throw Error('Drain the current controller first');
      const body = beginCell()
        .storeUint(0x47524345, 32)
        .storeUint(epoch, 64)
        .storeAddress(current)
        .storeAddress(next)
        .storeUint(chainTime + 3600n, 32)
        .storeSlice(snapshot.beginParse())
        .endCell();
      const seen = new Set();
      function count(cell) {
        const key = cell.hash().toString('hex');
        if (seen.has(key)) return;
        seen.add(key);
        if (seen.size > 512) throw Error('Too many requests; allow more to finish before handover');
        cell.refs.forEach(count);
      }
      count(body);
      send(body);
      break;
    }
    case 'plan-set-pricing':
      checkPeer(await verify(a, 'controller'), 'pricing', await verify(b, 'pricing'));
      checkQuote(await read(b, 'get_quote'));
      send(setPricing(parse(b)));
      break;
    case 'plan-authorize': {
      const next = parse(b);
      if (next.equals(new Address(0, Buffer.alloc(32)))) await verify(a, 'collection');
      else {
        await route(parse(a), next);
        const [active] = await read(a, 'get_mint_controller');
        const current = active.beginParse().loadAddress();
        if (!current.equals(new Address(0, Buffer.alloc(32)))) await checkIdentity(str(current));
      }
      send(authorize(next));
      break;
    }
    case 'plan-policy': {
      let targets;
      if (args.length === 20) {
        const [collection, controller, validator, workers, pricing] = args.slice(12, 17).map(coins);
        targets = {
          collection,
          controller,
          validator,
          workers,
          pricing,
          threshold: Number(uint(args[17], 8)),
          margin: Number(uint(args[18], 8)),
          registryYears: Number(uint(args[19], 16)),
        };
      }
      send(policy(parse(b), coins(c), flag(d), funding(4), targets));
      await verify(a, 'pricing');
      if (targets && !(await read(a, 'get_quote'))[8]) throw Error('Pricing does not support replenishment targets');
      break;
    }
    case 'plan-preview': {
      if (!/^https:\/\/[!-~]+\/$/.test(b) || !/^\.[a-z0-9]+$/.test(c) || b.length + c.length > 62)
        throw Error('Invalid preview URL');
      await verify(a, 'collection');
      send(setPreview(b, c));
      break;
    }
    case 'plan-expire-scan':
      send(expireScan(uint(b, 64)));
      break;
    case 'plan-resume':
      send(resume(uint(b, 256)));
      break;
    case 'plan-recover': {
      const seq = uint(b, 64);
      const [payer, due, , now] = await read(a, 'get_recovery', [num(seq)]);
      if (now < due) throw Error('Request is not due for recovery');
      send(
        beginCell()
          .storeUint(0x52435652, 32)
          .storeUint(seq, 64)
          .storeAddress(payer.beginParse().loadAddress())
          .endCell(),
      );
      break;
    }
    case 'deploy': {
      const [validatorCode, itemCode, collectionCode] = await Promise.all(
        ['validator-v1', 'item', 'collection'].map(code),
      );
      const release = uint(c ?? '1', 32);
      const validator = deployValidator(validatorCode, release);
      // Bind the collection address to the release even when roles and fees stay the same.
      const economics = {
        treasury: parse(a),
        mintFee: coins(d ?? '1'),
        placementFee: coins(e ?? '0.02'),
        saleBps: uint(f ?? '500', 16),
      };
      deploy(
        'collection',
        { code: collectionCode, data: collectionData(itemCode, validator, parse(b), economics) },
        '0.4',
      );
      break;
    }
    case 'deploy-validator': {
      const entry = b ?? 'validator-v1';
      if (!/^validator-[a-z0-9]+(?:-[a-z0-9]+)*$/.test(entry))
        throw Error('Expected a validator entry name such as validator-v2');
      deployValidator(await code(entry), uint(a, 32));
      break;
    }
    case 'set-validator': {
      const next = parse(b);
      if (next.equals(parse(a))) throw Error('Validator must be separate from the collection');
      send(setValidatorBody(next));
      break;
    }
    case 'config':
      send(
        setConfigBody({
          treasury: parse(b),
          mintFee: coins(c),
          placementFee: coins(d),
          saleBps: uint(e, 16),
          mintPaused: flag(f),
          offersPaused: flag(g),
        }),
      );
      break;
    case 'nominate-admin':
      send(nominateAdminBody(parse(b)));
      break;
    case 'accept-admin':
      send(acceptAdminBody());
      break;
    case 'set-item-template':
      send(setItemTemplateBody(b ? Cell.fromBase64(readFileSync(b).toString('base64')) : await code('item')));
      break;
    case 'plan-mint': {
      const bytes = readFileSync(args[8]);
      const work = canvasEngine().validate_mint_vma(bytes, canvasBudget.bytes, canvasBudget.strokes);
      await verify(a, 'controller');
      const config = await read(a, 'get_config');
      const active = await route(config[4].beginParse().loadAddress());
      if (
        !active.controller.equals(parse(a)) ||
        !active.pricing.equals(parse(c)) ||
        active.route !== uint(b, 64) ||
        active.revision !== uint(d, 64) ||
        active.mintFee !== coins(e) ||
        active.unit !== uint(f, 120) ||
        active.codeCells !== uint(g, 16)
      )
        throw Error('Stale mint quote');
      contracts.drawingId = '0x' + Buffer.from(canvasEngine().drawing_id(bytes)).toString('hex');
      const mint = submission(bytes, active.controller, {
        id: BigInt(contracts.drawingId),
        route: active.route,
        revision: active.revision,
        handle: args[7],
        template: active.template,
      });
      messages.push({
        address: str(parse(c)),
        amount: String(
          coins(e) +
            validationAllowance(canvasEngine().validator_plan, bytes, work, mint, active.compact, active.strokes) +
            itemStorage(mint, uint(f, 120), uint(g, 16)),
        ),
        payload: boc(mint),
      });
      break;
    }
    case 'reclaim-mint':
      send(reclaimBody(uint(b, 64)));
      break;
    case 'retry-ack':
      send(retryAckBody(uint(b, 256)));
      break;
    case 'offer': {
      const price = coins(f);
      if (price <= 0n) throw Error('Offer price must be greater than zero');
      send(
        placeOfferBody({ id: uint(b, 256), nonce: uint(c, 64), epoch: uint(d, 64), revision: uint(e, 64), price }),
        price + coins(g) + offerAllowance,
      );
      break;
    }
    case 'accept':
      send(acceptOfferBody(uint(b, 256)));
      break;
    case 'cancel':
      send(cancelOfferBody(uint(b, 256)));
      break;
  }
  return {
    contracts,
    transaction: {
      network: target.chain,
      validUntil: Math.floor(Date.now() / 1000) + 600,
      messages: only === 'collection' ? messages.slice(1) : messages,
    },
  };
}

export async function planValidatorRollout([collection, release, entry, ...extra], { only } = {}) {
  if (!collection || !release || extra.length || only !== undefined) throw Error(help);
  const deployment = await plan(['deploy-validator', release, ...(entry === undefined ? [] : [entry])]);
  const rotation = await plan(['set-validator', collection, deployment.contracts.validator.address]);
  return { deployment, rotation };
}

const num = n => ['num', n.toString()];
const str = address => address.toString({ testOnly: cliNetwork().testOnly, bounceable: false });
const asAddress = cell => str(cell.beginParse().loadAddress());
const hex = n => '0x' + n.toString(16).padStart(64, '0');
async function getter(address, method, stack = []) {
  const network = cliNetwork();
  const res = await fetch(network.origin + '/api/v2/runGetMethod', {
    method: 'POST',
    redirect: 'error',
    signal: AbortSignal.timeout(15000),
    headers: {
      'content-type': 'application/json',
      ...(process.env.TONCENTER_API_KEY ? { 'X-API-Key': process.env.TONCENTER_API_KEY } : {}),
    },
    body: JSON.stringify({ address: parseAddress(address, network).toRawString(), method, stack }),
  });
  const reply = await res.json();
  if (!res.ok || !reply.ok || ![0, 1].includes(reply.result.exit_code))
    throw Error(`${network.name} getter failed: ${method}`);
  return getterValues(reply.result.stack);
}
async function sign(tx) {
  const manifestUrl = process.env.TONCONNECT_MANIFEST_URL;
  if (!manifestUrl || new URL(manifestUrl).protocol !== 'https:')
    throw Error('Set TONCONNECT_MANIFEST_URL to your public HTTPS manifest');
  const network = cliNetwork();
  if (network.chain !== tx.network) throw Error('Transaction network mismatch');
  const { TonConnect, isWalletInfoRemote } = await import('@tonconnect/sdk');
  const ram = new Map();
  const sdk = new TonConnect({
    manifestUrl,
    storage: {
      getItem: async k => ram.get(k) ?? null,
      setItem: async (k, v) => {
        ram.set(k, v);
      },
      removeItem: async k => {
        ram.delete(k);
      },
    },
  });
  sdk.setConnectionNetwork(network.chain);
  const name = process.env.TONCONNECT_WALLET ?? 'Tonkeeper';
  const wallet = (await sdk.getWallets()).find(
    w => isWalletInfoRemote(w) && w.name.toLowerCase() === name.toLowerCase(),
  );
  if (!wallet) throw Error(`No remote TON Connect wallet named ${name}`);
  let off;
  try {
    const ready = new Promise((resolve, reject) => {
      off = sdk.onStatusChange(w => {
        if (w) resolve(w);
      }, reject);
    });
    console.error(
      `Open this link in your ${network.name.toUpperCase()} wallet:`,
      sdk.connect({ universalLink: wallet.universalLink, bridgeUrl: wallet.bridgeUrl }),
    );
    const { account } = await ready;
    if (account.chain !== network.chain) throw Error(`Refusing non-${network.name} wallet`);
    const receipt = await sdk.sendTransaction({
      ...tx,
      from: account.address,
      validUntil: Math.floor(Date.now() / 1000) + 300,
    });
    console.log(
      `Wallet submitted; verify execution on ${network.name}. Signed message hash:`,
      Cell.fromBase64(receipt.boc).hash().toString('hex'),
    );
  } finally {
    off?.();
    if (sdk.connected) await sdk.disconnect();
  }
}
export function deploymentOptions(args) {
  const command = [],
    options = {};
  for (let i = 0; i < args.length; i++) {
    const flag = args[i];
    if (!flag.startsWith('--')) {
      command.push(flag);
      continue;
    }
    if (!['--send', '--local-sign', '--signer', '--wallet-version', '--broadcast', '--only', '--verify'].includes(flag))
      throw Error('Unknown option; see --help');
    const key = flag.slice(2);
    if (Object.hasOwn(options, key)) throw Error('Duplicate option; see --help');
    if (['--signer', '--only', '--wallet-version'].includes(flag)) {
      const value = args[++i];
      if (!value || value.startsWith('--')) throw Error(`${flag} requires a value`);
      options[key] = value;
    } else options[key] = true;
  }
  if (command[0]?.startsWith('plan-') && Object.keys(options).length) throw Error('Deployment plans are unsigned only');
  const isDeployment = ['deploy', 'deploy-validator'].includes(command[0]);
  const isRollout = command[0] === validatorRolloutCommand;
  if (isRollout && options.send) throw Error('Use --local-sign to submit a validator rollout; --send is not supported');
  if (
    options.verify &&
    (!isDeployment ||
      options.send ||
      options['local-sign'] ||
      options.signer ||
      options.broadcast ||
      options['wallet-version'])
  ) {
    throw Error('--verify requires a deployment command without signing options');
  }
  if (options['local-sign']) {
    if (options.send) throw Error('Choose either --send or --local-sign');
    if (!isDeployment && !isRollout && !adminCommands.includes(command[0]))
      throw Error('Local signing is only available for deployments and collection admin rotation commands');
    if (!options.signer || !options.broadcast)
      throw Error('Local signing requires --signer TESTNET_ADDRESS and --broadcast');
    if (options['wallet-version'] && !walletVersions.includes(options['wallet-version']))
      throw Error('Expected --wallet-version w5r1 or v4r2');
  } else if (options.signer || options.broadcast || options['wallet-version'])
    throw Error('--signer, --broadcast and --wallet-version require --local-sign');
  return { command, options };
}

async function verify(plan) {
  const { printDeploymentVerification } = await import('./testnet-deploy-verify.mjs');
  if (!(await printDeploymentVerification(plan))) process.exitCode = 1;
}

async function registryRead(destination, method, values) {
  const data = await getter(destination, method, values.map(num));
  if (method === 'get_registry') data[2] = asAddress(data[2]);
  return data;
}

async function main(args) {
  if (!args.length || args.includes('--help')) {
    console.log(help);
    return;
  }
  // Accept the original read commands in existing monitoring scripts.
  if (args[0] === 'core-status') args[0] = 'collection-status';
  if (args[0] === 'core-claim') args[0] = 'drawing-claim';
  if (args[0] === 'core-resolve') args[0] = 'resolve-name';
  if (['validator-capacity', 'collection-status'].includes(args[0]) && args.length === 2) {
    const network = cliNetwork();
    const address = parseAddress(args[1], network);
    const snapshot = await monitor(network.name, { engine: nodeEngine(), apiKey: process.env.TONCENTER_API_KEY });
    const report =
      args[0] === 'collection-status' ? await snapshot.collectionStatus(address) : await snapshot.capacity(address);
    console.dir(report, { depth: null });
    return;
  }
  if (args[0] === 'status' && args.length === 2) {
    const [revision, admin, treasury, mintFeeNano, placementFeeNano, saleBps, mintPaused, offersPaused] = await getter(
      args[1],
      'get_config',
    );
    const [itemTemplate] = await getter(args[1], 'item_template_hash');
    console.log({
      revision,
      admin: asAddress(admin),
      treasury: asAddress(treasury),
      mintFeeNano,
      placementFeeNano,
      saleBps,
      mintPaused: mintPaused === 1n,
      offersPaused: offersPaused === 1n,
      itemTemplate: hex(itemTemplate),
    });
    return;
  }
  if (args[0] === 'validator' && args.length === 2) {
    const [active] = await getter(args[1], 'get_validator');
    console.log({ validator: asAddress(active) });
    return;
  }
  if (['claim', 'drawing-claim'].includes(args[0]) && args.length === 3) {
    const id = uint(args[2], 256);
    const stack = [num(id)];
    const state =
      args[0] === 'drawing-claim'
        ? await registryLookup(registryRead, args[1], id)
        : (await getter(args[1], 'claim_status', stack))[0];
    const item = state === 0n ? null : asAddress((await getter(args[1], 'get_nft_address_by_index', stack))[0]);
    console.log({ status: ['absent or validating', 'pending item', 'minted'][Number(state)], item });
    return;
  }
  if (['resolve', 'resolve-name'].includes(args[0]) && args.length === 3) {
    if (!validName(args[2])) throw Error(nameRule);
    const name = text => beginCell().storeStringTail(text).endCell();
    const id =
      args[0] === 'resolve-name'
        ? await registryLookup(
            registryRead,
            args[1],
            BigInt('0x' + name(args[2].toLowerCase()).hash().toString('hex')),
            true,
          )
        : (await getter(args[1], 'resolve_handle', [['tvm.Cell', boc(name(args[2]))]]))[0];
    console.log({ drawingId: id === -1n ? null : hex(id) });
    return;
  }
  if (args[0] === 'mint-request' && args.length === 3) {
    const [payer, feeNano, expiry, validator] = await getter(args[1], 'get_mint_request', [num(uint(args[2], 64))]);
    console.log({
      payer: asAddress(payer),
      feeNano,
      reclaimAt: new Date(Number(expiry) * 1000).toISOString(),
      ...(validator ? { validator: asAddress(validator) } : {}),
    });
    return;
  }
  if (args[0] === 'market' && args.length === 2) {
    const [owner, epoch, escrowNano, lastSale] = await getter(args[1], 'get_market');
    console.log({ owner: asAddress(owner), epoch, escrowNano, lastSale: lastSale === -1n ? null : hex(lastSale) });
    return;
  }
  if (args[0] === 'next-offer' && [2, 3].includes(args.length)) {
    const [key, cell] = await getter(args[1], 'next_offer', [num(args.length === 2 ? -1n : uint(args[2], 256))]);
    if (key === -1n) {
      console.log('No more offers.');
      return;
    }
    const s = cell.beginParse();
    console.log({
      key: hex(key),
      buyer: str(s.loadAddress()),
      treasury: str(s.loadAddress()),
      priceNano: s.loadCoins(),
      saleBps: s.loadUint(16),
      ownerEpoch: s.loadUintBig(64),
    });
    return;
  }
  const { command, options } = deploymentOptions(args);
  const network = cliNetwork();
  if (!network.testOnly && (options['local-sign'] || command[0] === validatorRolloutCommand)) {
    throw Error('Local signing and combined validator rollout are testnet-only. Use TON Connect for mainnet.');
  }
  if (command[0] === validatorRolloutCommand) {
    const rollout = await planValidatorRollout(command.slice(1), { only: options.only });
    if (options['local-sign']) {
      const { signValidatorRollout } = await import('./testnet-local-sign.mjs');
      const codeHash = (await code('collection')).hash().toString('hex');
      await signValidatorRollout(rollout, command[1], codeHash, options.signer, options['wallet-version']);
    } else console.log(JSON.stringify(rollout, null, 2));
    return;
  }
  const result = await plan(command, { only: options.only, network: network.name });
  if (options.verify) {
    await verify(result);
    return;
  }
  if (options['local-sign']) {
    const { signLocally } = await import('./testnet-local-sign.mjs');
    const admin = adminCommands.includes(command[0]);
    const collectionCodeHash = admin ? (await code('collection')).hash().toString('hex') : undefined;
    await signLocally(result, options.signer, { command, collectionCodeHash, version: options['wallet-version'] });
    if (!admin) await verify(result);
    return;
  }
  console.log(JSON.stringify(result, null, 2));
  if (options.send) {
    if (['deploy', 'deploy-validator'].includes(command[0])) {
      const { checkTargets, createTonRpc, deploymentReview } = await import('./testnet-local-sign.mjs');
      await checkTargets(deploymentReview(result, network.name), createTonRpc(network.name).getState);
    }
    await sign(result.transaction);
    if (['deploy', 'deploy-validator'].includes(command[0])) await verify(result);
  }
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main(process.argv.slice(2)).catch(e => {
    console.error(e.message);
    process.exitCode = 1;
  });
}
