import { beginCell, contractAddress, Dictionary, toNano } from '@ton/core';
import origins from '../../deploy/origins.json' with { type: 'json' };
import { lookupClaim } from './claim-storage.mjs';
import { directoryHashes, claimRegistrarReleases, singlePrefixRegistrar } from './contract-releases.mjs';
import { controllerData } from './mint-controller.mjs';
import { pricingData, defaultFunding } from './mint-pricing.mjs';
import { validatorData } from './drawing-validator.mjs';

const routes = () => Dictionary.empty(Dictionary.Keys.Uint(8), Dictionary.Values.Address());
export function registrationPlan(
  codes,
  { admin, treasury, network, price, release, deadline, registrarsPerNamespace = 1 },
) {
  if (![1, 2, 4, 8, 16].includes(registrarsPerNamespace)) throw Error('Invalid registrar count');
  if (!origins[network]?.preview || !Number.isSafeInteger(deadline) || deadline <= 0)
    throw Error('Invalid commissioning terms');
  for (const [role, hash] of Object.entries(directoryHashes)) {
    if (codes[role]?.hash().toString('hex') !== hash) throw Error('Unexpected ' + role + ' release');
  }
  const messages = [];
  const deploy = (role, data, value) => {
    const init = { code: codes[role], data },
      to = contractAddress(0, init);
    messages.push({ to, init, value: toNano(value) });
    return to;
  };
  const issuers = routes(),
    names = routes();
  const parts = [];
  // Commit to registrar addresses before the Collection address is known.
  // Only the commissioning wallet can close this cycle, and only once.
  for (const [kind, map] of [issuers, names].entries())
    for (let i = 0; i < registrarsPerNamespace; i++) {
      // The directory, Controller and ledger protocol retain their 16
      // logical routes even when one contract serves multiple prefixes.
      let prefixes = 0;
      for (let n = i; n < 16; n += registrarsPerNamespace) prefixes |= 1 << n;
      const data = beginCell()
        .storeAddress(admin)
        .storeUint(deadline, 32)
        .storeDict(null) // No root generations committed yet.
        .storeUint(kind, 8)
        .storeUint(prefixes, 16)
        .storeMaybeRef(null)
        .storeUint(0, 16 + 32)
        .storeDict(null)
        .storeDict(null)
        .endCell();
      const to = deploy('registrar', data, '1');
      parts.push(to);
      for (let n = i; n < 16; n += registrarsPerNamespace) map.set(n, to);
    }
  const route = beginCell()
    .storeDict(issuers)
    .storeDict(names)
    .storeRef(codes.installer)
    .storeRef(codes['registered-item'])
    .endCell();
  const text = s => beginCell().storeStringTail(s).endCell();
  const collection = deploy(
    'directory',
    beginCell()
      .storeRef(route)
      .storeRef(text(origins[network].preview + '/'))
      .storeRef(text('.webp'))
      .endCell(),
    '2',
  );
  const validator = deploy('validator', validatorData(release, admin), '0.35');
  const pricing = deploy('pricing', pricingData(admin, treasury, price, { ...defaultFunding, collection: 0n }), '0.1');
  const controller = deploy(
    'controller',
    controllerData(collection, admin, validator, pricing, 0, true, issuers),
    '0.25',
  );
  const binding = beginCell()
    .storeAddress(collection)
    .storeAddress(controller)
    .storeRef(route)
    .storeRef(codes['ledger-page'])
    .endCell();
  const body = beginCell().storeUint(0x42494e44, 32).storeRef(binding).endCell();
  for (const to of parts) messages.push({ to, body, value: toNano('0.1') });
  return {
    messages,
    parts,
    registrarsPerNamespace,
    collection,
    controller,
    validator,
    pricing,
    issuers,
    names,
    binding,
    route,
    storageVersion: 1,
    ledger: codes['ledger-page'],
  };
}

// Produce deployment pins only from locally derived StateInit and a
// complete matching commissioning snapshot, never a gateway-supplied route.
export async function verifiedDirectory(codes, terms, read) {
  const plan = registrationPlan(codes, terms);
  for (const { to, init } of plan.messages) {
    if (!init) continue;
    const observed = await read(to);
    if (!observed?.code?.equals(init.code)) throw Error('Missing or unexpected directory component');
    if (!plan.parts.some(a => a.equals(to)) && !observed.data.equals(init.data))
      throw Error('Unexpected commissioned state');
    if (plan.parts.some(a => a.equals(to))) {
      const state = observed.data.beginParse();
      const initial = init.data.beginParse();
      if (
        !state.loadBits(267 + 32 + 1 + 8 + 16).equals(initial.loadBits(267 + 32 + 1 + 8 + 16)) ||
        !state.loadMaybeRef()?.equals(plan.binding) ||
        !state.asCell().equals(initial.skip(1).asCell())
      )
        throw Error('Unexpected registrar binding');
    }
  }
  const cells = new Set();
  function visit(c) {
    const h = c.hash().toString('hex');
    if (cells.has(h)) return;
    cells.add(h);
    c.refs.forEach(visit);
  }
  visit(codes['registered-item']);
  return {
    network: terms.network,
    vimmersAddress: plan.collection.toRawString(),
    collectionCodeHash: directoryHashes.directory,
    controllerCodeHash: directoryHashes.controller,
    validatorCodeHash: directoryHashes.validator,
    pricingCodeHash: directoryHashes.pricing,
    directory: {
      storageVersion: plan.storageVersion,
      registrarsPerNamespace: plan.registrarsPerNamespace,
      ledger: plan.ledger.toBoc().toString('base64'),
      controller: plan.controller.toRawString(),
      code: directoryHashes.controller,
      routes: plan.route.hash().toString('hex'),
      names: Array.from({ length: 16 }, (_, i) => plan.names.get(i).toRawString()),
      issuers: Array.from({ length: 16 }, (_, i) => plan.issuers.get(i).toRawString()),
    },
    initializer: codes.installer.toBoc().toString('base64'),
    itemCells: cells.size,
    mintCode: {
      initializer: directoryHashes.installer,
      item: directoryHashes['registered-item'],
      page: directoryHashes['ledger-page'],
    },
  };
}

export function registrarUpgrade(version, prior, next) {
  const hashes = [prior, next].map(c => c.hash().toString('hex'));
  if (
    !hashes.every(hash => claimRegistrarReleases.includes(hash)) &&
    !hashes.every(hash => hash === singlePrefixRegistrar)
  )
    throw Error('Unexpected registrar release');
  return beginCell()
    .storeUint(0x55504752, 32)
    .storeUint(version, 32)
    .storeBuffer(prior.hash())
    .storeRef(next)
    .endCell();
}

export async function registrationRecord(read, plan, key, byName = false) {
  let address = (byName ? plan.names : plan.issuers).get(Number(key >> 252n));
  if (plan.storageVersion === 1) {
    const claim = await lookupClaim(read, plan.ledger, address, key);
    return byName ? (claim?.counterpart ?? -1n) : claim ? 2n : 0n;
  }
  if (plan.storageVersion != null) throw Error('Unknown registration storage');
  // Pre-v1 directories kept the first records inside the registrars.
  for (let bits = 4; bits <= 256; bits += 4) {
    const [record, child] = await read(address, 'locate', [key]);
    if (record) return byName ? record.beginParse().loadUintBig(256) : 2n;
    if (!child) return byName ? -1n : 0n;
    address = child;
  }
  throw Error('Invalid registry path');
}
