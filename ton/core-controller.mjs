import { beginCell } from '@ton/core';
import { mintAllowance } from './client.mjs';

export function controllerData(collection,admin,validator,treasury,price) {
  for (const address of [collection,admin,validator,treasury]) {
    if (address.workChain !== 0) throw Error('Use basechain addresses');
  }
  const terms = beginCell().storeAddress(admin).storeAddress(treasury).storeAddress(validator)
    .storeUint(1,64).storeCoins(price).storeBit(false).endCell();
  return beginCell().storeAddress(collection).storeRef(terms).storeUint(0,64)
    .storeCoins(0n).storeDict(null).endCell();
}
export const policy = (treasury,price,paused) => beginCell().storeUint(0x504f4c59,32)
  .storeAddress(treasury).storeCoins(price).storeBit(paused).endCell();

// Match fundingFor in the controller. The remaining allowance is returned
// after network costs, separate from the quoted fee and item's rent reserve.
export const itemFunding = size => 80_000_000n + BigInt(Math.ceil(size/127))*1_000_000n;
export const controllerAllowance = size => mintAllowance(size) + itemFunding(size);
