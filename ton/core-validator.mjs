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
export function validatorData(release,admin,pool=250_000_000n) {
  if (admin?.workChain!==0) throw Error('Expected basechain Validator admin');
  // Worker seeds and rent are earmarked inside the primary balance.
  return beginCell().storeUint(release,32).storeUint(0,64)
    .storeUint(0,8).storeUint(0,16).storeDict(null)
    .storeAddress(admin).storeUint(0,8).storeUint(0,8).storeCoins(pool).storeDict(null)
    .storeAddress(null).endCell();
}
export const expireScan = job => beginCell().storeUint(0x45585052,32).storeUint(job,64).endCell();

// Refundable work allowance, not a fee. Use the canonical Wasm check's
// counters; these estimates are never sent to or trusted by the validator.
// Budget for transport, scan paths and off-axis probes. The client adds
// Item storage separately; shared infrastructure is part of the price.
// Flags in the low nibble of the first vector count byte have already been
// verified by re-encoding. Disjoint vectors without dots need no line index.
export function validationAllowance(bytes,[rows,vectors,dots,checks,lineEntries=vectors]) {
  const axes = vectors && (bytes[4]&1);
  const separate = vectors && (bytes[4]&8);
  // A row record is at most 16 bytes. Four or fewer guarantee that
  // scan.tolk can check every dot directly in its 64-byte lookahead.
  // For longer tails retain the full quote even if the shortcut may fit.
  const direct = vectors && dots && rows<=4;
  const indexDots = dots && !direct;
  const indexed = indexDots ? vectors : separate ? 0 : lineEntries;
  const mixed = vectors && indexDots && !axes;
  // Sandbox margins in nanotons. Keep the settlement reserve, byte and
  // logical cell traversal budgets even for highly repetitive or shared payloads.
  return 340_000_000n + 60_000n*BigInt(bytes.length) + 1_000_000n*BigInt(Math.ceil(bytes.length/127))
    + 245_000n*BigInt(rows) + 490_000n*BigInt(vectors)
    + (axes ? 460_000n : 900_000n)*BigInt(indexed)
    + (direct ? 125_000n*BigInt(vectors*dots) : 400_000n*BigInt(checks))
    + (vectors && indexDots ? 480_000n*BigInt(dots) : 0n)
    + (mixed ? 1_300_000n*BigInt(rows+vectors) : 0n);
}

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

export function submission(bytes,controller,{handle,route,revision,token,template}) {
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
    const payload = beginCell();
    if (template!==undefined) payload.storeUint(template,256);
    const draft = payload.storeRef(name).storeRef(art).endCell();
    const mint = acceptQuote(controller,route,revision,draft,token);
    const length = mint.toBoc({idx:true}).length;
    if (length<size) { size = length; best = mint; }
    if (data.length<=width) break; // wider leaves would produce the same snake
  }
  if (!best) throw Object.assign(Error('Drawing does not fit one wallet message'),{mintCode:'MESSAGE_TOO_LARGE'});
  return best;
}
