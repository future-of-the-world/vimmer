import { beginCell } from '@ton/core';
import { sha256_sync } from '@ton/crypto';
import { Buffer } from 'buffer';
import { nameRule, validName } from './client.mjs';
import { acceptQuote } from './core-pricing.mjs';

export const canvasBudget = { bytes:256*1024, strokes:8192 };
// Reserve 512 bytes (more than twice the tested active V4R2/W5 overhead)
// out of the 65,535-byte external message for the wallet envelope.
// Size the complete indexed mint BOC (including name, routing and CRC), not
// the source or its base64 representation. No signing or wallet access here.
export const maxMintBoc = 65_535 - 512;
export const validatorData = release => beginCell().storeUint(release,32).storeUint(0,64)
  .storeDict(null).endCell();

// Refundable work allowance, not a fee. The item retains size-dependent rent.
export const validationAllowance = size => 340_000_000n + 600_000n*BigInt(size)
  + 1_000_000n*BigInt(Math.ceil(size/127));

export function snake(bytes) {
  let tail;
  for (let at=Math.floor((bytes.length-1)/127)*127;at>=0;at-=127) {
    const cell = beginCell().storeBuffer(bytes.subarray(at,at+127));
    if (tail) cell.storeRef(tail);
    tail = cell.endCell();
  }
  return tail;
}

// Branches have no bits, just ordered references. Each leaf is a short
// byte snake. TON BOC serialization shares identical cells and subtrees.
export function contentTree(bytes, width=4064) {
  if (!bytes.length || !Number.isInteger(width) || width<127 || width>128*127 ||
      width%127 || bytes.length>64*width) throw Error('Invalid byte tree dimensions');
  let nodes = [];
  for (let i=0;i<bytes.length;i+=width) nodes.push(snake(bytes.subarray(i,i+width)));
  while (nodes.length>1) {
    const parents = [];
    for (let i=0;i<nodes.length;i+=4) {
      const branch = beginCell();
      for (const child of nodes.slice(i,i+4)) branch.storeRef(child);
      parents.push(branch.endCell());
    }
    nodes = parents;
  }
  return nodes[0];
}

export function submission(bytes,controller,{handle,route,revision}) {
  if (!validName(handle)) throw Error(nameRule);
  if (!bytes.length || bytes.length > canvasBudget.bytes) throw Error('Outside the Canvas byte budget');
  const data = Buffer.from(bytes);
  const id = sha256_sync(data);
  const name = beginCell().storeStringTail(handle).endCell();
  let best, size = maxMintBoc+1;
  for (const width of [1016,2032,4064,8128,16256]) {
    if (data.length>64*width) continue;
    const tree = contentTree(data,width);
    const art = beginCell().storeBuffer(id).storeRef(tree).endCell();
    const draft = beginCell().storeRef(name).storeRef(art).endCell();
    const mint = acceptQuote(controller,route,revision,draft);
    const length = mint.toBoc({idx:true}).length;
    if (length<size) { size = length; best = mint; }
    if (data.length<=width) break; // wider leaves would produce the same snake
  }
  if (!best) throw Object.assign(Error('Drawing does not fit one wallet message'),{mintCode:'MESSAGE_TOO_LARGE'});
  return best;
}
