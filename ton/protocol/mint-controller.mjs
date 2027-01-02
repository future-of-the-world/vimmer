import { beginCell } from '@ton/core';

export function controllerData(collection, admin, validator, pricing, instance = 0, recovery = true, issuers = null) {
  for (const address of [collection, admin, validator, pricing]) {
    if (address.workChain !== 0) throw Error('Use basechain addresses');
  }
  const terms = beginCell().storeAddress(admin).storeAddress(pricing).storeAddress(validator).storeUint(1, 64);
  if (issuers) terms.storeDict(issuers);
  const data = beginCell()
    .storeAddress(collection)
    .storeRef(terms)
    .storeUint(0, 64)
    .storeCoins(0n)
    .storeDict(null)
    .storeBit(false)
    .storeAddress(null)
    .storeDict(null);
  // With no explicit field, the service addresses distinguish instances.
  if (instance !== null) data.storeUint(instance, 32);
  if (recovery) data.storeCoins(0n).storeDict(null);
  return data.endCell();
}
export const setPricing = address => beginCell().storeUint(0x50524953, 32).storeAddress(address).endCell();
