import { beginCell } from '@ton/core';
import { Buffer } from 'buffer';
import { nameRule, validName } from './client.mjs';
import { acceptQuote } from './mint-pricing.mjs';

export const canvasBudget = { bytes:256*1024, strokes:32768 };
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

// Mirror scan.tolk's reservation, not the current occupancy of a particular
// worker. All geometry facts come from the canonical Wasm check. No hint
// or client-side decision is trusted by the Validator.
function scanPlan(bytes,work,compact) {
  const [rows,vectors,dots,,,,a,b,c,d,tail,left] = work;
  if (!vectors) return {cells:0};
  const axes = bytes[5]&1, separate = bytes[5]&8;
  const choices = axes ? 3 : 2**(c+d);
  const inspected = dots && left!==undefined && rows<=(compact ? 16 : 8) && tail<=64;
  const afterColumn = inspected && a===0 && left>0;
  let probes = dots;
  if (compact && inspected) {
    // When all possible directions fit the minimum work budget, points
    // outside the largest possible endpoint box cost no coverage probes.
    const bounded = axes || Math.min(16,tail)*choices<=4*vectors;
    const maxX = vectors*(2**a-1)+(axes ? 2**d : 2**c-1);
    const maxY = 2**b-1+2**d;
    let small = afterColumn && dots<=8;
    for (let i=12;i<work.length;i+=2) {
      const x = work[i], y = work[i+1];
      if (bounded && (x>maxX || y>maxY)) probes--;
      if (x>=32768 || y>=65536) small = false;
    }
    if (small && probes>4) return {cells:2*(Math.min(vectors,choices)+1+tail),columnDots:true};
  }
  if (dots && (!inspected || probes>4)) {
    const starts = afterColumn ? 1 : vectors;
    const positions = Math.min(canvasBudget.strokes,starts+tail);
    return {cells:axes ? 2*vectors : 2*(vectors+Math.ceil(vectors/8)+positions)};
  }
  if (!compact) return {cells:separate && (!dots || a) ? 0 : 2*(vectors+1)};
  const period = 1+(axes ? 0 : c)+Math.max(b,d);
  const cells = separate ? 0 : !c ? 2 : !a || !b ? 2*(1+Math.min(vectors,choices))
    : 2*Math.min(vectors,choices*2**period);
  return {cells,baseline:b===0 && a!==0 && !separate,probes};
}

// Physical cells are shared, but every logical leaf needs a dictionary
// entry. Include exactly the same ticket overhead as Validator admission.
const jobOverhead = 12+1; // ticket and one geometry checkpoint
function framingCells(mint) {
  const seen = new Set();
  let leaves = 0;
  function walk(cell,branch) {
    seen.add(cell.hash().toString('hex'));
    if (branch && cell.bits.length) leaves++;
    for (const ref of cell.refs) walk(ref,branch && !cell.bits.length);
  }
  walk(mint.refs[0].refs[1].refs[0],true);
  return seen.size+2*leaves+jobOverhead;
}

export function validationCells(bytes,work,mint,compact=true) {
  return scanPlan(bytes,work,compact).cells+framingCells(mint);
}

// Refundable allowance, not a fee. Account for folding independently of
// compression, including on the baseline and column fast paths.
export function validationAllowance(bytes,work,mint,compact=true,strokes=canvasBudget.strokes) {
  const [rows,vectors,dots,checks,lineEntries,sharedStarts] = work;
  const plan = scanPlan(bytes,work,compact);
  // Even the largest allowed tree (2560 cells, 64 leaves) fits below
  // this threshold. Avoid walking it twice for ordinary mints.
  if (rows+vectors>strokes || (mint && plan.cells+2560+128+jobOverhead>60000 && plan.cells+framingCells(mint)>60000)) {
    throw Object.assign(Error('Drawing exceeds Validator capacity'),{mintCode:'VALIDATOR_CAPACITY'});
  }
  const axes = vectors && (bytes[5]&1);
  const separate = vectors && (bytes[5]&8);
  const direct = vectors && dots && rows<=4;
  const indexDots = dots && !direct;
  const indexed = indexDots ? vectors : separate ? 0 : lineEntries;
  const mixed = vectors && indexDots && !axes;
  const base = 340_000_000n + 60_000n*BigInt(bytes.length) + 1_000_000n*BigInt(Math.ceil(bytes.length/127))
    + 245_000n*BigInt(rows) + 100_000n*BigInt(rows+vectors);
  const normal = 490_000n*BigInt(vectors)
    + (axes ? 460_000n : 900_000n)*BigInt(indexed)
    + (direct ? 125_000n*BigInt(vectors*dots) : 400_000n*BigInt(checks))
    + (vectors && indexDots ? 480_000n*BigInt(dots) : 0n)
    + (mixed ? 1_300_000n*BigInt(rows+vectors) : 0n);
  let cost = normal;
  if (plan.baseline) cost = 550_000n*BigInt(vectors)+1_200_000n*BigInt(sharedStarts)+125_000n*BigInt(vectors*plan.probes);
  if (plan.columnDots) cost = (1_880_000n+125_000n*BigInt(dots))*BigInt(vectors);
  return base+(cost<normal ? cost : normal);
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

export function readContentTree(root) {
  // Traverse logical occurrences, including shared subtrees, within the
  // same limits as submission. Never expand an arbitrary wallet DAG.
  const chunks = [];
  let size = 0, visits = 0;
  function collect(cell,depth) {
    if (++visits>8300 || depth>132 || cell.isExotic || cell.bits.length%8) throw Error('Invalid content tree');
    if (cell.bits.length) {
      size+=cell.bits.length/8;
      if (size>canvasBudget.bytes) throw Error('Oversized drawing');
      chunks.push(cell.beginParse().loadBuffer(cell.bits.length/8));
    }
    for (const child of cell.refs) collect(child,depth+1);
  }
  collect(root,0);
  return Buffer.concat(chunks);
}

// The ID comes from verified geometry. This layer only packs the wire message.
export function submission(bytes,controller,{id,handle,route,revision,token,template}) {
  if (!validName(handle)) throw Error(nameRule);
  if (!bytes.length || bytes.length > canvasBudget.bytes) throw Error('Outside the Canvas byte budget');
  const data = Buffer.from(bytes);
  if (typeof id!=='bigint') throw Error('Missing drawing identity');
  const name = beginCell().storeStringTail(handle).endCell();
  let best, size = maxMintBoc+1;
  for (const width of [1016,2032,4064,8128,16256]) {
    if (data.length>64*width) continue;
    const tree = contentTree(data,width);
    const art = beginCell().storeUint(id,256).storeRef(tree).endCell();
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
