import { beginCell } from '@ton/core';
import { sha256_sync } from '@ton/crypto';
import { Buffer } from 'buffer';
import { nameRule, validName } from './client.mjs';
import { acceptQuote } from './core-pricing.mjs';

export const canvasBudget = { bytes:256*1024, strokes:8192 };
export const pageSize = 192*127;
export const stageAmount = 100_000_000n;
export const validatorData = release => beginCell().storeUint(release,32).storeUint(0,64)
  .storeDict(null).storeDict(null).endCell();

// Refundable work allowance, not a fee. The item retains size-dependent rent.
export const validationAllowance = size => 340_000_000n + 600_000n*BigInt(size)
  + 1_000_000n*BigInt(Math.ceil(size/127));

export function page(bytes) {
  let tail;
  for (let at=Math.floor((bytes.length-1)/127)*127;at>=0;at-=127) {
    const cell = beginCell().storeBuffer(bytes.subarray(at,at+127));
    if (tail) cell.storeRef(tail);
    tail = cell.endCell();
  }
  return tail;
}

// Wallet uploads are ordered, not a single TON Connect messages array:
// one wallet external message must fit including the BOC, wallet and signature.
export function submission(bytes,controller,options) {
  if (!validName(options.handle)) throw Error(nameRule);
  if (!bytes.length || bytes.length > canvasBudget.bytes) throw Error('Outside the Canvas byte budget');
  const data = Buffer.from(bytes);
  const id = sha256_sync(data);
  const stages = [];
  for (let at=0;at<data.length;at+=pageSize*2) {
    const parts = beginCell().storeRef(page(data.subarray(at,at+pageSize)));
    if (at+pageSize<data.length) parts.storeRef(page(data.subarray(at+pageSize,at+2*pageSize)));
    const envelope = beginCell();
    const last = at+pageSize*2>=data.length;
    if (!last) envelope.storeUint(0x53544745,32).storeAddress(controller);
    const payload = envelope.storeBuffer(id).storeUint(at/pageSize,16).storeRef(parts).endCell();
    if (last) {
      const draft = beginCell().storeRef(beginCell().storeStringTail(options.handle)).storeRef(payload).endCell();
      return {stages,mint:acceptQuote(controller,options.route,options.revision,draft)};
    }
    stages.push(payload);
  }
}
