import { beginCell } from '@ton/core';

export function controllerData(collection,admin,validator,pricing,instance=0,historical=false) {
  for (const address of [collection,admin,validator,pricing]) {
    if (address.workChain !== 0) throw Error('Use basechain addresses');
  }
  const terms = beginCell().storeAddress(admin).storeAddress(pricing).storeAddress(validator)
    .storeUint(1,64).endCell();
  const data = beginCell().storeAddress(collection).storeRef(terms).storeUint(0,64)
    .storeCoins(0n).storeDict(null).storeBit(false).storeAddress(null).storeDict(null);
  // Before the instance field, the two newly derived service addresses
  // already distinguished the Controller's StateInit.
  if (!historical) data.storeUint(instance,32);
  return data.endCell();
}
export const setPricing = address => beginCell().storeUint(0x50524953,32).storeAddress(address).endCell();
