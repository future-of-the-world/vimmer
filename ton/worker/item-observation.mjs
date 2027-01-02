import { Address, beginCell, Cell, CellType, Dictionary, storeAccount, storeAccountStorage } from '@ton/core';
import { stateCell } from '../protocol/storage-renewal.mjs';

// TON charges for AccountStorage and each unique descendant once. Its
// optional storage dictionary excludes the root and counts incoming edges.
// Ordinary cells and library references have zero Merkle depth (low two bits).
function counters(storage) {
  const root = beginCell().store(storeAccountStorage(storage)).endCell();
  let bits = BigInt(root.bits.length);
  const refs = Dictionary.empty(Dictionary.Keys.BigUint(256), Dictionary.Values.BigUint(34));
  function visit(cell) {
    if (cell.isExotic && cell.type !== CellType.Library) throw Error('Unsupported Item cell');
    const key = BigInt('0x' + cell.hash().toString('hex'));
    const count = refs.get(key) ?? 0n;
    refs.set(key, count + 4n);
    if (count) return;
    bits += BigInt(cell.bits.length);
    cell.refs.forEach(visit);
  }
  root.refs.forEach(visit);
  return { used: { cells: BigInt(refs.size + 1), bits }, refs };
}

// V3 omits last_paid, debt and storage statistics. Only accept a reconstruction
// that serializes to the exact account hash at the verified Item cursor.
// Everything else stays pending for the block-pinned shard reader.
export function observedItem(row, body, tx, time) {
  if (
    tx?.emulated !== false ||
    ![2, 'finalized'].includes(tx.finality) ||
    !Number.isSafeInteger(tx.now) ||
    tx.now <= 0 ||
    tx.now > time ||
    Address.parse(tx.account).toRawString() !== row.address ||
    tx.lt !== body.last_transaction_lt ||
    BigInt(tx.lt) !== BigInt(row.lt) ||
    tx.hash !== body.last_transaction_hash ||
    Buffer.from(tx.hash, 'base64').toString('hex') !== row.hash ||
    Address.parse(body.address).toRawString() !== row.address ||
    body.status !== 'active' ||
    Object.keys(body.extra_currencies).length ||
    !body.account_state_hash ||
    tx.account_state_after?.hash !== body.account_state_hash
  )
    return null;
  const state = { code: Cell.fromBase64(body.code_boc), data: Cell.fromBase64(body.data_boc) };
  if (stateCell(state).hash().toString('hex') !== row.state) return null;
  const storage = {
    lastTransLt: BigInt(tx.lt) + 1n + BigInt(tx.out_msgs.length),
    balance: { coins: BigInt(body.balance) },
    state: { type: 'active', state },
  };
  const { used, refs } = counters(storage);
  const account = {
    addr: Address.parse(row.address),
    storage,
    storageStats: { used, lastPaid: tx.now, duePayment: null, storageExtra: null },
  };
  const matches = () =>
    beginCell().storeBit(1).store(storeAccount(account)).endCell().hash().toString('base64') ===
    body.account_state_hash;
  if (matches()) return account;
  const dict = beginCell().storeDictDirect(refs).endCell();
  account.storageStats.storageExtra = { dictHash: BigInt('0x' + dict.hash().toString('hex')) };
  return matches() ? account : null;
}
