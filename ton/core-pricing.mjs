import { beginCell } from '@ton/core';

export const defaultFunding = Object.freeze({
  collection:5_000_000n, controller:5_000_000n, validator:5_000_000n, workers:10_000_000n, pricing:5_000_000n,
  drawings:15_000_000n, names:15_000_000n, years:100,
});

function fundingCell(price,funding) {
  const {collection,controller,validator,workers,pricing,drawings,names,years} = funding;
  const amounts = [collection,controller,validator,workers,pricing,drawings,names];
  if (!Number.isInteger(years) || years<1 || years>65535) throw Error('Invalid storage term');
  if (amounts.reduce((sum,n)=>sum+n,0n)>price) throw Error('Infrastructure reserve exceeds mint price');
  const cell = beginCell();
  for (const amount of amounts) cell.storeCoins(amount);
  return cell.storeUint(years,16).endCell();
}

export function pricingData(admin,treasury,price,funding=defaultFunding,instance=0,historical=false) {
  if (admin.workChain || treasury.workChain) throw Error('Use basechain addresses');
  // Historical Pricing has no instance field. Seed its existing revision
  // counter instead: neither policy nor the quote format needs to change.
  const revision = historical ? BigInt(instance)+1n : 1n;
  const data = beginCell().storeAddress(admin).storeAddress(treasury)
    .storeUint(revision,64).storeCoins(price).storeBit(false).storeRef(fundingCell(price,funding)).storeAddress(null);
  if (!historical) data.storeUint(instance,32);
  return data.endCell();
}
export const policy = (treasury,price,paused,funding) => beginCell().storeUint(0x504f4c59,32)
  .storeAddress(treasury).storeCoins(price).storeBit(paused)
  .storeMaybeRef(funding ? fundingCell(price,funding) : null).endCell();
export const acceptQuote = (controller,route,revision,draft) => beginCell().storeUint(0x51554f54,32)
  .storeAddress(controller).storeUint(route,64).storeUint(revision,64).storeRef(draft).endCell();

// Count the selected transport tree, not the logical byte length. The
// descriptor, Item data and StateInit each add one root. As on chain,
// possible sharing between code and data is conservatively ignored.
export function itemStorage(mint,unit,codeCells) {
  if (unit<=0n || codeCells<1n || codeCells>256n) throw Error('Invalid Item storage quote');
  const [name,art] = mint.refs[0].refs;
  const seen = new Set();
  function count(cell) {
    const hash = cell.hash().toString('hex');
    if (seen.has(hash)) return;
    seen.add(hash);
    cell.refs.forEach(count);
  }
  count(name);
  count(art.refs[0]);
  return unit*(BigInt(seen.size)+codeCells+3n);
}
