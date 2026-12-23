// Consume only the local W5 test vector produced by vimmer-wallet's Rust test.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { Address, Cell } from '@ton/core';
import { WalletContractV5R1 } from '@ton/ton';
import { createChain } from './chain.mjs';
import { deploymentHashes } from '../protocol/core-release.mjs';
import { checkRoute } from '../protocol/core-verify.mjs';

const fixture = JSON.parse(readFileSync(0, 'utf8'));
const chain = await createChain();
const funder = await chain.treasury('test');
const wallet = WalletContractV5R1.create({
  publicKey: Buffer.from(fixture.publicKey), walletId: {networkGlobalId: -3},
});
assert(wallet.address.equals(Address.parse(fixture.admin)));
await funder.send({to: wallet.address, init: wallet.init, value: 3_000_000_000n});
const read = async (address, method) => (await chain.runGetMethod(address, method)).stack
  .map(x => x.type === 'int' ? x.value : x.cell);
const state = async address => {
  const account = await chain.getContract(address);
  assert.equal(account.accountState.type, 'active');
  return {state:'active', code:account.accountState.state.code.toBoc().toString('base64')};
};
const snapshots = [];
for (const {signed, address, authorized, targets} of fixture.messages) {
  const root = Address.parse(address);
  for (const boc of signed) {
    const {transactions} = await chain.sendMessage(Cell.fromBase64(boc));
    for (const tx of transactions) assert(!tx.description.aborted);
    const snapshot = {};
    for (const raw of targets) {
      const account = await chain.getContract(Address.parse(raw));
      const {code, data} = account.accountState.state;
      snapshot[raw] = {status: 'active', balance: String(account.balance),
        code: code.toBoc().toString('base64'), data: data.toBoc().toString('base64')};
    }
    snapshots.push(snapshot);
  }
  const data = (await chain.getContract(root)).accountState.state.data;
  assert.equal(data.hash().toString('hex'), authorized);
  assert((await read(root,'get_admin'))[0].beginParse().loadAddress().equals(wallet.address));
  const route = await checkRoute(root, {read, state, expected:deploymentHashes});
  assert.deepEqual([route.validator,route.pricing,root,route.controller].map(x => x.toRawString()), targets);
  assert.equal(route.mintFee, 100_000_000n);
  assert.equal(route.mintPaused, false);
  assert((await read(route.pricing,'get_quote'))[1].beginParse().loadAddress().equals(Address.parse(fixture.treasury)));
}
process.stdout.write(JSON.stringify(snapshots));
