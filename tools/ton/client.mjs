import { beginCell } from '@ton/core';
import { Buffer } from 'buffer';

// engine is the initialized vimmer_preview_engine WASM module. VMS never
// leaves the client. No scratch ID or destination owner is supplied by it.
export function prepareSandboxMint(engine, vms) {
  const bytes = engine.compile_vms(vms);
  engine.validate_mint_vma(bytes, 127, 16);
  const art = beginCell().storeBuffer(Buffer.from(bytes)).endCell();
  return { bytes, body: beginCell().storeUint(0x4d494e54, 32).storeRef(art).endCell() };
}
