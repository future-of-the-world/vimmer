import test from 'node:test';
import assert from 'node:assert/strict';
import { Address } from '@ton/core';
import { connectWallet, walletAccount } from './collection-wallet.mjs';

const address = `0:${'a'.repeat(64)}`;
const mainnet = { address, chain: '-239' };
const testnet = { address, chain: '-3' };

test('the mock accepts both TON networks; live mode can require one', () => {
  assert.deepEqual(walletAccount(mainnet), {
    address: Address.parse(address).toString({ bounceable: false }),
    key: address, network: 'mainnet',
  });
  assert.deepEqual(walletAccount(testnet), {
    address: Address.parse(address).toString({ bounceable: false, testOnly: true }),
    key: address, network: 'testnet',
  });
  assert.deepEqual(walletAccount(testnet, 'mainnet'), { wrongNetwork: true });
  assert.deepEqual(walletAccount({ address, chain: 'other' }), { invalid: true });
  assert.deepEqual(walletAccount({ ...mainnet, address: 'invalid' }), { invalid: true });
  assert.equal(walletAccount(null), null);
});

test('wallet connection restores and disconnects without exposing signing', async t => {
  Object.defineProperty(globalThis, 'location', { value: { origin: 'http://localhost:8181' }, configurable: true });
  t.after(() => delete globalThis.location);
  const events = [], accounts = [];
  const onError = () => assert.fail('unexpected wallet error');
  class StubUI {
    account = mainnet;
    connectionRestored = Promise.resolve();
    constructor(options) {
      assert.equal(options.manifestUrl, 'http://localhost:8181/collection/tonconnect-manifest.json');
      assert.equal(options.analytics.mode, 'off');
    }
    onStatusChange(callback, error) {
      this.update = callback;
      assert.equal(error, onError);
    }
    openModal() { events.push('open'); this.update({ account: testnet }); }
    disconnect() { events.push('disconnect'); this.update(undefined); }
  }
  const wallet = await connectWallet(account => accounts.push(account), onError, undefined, async () => ({ TonConnectUI: StubUI }));
  assert.deepEqual(Object.keys(wallet).sort(), ['disconnect', 'open']);
  await wallet.open();
  await wallet.disconnect();
  assert.deepEqual(events, ['open', 'disconnect']);
  assert.deepEqual(accounts, [walletAccount(mainnet), walletAccount(testnet), null]);
});
