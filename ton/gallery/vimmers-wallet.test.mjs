import test from 'node:test';
import assert from 'node:assert/strict';
import { Address } from '@ton/core';
import { connectWallet, hasWalletSession, walletAccount } from './vimmers-wallet.mjs';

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

  Object.defineProperty(globalThis, 'localStorage', {
    get() {
      throw new Error('Storage blocked');
    },
    configurable: true,
  });
  assert.equal(hasWalletSession(), false);
});

test('normalizes wallet identities and rejects accounts on the wrong network', () => {
  assert.deepEqual(walletAccount(mainnet), {
    address: Address.parse(address).toString({ bounceable: false }),
    key: address,
    network: 'mainnet',
  });
  assert.deepEqual(walletAccount(testnet), {
    address: Address.parse(address).toString({ bounceable: false, testOnly: true }),
    key: address,
    network: 'testnet',
  });
  assert.deepEqual(walletAccount(testnet, 'mainnet'), { wrongNetwork: true });
  assert.deepEqual(walletAccount(mainnet, 'testnet'), { wrongNetwork: true });
  assert.deepEqual(walletAccount({ address, chain: 'other' }), { invalid: true });
  assert.deepEqual(walletAccount({ ...mainnet, address: 'invalid' }), { invalid: true });
  assert.equal(walletAccount(null), null);
});

test('mainnet TON Connect binds both connection and approval to -239', async t => {
  Object.defineProperty(globalThis, 'location', { value: { origin: 'https://vimmer.dev' }, configurable: true });
  t.after(() => delete globalThis.location);
  let ui;
  class StubUI {
    constructor() {
      ui = this;
      this.account = mainnet;
    }
    setConnectionNetwork(chain) {
      assert.equal(chain, '-239');
    }
    onStatusChange() {}
    sendTransaction(tx) {
      assert.equal(tx.network, '-239');
      assert.equal(tx.from, address);
      return 'mock';
    }
  }
  const wallet = await connectWallet(
    () => {},
    assert.fail,
    'mainnet',
    async () => ({ TonConnectUI: StubUI }),
  );
  const message = { address: Address.parse(address).toString(), amount: '1', payload: 'mock' };
  assert.equal(wallet.send(message, address), 'mock');
  ui.account = testnet;
  assert.throws(() => wallet.send(message, address), /active mainnet wallet changed/);
});

test('testnet wallet refuses stale senders and switches signing accounts in the same session', async t => {
  Object.defineProperty(globalThis, 'location', { value: { origin: 'https://vimmer.dev' }, configurable: true });
  t.after(() => delete globalThis.location);
  const accounts = [],
    sends = [];
  const second = { ...testnet, address: `0:${'b'.repeat(64)}` };
  let ui;
  class StubUI {
    account = mainnet;
    connectionRestored = Promise.resolve();
    constructor(options) {
      assert.equal(options.manifestUrl, 'https://vimmer.dev/tonconnect-manifest.json');
      assert.equal(options.analytics.mode, 'off');
      assert.equal(options.widgetRootId, 'tc-widget-root');
      ui = this;
    }
    setConnectionNetwork(chain) {
      assert.equal(chain, '-3');
    }
    onStatusChange(callback) {
      this.status = callback;
    }
    change(account) {
      this.account = account;
      this.status(account && { account });
    }
    openModal() {
      this.change(testnet);
    }
    disconnect() {
      this.change(null);
    }
    sendTransaction(tx, options) {
      sends.push(tx);
      this.options = options;
      options.onRequestSent?.(redirect);
    }
  }
  const wallet = await connectWallet(
    a => accounts.push(a),
    assert.fail,
    'testnet',
    async () => ({ TonConnectUI: StubUI }),
  );
  const message = { address: 'testnet contract', amount: '130000000', payload: 'mint payload' };
  assert.throws(() => wallet.send(message, address), /active testnet wallet changed/);
  await wallet.open();
  const redirect = () => {};
  ui.wallet = { universalLink: 'https://wallet.example', openMethod: 'universal-link' };
  let reopen;
  const validUntil = Math.floor(Date.now() / 1000) + 300;
  await wallet.send(message, address, {
    validUntil,
    onRequestSent: open => {
      reopen = open;
    },
  });
  assert.equal(reopen, redirect);
  assert.equal(ui.options.modals, undefined, 'mint uses the standard TON Connect signing dialog');
  assert.equal(ui.options.notifications, undefined);
  assert.equal(sends[0].validUntil, validUntil);
  await wallet.disconnect();
  assert.throws(() => wallet.send(message, address), /active testnet wallet changed/);
  ui.change(second);
  assert.throws(() => wallet.send(message, address), /active testnet wallet changed/);
  const offer = { ...message, payload: 'offer payload' };
  await wallet.send(offer, second.address);
  assert.equal(ui.options.modals, undefined);
  assert.deepEqual(accounts, [{ wrongNetwork: true }, walletAccount(testnet), null, walletAccount(second)]);
  assert.deepEqual(
    sends.map(({ from, network, messages }) => ({ from, network, messages })),
    [
      { from: address, network: '-3', messages: [message] },
      { from: second.address, network: '-3', messages: [offer] },
    ],
  );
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
  await connectWallet(
    account => seen.push(account),
    err => seen.push(err),
    'testnet',
    async () => ({ TonConnectUI: StubUI }),
  );
  assert.deepEqual(seen, [error]);
});
