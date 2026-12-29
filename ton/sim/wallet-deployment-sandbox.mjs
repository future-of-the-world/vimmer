// Consume only the local W5 test vector produced by vimmer-wallet's Rust test.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { Address, Cell, beginCell, toNano } from '@ton/core';
import { WalletContractV5R1 } from '@ton/ton';
import { createChain } from './chain.mjs';
import { deploymentHashes } from '../protocol/contract-releases.mjs';
import { checkRoute } from '../protocol/verify-contracts.mjs';
import { submission } from '../protocol/drawing-validator.mjs';

const fixture = JSON.parse(readFileSync(0, 'utf8'));
const chain = await createChain();
const funder = await chain.treasury('test');
const wallet = WalletContractV5R1.create({
  publicKey: Buffer.from(fixture.publicKey),
  walletId: { networkGlobalId: -3 },
});
assert(wallet.address.equals(Address.parse(fixture.admin)));
await funder.send({ to: wallet.address, init: wallet.init, value: 3_000_000_000n });
const read = async (address, method) =>
  (await chain.runGetMethod(address, method)).stack.map(x => (x.type === 'int' ? x.value : x.cell));
const asAddress = cell => cell.beginParse().loadAddress();
const state = async address => {
  const account = await chain.getContract(address);
  assert.equal(account.accountState.type, 'active');
  return { state: 'active', code: account.accountState.state.code.toBoc().toString('base64') };
};
const balance = async address => (await chain.getContract(address)).balance;
const send = async boc => {
  const { transactions } = await chain.sendMessage(Cell.fromBase64(boc));
  for (const tx of transactions) assert(!tx.description.aborted);
  return transactions;
};

// The CLI's Validator upgrade on the collection just deployed: deploy the replacement
// with its operating reserve, switch the Controller, then retire the previous
// Validator into it. Contract-level retirement rules are pinned by
// protocol/mint-controller.test.mjs; this only checks the CLI's own sequence.
async function upgradeValidator(root, { replacement: next, previous, controller, signed }) {
  const [replacement, old, issuer] = [next, previous, controller].map(raw => Address.parse(raw));
  assert.equal((await chain.getContract(replacement)).accountState.type, 'uninit');
  const before = await balance(old);
  assert(before > 100000000n);

  await send(signed[0]);
  const deployed = await chain.getContract(replacement);
  assert.equal(deployed.accountState.type, 'active');
  assert.equal(deployed.accountState.state.code.hash().toString('hex'), deploymentHashes.validator);
  const afterDeploy = await balance(replacement);
  assert(afterDeploy <= 100000000n && afterDeploy > 90000000n, String(afterDeploy));

  const [revision] = await read(issuer, 'get_config');
  await send(signed[1]);
  const config = await read(issuer, 'get_config');
  assert(asAddress(config[3]).equals(replacement));
  assert.equal(config[0], revision + 1n);

  // With only its reserve, the replacement already decides a check.
  const payer = await chain.treasury('upgrade-payer');
  const draft = submission(Buffer.from('564d4101e0', 'hex'), payer.address, {
    id: 0xb1514998da2f2cc03a07d778c48309d6aa09a44b3ffcef24f9b26e2ba505d77fn,
    handle: 'Check',
    revision: 1,
    route: 1,
  })
    .beginParse()
    .loadRef();
  const check = beginCell()
    .storeUint(0x43484b21, 32)
    .storeUint(1, 64)
    .storeAddress(payer.address)
    .storeRef(draft)
    .endCell();
  const { transactions } = await payer.send({ to: replacement, value: toNano('0.5'), body: check });
  const decision = transactions.filter(
    tx =>
      tx.inMessage?.info.dest.equals(payer.address) && tx.inMessage.body.beginParse().preloadUint(32) === 0x44454349,
  );
  assert.equal(decision.length, 1);
  const verdict = decision[0].inMessage.body.beginParse();
  verdict.skip(96);
  assert(verdict.loadAddress().equals(payer.address));
  assert.equal(verdict.loadUint(32), 0);

  await send(signed[2]);
  const [successor] = await read(old, 'get_successor');
  assert(asAddress(successor).equals(replacement));
  assert.equal(await balance(old), 40000000n);
  const inherited = await balance(replacement);
  assert(inherited > afterDeploy + 50000000n);
  const route = await checkRoute(root, { read, state, expected: deploymentHashes });
  assert(route.validator.equals(replacement));
  assert.equal(route.mintPaused, false);

  return {
    before: String(before),
    afterDeploy: String(afterDeploy),
    inherited: String(inherited),
    revision: String(config[0]),
  };
}

const snapshots = [],
  upgrades = [];
for (const { signed, address, authorized, targets, upgrade } of fixture.messages) {
  const root = Address.parse(address);
  for (const boc of signed) {
    const { transactions } = await chain.sendMessage(Cell.fromBase64(boc));
    for (const tx of transactions) assert(!tx.description.aborted);
    const snapshot = {};
    for (const raw of targets) {
      const account = await chain.getContract(Address.parse(raw));
      const { code, data } = account.accountState.state;
      snapshot[raw] = {
        status: 'active',
        balance: String(account.balance),
        code: code.toBoc().toString('base64'),
        data: data.toBoc().toString('base64'),
      };
    }
    snapshots.push(snapshot);
  }
  const data = (await chain.getContract(root)).accountState.state.data;
  assert.equal(data.hash().toString('hex'), authorized);
  // A fresh testnet Collection embeds the preview origin in Settings.
  assert.equal(data.refs[0].refs[1].beginParse().loadStringTail(), 'https://preview.vimmer.dev/');
  assert((await read(root, 'get_admin'))[0].beginParse().loadAddress().equals(wallet.address));
  const route = await checkRoute(root, { read, state, expected: deploymentHashes });
  assert.deepEqual(
    [route.validator, route.pricing, root, route.controller].map(x => x.toRawString()),
    targets,
  );
  assert.equal(route.mintFee, 100_000_000n);
  assert.equal(route.mintPaused, false);
  assert(
    (await read(route.pricing, 'get_quote'))[1].beginParse().loadAddress().equals(Address.parse(fixture.treasury)),
  );
  if (upgrade) {
    assert.equal(Address.parse(upgrade.previous).toRawString(), route.validator.toRawString());
    upgrades.push(await upgradeValidator(root, upgrade));
  }
}
process.stdout.write(JSON.stringify({ snapshots, upgrades }));
