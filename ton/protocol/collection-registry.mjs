import { beginCell } from '@ton/core';
import origins from '../../deploy/origins.json' with { type: 'json' };

const text = value => beginCell().storeStringTail(value).endCell();
export function registryData(admin, controller, itemCode, initializer, page, network) {
  const preview = origins[network]?.preview;
  if (!preview) throw Error('Missing preview origin for ' + network);
  const routing = beginCell()
    .storeRef(initializer)
    .storeRef(page)
    .storeBuffer(itemCode.hash())
    .storeDict(null)
    .storeUint(0, 16)
    .endCell();
  const settings = beginCell()
    .storeAddress(admin)
    .storeAddress(null)
    .storeAddress(controller)
    .storeRef(itemCode)
    .storeRef(text(preview + '/'))
    .storeRef(text('.webp'))
    .storeRef(routing)
    .endCell();
  return beginCell()
    .storeUint(0, 64)
    .storeMaybeRef(null)
    .storeRef(settings)
    .storeUint(0, 64)
    .storeUint(0, 8) // active issuances
    .storeUint(0, 16) // reserved draft cells
    .storeDict(null)
    .storeDict(null)
    .storeAddress(null)
    .storeUint(0, 32)
    .endCell();
}

// Both CLI and gallery use the same path traversal. A full page retains
// its entries; only misses descend. Never interpret RPC failures as misses.
export async function registryLookup(read, collection, key, name = false) {
  for (let width = 10; width <= 246; width += 4) {
    const [pending, active, page] = await read(collection, 'get_registry', [key, name ? -1n : 0n, BigInt(width)]);
    // A competing request may hold a temporary lock during its probes.
    // It must never mask a permanent claim or change a resolved name.
    const missing = pending !== -1n ? pending : name ? -1n : 0n;
    if (active === 0n) return missing;
    const [value, full] = await read(page, 'lookup', [key]);
    if (value !== -1n) return value;
    if (full === 0n) return missing;
  }
  throw Error('Registry path exhausted');
}

export const authorize = controller => beginCell().storeUint(0x4354524c, 32).storeAddress(controller).endCell();
export const setPreview = (prefix, extension) =>
  beginCell().storeUint(0x55524c21, 32).storeRef(text(prefix)).storeRef(text(extension)).endCell();
export const resume = id => beginCell().storeUint(0x52534d45, 32).storeUint(id, 256).endCell();
