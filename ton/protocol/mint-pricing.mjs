import { beginCell } from '@ton/core';

export const defaultFunding = Object.freeze({
  collection: 5_000_000n,
  controller: 1_000_000n,
  validator: 3_000_000n,
  workers: 5_000_000n,
  pricing: 1_000_000n,
  drawings: 17_500_000n,
  names: 17_500_000n,
  years: 100,
});

export const defaultTargets = Object.freeze({
  collection: 1_100_000_000n,
  controller: 250_000_000n,
  validator: 100_000_000n,
  workers: 250_000_000n,
  pricing: 100_000_000n,
  threshold: 75,
  margin: 10,
  registryYears: 100,
});

function targetCell({ collection, controller, validator, workers, pricing, threshold, margin, registryYears }) {
  if (
    !Number.isInteger(threshold) ||
    threshold < 0 ||
    threshold > 100 ||
    !Number.isInteger(margin) ||
    margin < 0 ||
    margin > 255 ||
    !Number.isInteger(registryYears) ||
    registryYears < 1 ||
    registryYears > 65535
  )
    throw Error('Invalid replenishment targets');
  return beginCell()
    .storeCoins(collection)
    .storeCoins(controller)
    .storeCoins(validator)
    .storeCoins(workers)
    .storeCoins(pricing)
    .storeUint(threshold, 8)
    .storeUint(margin, 8)
    .storeUint(registryYears, 16)
    .endCell();
}

export function readTargets(cell) {
  const s = cell.beginParse();
  const targets = {
    collection: s.loadCoins(),
    controller: s.loadCoins(),
    validator: s.loadCoins(),
    workers: s.loadCoins(),
    pricing: s.loadCoins(),
    threshold: s.loadUint(8),
    margin: s.loadUint(8),
    registryYears: s.loadUint(16),
  };
  s.endParse();
  if (targets.threshold > 100 || !targets.registryYears) throw Error('Invalid replenishment targets');
  return targets;
}

function fundingCell(price, funding) {
  const { collection, controller, validator, workers, pricing, drawings, names, years } = funding;
  const amounts = [collection, controller, validator, workers, pricing, drawings, names];
  if (!Number.isInteger(years) || years < 1 || years > 65535) throw Error('Invalid storage term');
  if (amounts.reduce((sum, n) => sum + n, 0n) > price) throw Error('Infrastructure reserve exceeds mint price');
  const cell = beginCell();
  for (const amount of amounts) cell.storeCoins(amount);
  return cell.storeUint(years, 16).endCell();
}

export function pricingData(
  admin,
  treasury,
  price,
  funding = defaultFunding,
  instance = 0,
  revision = 1n,
  targets = defaultTargets,
) {
  if (admin.workChain || treasury.workChain) throw Error('Use basechain addresses');
  const data = beginCell()
    .storeAddress(admin)
    .storeAddress(treasury)
    .storeUint(revision, 64)
    .storeCoins(price)
    .storeBit(false)
    .storeRef(fundingCell(price, funding))
    .storeAddress(null);
  if (instance !== null) data.storeUint(instance, 32);
  if (targets !== null) data.storeRef(targetCell(targets));
  return data.endCell();
}
export function policy(treasury, price, paused, funding, targets) {
  const body = beginCell()
    .storeUint(0x504f4c59, 32)
    .storeAddress(treasury)
    .storeCoins(price)
    .storeBit(paused)
    .storeMaybeRef(funding ? fundingCell(price, funding) : null);
  if (targets) body.storeRef(targetCell(targets));
  return body.endCell();
}
export function acceptQuote(controller, route, revision, draft, token) {
  const body = beginCell();
  if (token) body.storeUint(0x514d494e, 32).storeUint(token, 128);
  else body.storeUint(0x51554f54, 32);
  return body.storeAddress(controller).storeUint(route, 64).storeUint(revision, 64).storeRef(draft).endCell();
}

// Count the selected transport tree, not the logical byte length. The
// descriptor, Item data and StateInit each add one root. As on chain,
// possible sharing between code and data is conservatively ignored.
export function itemStorage(mint, unit, codeCells) {
  if (unit <= 0n || codeCells < 1n || codeCells > 256n) throw Error('Invalid Item storage quote');
  const [name, art] = mint.refs[0].refs;
  const seen = new Set();
  function count(cell) {
    const hash = cell.hash().toString('hex');
    if (seen.has(hash)) return;
    seen.add(hash);
    cell.refs.forEach(count);
  }
  count(name);
  count(art.refs[0]);
  return unit * (BigInt(seen.size) + codeCells + 3n);
}
