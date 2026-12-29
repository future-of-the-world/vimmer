import { Address } from '@ton/core';
import { Buffer } from 'buffer';
import { submission } from './drawing-validator.mjs';

// Compare with the exact same wire encoding as the wallet request, including
// the selected content tree. Other apps can use the same opcode.
export function walletMints(engine, transactions) {
  const attempts = JSON.parse(engine.wallet_mints(JSON.stringify(transactions)));
  const verified = [];
  for (const { wire, bytes, ...attempt } of attempts) {
    const data = Buffer.from(bytes, 'base64');
    try {
      const body = submission(data, Address.parse(attempt.controller), {
        id: BigInt('0x' + attempt.id),
        handle: attempt.handle,
        token: BigInt('0x' + attempt.token),
        route: BigInt(wire.route),
        revision: BigInt(wire.revision),
        template: wire.template == null ? undefined : BigInt('0x' + wire.template),
      });
      if (body.hash().toString('hex') === wire.hash) verified.push({ ...attempt, bytes: data });
    } catch {
      /* Not a canonical Vimmer quote. */
    }
  }
  return verified;
}
