import { Address, Cell, loadTransaction } from '@ton/core';
import { Buffer } from 'buffer';
import { sha256_sync } from '@ton/crypto';
import { validName } from './client.mjs';
import { canvasBudget, submission } from './core-validator.mjs';

// Read only the wallet's own outgoing quotes and incoming receipts. An
// identical drawing, a name lookup or current NFT ownership cannot tell us
// which of two competing payments settled.
function quote(message) {
  const s = message.body.beginParse();
  if (s.remainingBits<160 || s.loadUint(32)!==0x514d494e) return;
  const token = s.loadUintBig(128);
  const controller = s.loadAddress();
  const route = s.loadUintBig(64), revision = s.loadUintBig(64);
  const draft = s.loadRef().beginParse();
  const template = draft.remainingBits===256 ? draft.loadUintBig(256) : undefined;
  const name = draft.loadRef().beginParse();
  if (!token || name.remainingRefs || name.remainingBits>512 || name.remainingBits%8) return;
  const handle = name.loadStringTail();
  if (!validName(handle)) return;
  const art = draft.loadRef().beginParse();
  const id = art.loadBuffer(32).toString('hex');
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
  collect(art.loadRef(),0);
  const bytes = Buffer.concat(chunks);
  if (sha256_sync(bytes).toString('hex')!==id ||
      !submission(bytes,controller,{handle,route,revision,token,template}).equals(message.body)) return;
  return {id,bytes,handle,controller:controller.toRawString(),pricing:message.info.dest.toRawString(),
    token:token.toString(16),amount:message.info.value.coins.toString()};
}

function receipt(message) {
  const s = message.body.beginParse();
  if (s.remainingBits<160) return;
  const op = s.loadUint(32);
  const from = message.info.src.toRawString();
  if (message.info.bounced) {
    // A standard wallet-message bounce includes the first 256 body bits.
    if (op===0xffffffff && s.remainingBits>=160 && s.loadUint(32)===0x514d494e) {
      return {from,token:s.loadUintBig(128).toString(16),state:'declined'};
    }
    return;
  }
  const value = message.info.value.coins;
  const token = ()=>s.loadUintBig(128).toString(16);
  if (op===0x52454a32 && s.remainingBits===160) {
    return {from,value,code:s.loadUint(32),token:token(),state:'refunded'};
  }
  if (op===0x4d464149 && s.remainingBits===128) return {from,value,token:token(),state:'declined'};
  if (op===0x4d444f4e && s.remainingBits===384) {
    return {from,value,token:token(),id:s.loadBuffer(32).toString('hex'),state:'minted'};
  }
}

export function walletPage(payer,rows) {
  const wallet = Address.parse(payer);
  const id = BigInt('0x'+wallet.hash.toString('hex'));
  return rows.map(row=>{
    if (typeof row.data!=='string' || row.data.length>2_000_000) throw Error('Invalid wallet transaction');
    const tx = loadTransaction(Cell.fromBase64(row.data).beginParse());
    if (tx.address!==id) throw Error('Wrong wallet history');
    return tx;
  }).sort((a,b)=>a.lt>b.lt ? -1 : a.lt<b.lt ? 1 : 0);
}

export function walletMints(payer,transactions) {
  const wallet = Address.parse(payer);
  const results = new Map(), attempts = [];
  // Newest first. A message received before a payment is not its receipt.
  for (const tx of transactions) {
    for (const m of tx.outMessages.values()) {
      if (m.info.type!=='internal' || m.info.bounced || !m.info.src.equals(wallet) ||
          m.body.bits.length<32 || m.body.beginParse().preloadUint(32)!==0x514d494e) continue;
      let sent;
      // Other apps may use the same opcode. Only accept a fully reproduced quote.
      try { sent = quote(m); } catch { continue; }
      if (!sent) continue;
      const outcome = results.get(sent.controller+':'+sent.token) ?? results.get(sent.pricing+':'+sent.token);
      const matched = outcome && outcome.from===(outcome.state==='declined'?sent.pricing:sent.controller) &&
        (!outcome.id || outcome.id===sent.id);
      attempts.push({...sent,payer,validUntil:tx.now+300,outcome:matched?outcome:null});
    }
    const m = tx.inMessage;
    if (m?.info.type!=='internal' || !m.info.dest.equals(wallet)) continue;
    const result = receipt(m);
    if (result) results.set(result.from+':'+result.token,result);
  }
  return attempts;
}
