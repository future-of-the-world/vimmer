import test from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { Address, beginCell, external, internal, storeMessage, toNano } from '@ton/core';
import { WalletContractV4, WalletContractV5R1 } from '@ton/ton';
import { maxMintBoc, submission } from './drawing-validator.mjs';

const controller = new Address(0, Buffer.alloc(32, 1));
const options = { id: 1n, handle: 'x'.repeat(64), route: 1, revision: 1, token: 1n, template: 2n };
const noise = Buffer.concat(
  Array.from({ length: 2048 }, (_, i) =>
    createHash('sha256')
      .update('sample' + i)
      .digest(),
  ),
);

test('preflight accounts for indexing and leaves room for active V4R2 and W5 external envelopes', async t => {
  // Non-repeating byte strings isolate serialization from drawing eligibility.
  const body = submission(noise.subarray(0, 60 * 1024), controller, options);
  assert(body.toBoc({ idx: true }).length <= maxMintBoc);
  const messages = [internal({ to: controller, value: toNano('100'), body, bounce: true })];
  const publicKey = Buffer.alloc(32);
  for (const wallet of [
    WalletContractV4.create({ workchain: 0, publicKey }),
    WalletContractV5R1.create({ publicKey, walletId: { networkGlobalId: -3 } }),
  ]) {
    // Signature-sized placeholder, never a private key or an actual signature.
    const transfer = await wallet.createTransfer({
      messages,
      seqno: 1,
      timeout: 1930000000,
      sendMode: 3,
      signer: async () => Buffer.alloc(64),
    });
    const envelope = beginCell()
      .store(storeMessage(external({ to: wallet.address, body: transfer })))
      .endCell();
    const length = envelope.toBoc({ idx: true }).length;
    assert(length <= 65535 && envelope.depth() <= 512);
    t.diagnostic(`${wallet.constructor.name}: ${length} bytes; depth ${envelope.depth()}`);
  }
  assert.throws(() => submission(noise, controller, options), { mintCode: 'MESSAGE_TOO_LARGE' });
});
