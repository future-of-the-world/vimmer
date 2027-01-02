import { beginCell, loadStateInit, storeStateInit } from '@ton/core';

const YEAR = 31536000;
const annual = (size, rate) => ((rate.bit * size.bits + rate.cell * size.cells) * BigInt(YEAR) + 65535n) >> 16n;
export const stateCell = init => beginCell().store(storeStateInit(init)).endCell();

// Round once across price epochs, like TON's storage phase. Do not use
// today's price retroactively or assume a frozen account still stores the art.
export function rentDue({ lastPaid, used, duePayment }, schedule, now) {
  if (!lastPaid || now < lastPaid || !schedule.length || schedule[0].since > lastPaid)
    throw Error('Incomplete rent history');
  let total = 0n;
  for (const [i, p] of schedule.entries()) {
    const seconds = Math.min(now, schedule[i + 1]?.since ?? now) - Math.max(lastPaid, p.since);
    if (seconds > 0) total += BigInt(seconds) * (p.bit * used.bits + p.cell * used.cells);
  }
  return (duePayment ?? 0n) + ((total + 65535n) >> 16n);
}

function restoredSize(cell) {
  const cells = new Set();
  let bits = 0n;
  function visit(c) {
    const key = c.hash().toString('hex');
    if (cells.has(key)) return;
    cells.add(key);
    bits += BigInt(c.bits.length);
    c.refs.forEach(visit);
  }
  visit(cell);
  // AccountStorage includes the root, balance and transaction fields.
  return { cells: BigInt(cells.size), bits: bits + 256n };
}

// Cached inputs can raise a warning, never authorize a payment.
export function renewalAmount(stats, coins, schedule, now, restore = null) {
  const free = coins - rentDue(stats, schedule, now);
  const price = schedule.findLast(p => p.since <= now);
  const rent = annual(restore ?? stats.used, price);
  if (!restore && free > rent * 2n) return null;
  const value = rent * 10n - free;
  return (value > 0n ? value : 0n) + 10000000n;
}

// Both treasury and independent sponsors use this unsigned message.
// A frozen account authenticates the exact StateInit, not just the VMA.
export function storageRenewal({ address, account, backup, schedule, now }) {
  if (!account || address.workChain !== 0 || !account.addr.equals(address))
    throw Error('Missing or mismatched account');
  const { state, balance } = account.storage;
  const frozen = state.type === 'frozen';
  if (!frozen && state.type !== 'active') throw Error('Account lost');
  const hash = frozen ? state.stateHash : BigInt('0x' + stateCell(state.state).hash().toString('hex'));
  if (BigInt('0x' + backup.hash().toString('hex')) !== hash) throw Error('State archive mismatch');
  const init = loadStateInit(backup.beginParse());
  if (!init.code || !init.data || !stateCell(init).equals(backup)) throw Error('Invalid state archive');
  const value = renewalAmount(account.storageStats, balance.coins, schedule, now, frozen ? restoredSize(backup) : null);
  if (value === null) return null;
  // Credit before collecting storage. Do not send a bounceable transfer
  // that could trigger deletion before the replenishment is credited.
  return { to: address, value, bounce: false, ...(frozen ? { init } : {}) };
}
