import { Address } from '@ton/core';
import { Buffer } from 'buffer';

export function transactionHash(hash) {
  if (typeof hash !== 'string') throw Error('Missing transaction hash');
  if (/^[0-9a-f]{64}$/i.test(hash)) return hash.toLowerCase();
  if (!/^[a-zA-Z0-9+/]{43}=$/.test(hash)) throw Error('Invalid transaction hash');
  return Buffer.from(hash,'base64').toString('hex');
}

// Both indexers must refuse a gap rather than advancing past missing events.
export function verifiedPage({transactions},address,cursor,limit) {
  if (!Array.isArray(transactions) || transactions.length>limit) throw Error('Invalid transaction page');
  let {lt,hash} = cursor;
  const finalized = [];
  for (const tx of transactions) {
    if (tx.emulated || (tx.finality!=null && ![2,'finalized'].includes(tx.finality))) break;
    if (!Address.parse(tx.account).equals(address) || tx.prev_trans_lt!==lt ||
        transactionHash(tx.prev_trans_hash)!==hash || typeof tx.lt!=='string' ||
        !/^\d+$/.test(tx.lt) || BigInt(tx.lt)<=BigInt(lt)) {
      throw Error('Incomplete Collection history');
    }
    lt = tx.lt;
    hash = transactionHash(tx.hash);
    finalized.push(tx);
  }
  return {lt,hash,finalized};
}
