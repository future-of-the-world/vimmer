import { beginCell, Cell, contractAddress, Dictionary } from '@ton/core';
import { directoryHashes } from './contract-releases.mjs';

// Version 1 mirrors claims.tolk. A reader needs the stable parent address,
// prefix and pinned birth LT, not the current registrar's internal data.
export const claimCapacity = 512;
export function claimPageAddress(code, parent, key, depth) {
  if (!code || code.hash().toString('hex') !== directoryHashes['ledger-page'])
    throw Error('Unexpected claim page code');
  if (!Number.isInteger(depth) || depth < 4 || depth > 256 || depth % 4 || key < 0n || key >= 1n << 256n)
    throw Error('Invalid claim path');
  const digit = (key >> BigInt(256 - depth)) & 15n;
  const data = beginCell()
    .storeUint(0, 64)
    .storeDict(null)
    .storeAddress(parent)
    .storeUint(digit, 8)
    .storeUint(depth, 9)
    .storeUint(0, 14)
    .storeDict(null)
    .endCell();
  return contractAddress(0, { code, data });
}

export function readClaim(cell) {
  const s = cell.beginParse();
  const counterpart = s.loadUintBig(256),
    request = s.loadUintBig(64),
    ordinal = s.loadUint(14),
    balanceMicro = s.loadUintBig(41);
  s.endParse();
  if (!ordinal || ordinal > claimCapacity) throw Error('Invalid claim ordinal');
  return { counterpart, request, ordinal, balanceMicro };
}

// Decode one bounded page for independent audits or restoration. Refuse
// missing or replaced pages rather than interpreting them as empty space.
export function claimPage({ address, parent, generation, depth, key }, init) {
  if (!address.equals(claimPageAddress(init.code, parent, key, depth))) throw Error('Wrong claim page address');
  const s = init.data.beginParse();
  if (!generation || s.loadUintBig(64) !== generation) throw Error('Wrong claim page generation');
  const children = s.loadDict(Dictionary.Keys.Uint(8), Dictionary.Values.BigUint(64));
  const prefix = key >> BigInt(256 - depth);
  if (!s.loadAddress().equals(parent) || s.loadUintBig(8) !== (prefix & 15n) || s.loadUint(9) !== depth)
    throw Error('Invalid claim page header');
  const count = s.loadUint(14);
  const entries = s.loadDict(Dictionary.Keys.BigUint(256), { parse: leaf => readClaim(leaf.asCell()) });
  s.endParse();
  if (count !== entries.size || count > claimCapacity || (children.size && count !== claimCapacity))
    throw Error('Invalid claim count');
  const seen = new Set();
  for (const [k, record] of entries) {
    if (k >> BigInt(256 - depth) !== prefix || record.ordinal > count || seen.has(record.ordinal))
      throw Error('Invalid claim entry');
    seen.add(record.ordinal);
  }
  const pages = [];
  for (const [digit, birth] of children) {
    if (!birth || digit >= 16 || depth >= 256) throw Error('Invalid claim child');
    const path = ((prefix << 4n) | BigInt(digit)) << BigInt(252 - depth);
    pages.push({
      parent: address,
      generation: birth,
      key: path,
      depth: depth + 4,
      address: claimPageAddress(init.code, address, path, depth + 4),
    });
  }
  return { entries, pages };
}

export async function lookupClaim(read, code, parent, key) {
  const ledger = typeof code === 'string' ? Cell.fromBase64(code) : code;
  let generation;
  for (let depth = 0; depth <= 256; depth += 4) {
    const [record, child, next] = await read(parent, 'locate', generation ? [key, generation] : [key]);
    if (typeof next !== 'bigint' || (child ? next <= 0n : next !== 0n) || (record && (!depth || child)))
      throw Error('Invalid storage reply');
    if (record) return readClaim(record);
    if (!child) return null;
    if (!claimPageAddress(ledger, parent, key, depth + 4).equals(child)) throw Error('Wrong claim page address');
    generation = next;
    parent = child;
  }
  throw Error('Invalid claim path');
}
