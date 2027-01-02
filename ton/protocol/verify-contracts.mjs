import { Address, Cell } from '@ton/core';
import {
  acceptsService,
  approvedService,
  bindsTemplate,
  checkPeer,
  collectionHashes,
  directoryHashes,
  embeddedClaimHashes,
  compactScan,
  supportsReceipts,
  supportsGeometryMint,
  validatorStrokes,
} from './contract-releases.mjs';
import { readTargets } from './mint-pricing.mjs';
import { canvasBudget } from './drawing-validator.mjs';

// The gallery, deployment check and unsigned plans must all apply the same
// trust checks. An ABI-compatible getter or matching cell count is not identity.
export function checkedCode(state, role, config) {
  const hash = state?.state === 'active' && state.code && Cell.fromBase64(state.code).hash().toString('hex');
  const valid =
    role === 'collection'
      ? (config?.directory ? hash === directoryHashes.directory : collectionHashes.includes(hash)) &&
        (!config || config.collectionCodeHash === hash)
      : config
        ? acceptsService(config, role, hash)
        : approvedService(role, hash);
  if (!hash || !valid) throw Error('Unexpected ' + role + ' code hash');
  return hash;
}

export function checkPool(pool, limits, hash) {
  const strokes = validatorStrokes(hash);
  if (pool[0] !== 0n || pool[1] !== 3n || pool[4] !== 0n) throw Error('Expected an active primary Validator');
  if (
    limits[0] !== BigInt(canvasBudget.bytes) ||
    !strokes ||
    strokes > canvasBudget.strokes ||
    limits[1] !== BigInt(strokes)
  ) {
    throw Error('Unexpected validator limits');
  }
  return strokes;
}

export function checkQuote(quote) {
  const [revision, treasury, price, paused, reserve, unit, years, allocation] = quote;
  if (quote[8]) readTargets(quote[8]);
  const split = allocation.beginParse();
  let total = 0n;
  for (let i = 0; i < 7; i++) total += split.loadCoins();
  const term = split.loadUintBig(16);
  split.endParse();
  if (
    revision < 1n ||
    treasury.beginParse().loadAddress().workChain !== 0 ||
    total !== reserve ||
    reserve > price ||
    unit <= 0n ||
    years <= 0n ||
    years !== term ||
    (paused !== 0n && paused !== -1n)
  )
    throw Error('Invalid mint funding terms');
}

export async function checkCollection(root, { state, read, config, expected }) {
  checkedCode(await state(root), 'collection', config);
  let registry;
  if (config?.directory) {
    const [routes] = await read(root, 'get_routes');
    if (routes.hash().toString('hex') !== config.directory.routes) throw Error('Unexpected registrar routes');
    const storage = config.directory.storageVersion;
    if (storage != null && storage !== 1) throw Error('Unknown registration storage');
    const page = (storage === 1 ? directoryHashes : embeddedClaimHashes)['ledger-page'];
    if (storage === 1 && Cell.fromBase64(config.directory.ledger).hash().toString('hex') !== page)
      throw Error('Unexpected claim page code');
    registry = [directoryHashes.installer, page, directoryHashes['registered-item']].map(h => BigInt('0x' + h));
  } else registry = await read(root, 'get_registry_code');
  for (const [i, role] of ['initializer', 'page'].entries()) {
    if (registry[i] !== BigInt('0x' + expected[role])) throw Error('Unexpected ' + role + ' code hash');
  }
  const [template] = await read(root, 'get_item_template');
  if (template.hash().toString('hex') !== expected.item) throw Error('Unexpected Item template');
  const seen = new Set();
  function count(cell) {
    const key = cell.hash().toString('hex');
    if (seen.has(key)) return;
    seen.add(key);
    if (seen.size > 256) throw Error('Invalid Item code size');
    cell.refs.forEach(count);
  }
  count(template);
  const [cells] = await read(root, 'get_item_cells');
  if (cells !== BigInt(seen.size)) throw Error('Invalid Item code size');
  return { codeCells: cells, original: registry[2] };
}

export async function checkRoute(root, io, replacement) {
  const { state, read, config, expected } = io;
  const { codeCells, original } = await checkCollection(root, io);
  if (config?.directory && replacement) throw Error('Directory controller is pinned');
  const controller = config?.directory
    ? Address.parse(config.directory.controller)
    : (replacement ?? (await read(root, 'get_mint_controller'))[0].beginParse().loadAddress());
  const issuer = checkedCode(await state(controller), 'controller', config);
  const [route, admin, p, v, collection, draining] = await read(controller, 'get_config');
  if (!collection.beginParse().loadAddress().equals(root)) throw Error('Controller is not bound to this collection');
  if (route < 1n || admin.beginParse().loadAddress().workChain !== 0 || ![0n, -1n].includes(draining)) {
    throw Error('Invalid Controller configuration');
  }
  const pricing = p.beginParse().loadAddress(),
    validator = v.beginParse().loadAddress();
  const pricer = checkedCode(await state(pricing), 'pricing', config);
  checkPeer(issuer, 'pricing', pricer);
  const checker = checkedCode(await state(validator), 'validator', config);
  checkPeer(issuer, 'validator', checker);
  if (!bindsTemplate(issuer) && original !== BigInt('0x' + expected.item)) throw Error('Unsupported Item template');
  const strokes = checkPool(await read(validator, 'get_pool'), await read(validator, 'get_limits'), checker);
  const quote = await read(pricing, 'get_quote');
  checkQuote(quote);
  return {
    controller,
    pricing,
    validator,
    geometryMint: supportsGeometryMint(checker),
    strokes,
    compact: compactScan(checker),
    route,
    revision: quote[0],
    mintFee: quote[2],
    unit: quote[5],
    years: Number(quote[6]),
    codeCells,
    draining: draining !== 0n,
    mintPaused: draining !== 0n || quote[3] !== 0n,
    receipts: supportsReceipts(issuer, pricer),
    template: bindsTemplate(issuer) ? BigInt('0x' + expected.item) : undefined,
  };
}
