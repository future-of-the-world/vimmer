import test from 'node:test';
import assert from 'node:assert/strict';
import { Address } from '@ton/core';
import { hasWalletSession, walletAccount } from './vimmers-wallet.mjs';
import { createWallet } from './vimmers-mock.mjs';

const address = `0:${'a'.repeat(64)}`;
const mainnet = { address, chain: '-239' };
const testnet = { address, chain: '-3' };

test('only attempts automatic restore when TON Connect has saved state', t => {
  const descriptor = Object.getOwnPropertyDescriptor(globalThis, 'localStorage');
  t.after(() => {
    if (descriptor) Object.defineProperty(globalThis, 'localStorage', descriptor);
    else delete globalThis.localStorage;
  });
  const storage = new Map();
  Object.defineProperty(globalThis, 'localStorage', {
    value: { getItem: key => storage.get(key) ?? null },
    configurable: true,
  });
  assert.equal(hasWalletSession(), false);
  storage.set('ton-connect-storage_bridge-connection', 'opaque SDK data');
  assert.equal(hasWalletSession(), true);
  storage.clear();
  assert.equal(hasWalletSession(), false);

  Object.defineProperty(globalThis, 'localStorage', { get() { throw new Error('Storage blocked'); }, configurable: true });
  assert.equal(hasWalletSession(), false);
});

test('normalizes wallet identities and rejects accounts on the wrong network', () => {
  assert.deepEqual(walletAccount(mainnet), {
    address: Address.parse(address).toString({ bounceable: false }),
    key: address, network: 'mainnet',
  });
  assert.deepEqual(walletAccount(testnet), {
    address: Address.parse(address).toString({ bounceable: false, testOnly: true }),
    key: address, network: 'testnet',
  });
  assert.deepEqual(walletAccount(testnet, 'mainnet'), { wrongNetwork: true });
  assert.deepEqual(walletAccount(mainnet, 'testnet'), { wrongNetwork: true });
  assert.deepEqual(walletAccount({ address, chain: 'other' }), { invalid: true });
  assert.deepEqual(walletAccount({ ...mainnet, address: 'invalid' }), { invalid: true });
  assert.equal(walletAccount(null), null);
});

test('development wallet requests Testnet, rejects restored Mainnet, and never exposes signing', async t => {
  Object.defineProperty(globalThis, 'location', { value: { origin: 'http://localhost:8181' }, configurable: true });
  t.after(() => delete globalThis.location);
  const events = [], accounts = [];
  const onError = () => assert.fail('unexpected wallet error');
  class StubUI {
    account = mainnet;
    connectionRestored = Promise.resolve();
    constructor(options) {
      assert.equal(options.manifestUrl, 'http://localhost:8181/tonconnect-manifest.json');
      assert.equal(options.analytics.mode, 'off');
    }
    setConnectionNetwork(chain) { events.push(chain); }
    onStatusChange(callback) { this.update = callback; }
    openModal() { events.push('open'); this.update({ account: testnet }); }
    disconnect() { events.push('disconnect'); this.update(undefined); }
  }
  const wallet = await createWallet(account => accounts.push(account), onError, async () => ({ TonConnectUI: StubUI }));
  assert.deepEqual(Object.keys(wallet).sort(), ['disconnect', 'open']);
  await wallet.disconnect();
  await wallet.open();
  assert.deepEqual(events, ['-3', 'disconnect', 'open']);
  assert.deepEqual(accounts, [{ wrongNetwork: true }, null, walletAccount(testnet)]);
});

test('a rejected restoration reports the error without clearing it as disconnected', async t => {
  Object.defineProperty(globalThis, 'location', { value: { origin: 'http://localhost:8181' }, configurable: true });
  t.after(() => delete globalThis.location);
  const error = Object.assign(new Error('Wrong network'), { name: 'WalletWrongNetworkError' });
  const seen = [];
  class StubUI {
    setConnectionNetwork() {}
    onStatusChange(_sync, onError) {
      this.connectionRestored = Promise.resolve().then(() => onError(error));
    }
  }
  await createWallet(account => seen.push(account), err => seen.push(err), async () => ({ TonConnectUI: StubUI }));
  assert.deepEqual(seen, [error]);
});
