import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { PassThrough } from 'node:stream';
import { spawnSync } from 'node:child_process';
import { Address, Cell, toNano } from '@ton/core';
import { keyPairFromSeed, mnemonicWordList } from '@ton/crypto';
import { createChain } from '../sim/chain.mjs';
import { WalletContractV4, WalletContractV5R1 } from '@ton/ton';
import { readRecoveryWords } from './testnet-local-sign.mjs';
import { prepareDeployment, deployTestnet } from './deploy-testnet.mjs';

const display = address => address.toString({ testOnly: true, bounceable: false });
const keys = keyPairFromSeed(Buffer.alloc(32, 42)); // Sandbox only.
const treasury = new Address(0, Buffer.alloc(32, 1));

test('the deployment entry point refuses mainnet and non-interactive input', () => {
  const run = (network, ...args) =>
    spawnSync('./bin/deploy-testnet', args, {
      cwd: new URL('../..', import.meta.url),
      encoding: 'utf8',
      env: { ...process.env, VIMMER_TON_NETWORK: network },
    });
  const help = run('testnet', '--help').stdout;
  assert.match(help, /24 hidden words/);
  assert.match(help, /\[ADMIN TREASURY MINT_GRAM\]/);
  assert.match(run('testnet', 'admin', 'treasury', '128', '0.2').stderr, /Usage:/);
  assert.match(run('mainnet').stderr, /testnet-only/);
  assert.match(run('testnet').stderr, /interactive terminal/);
});

test('deployment offers both hidden recovery modes with correction and cancellation', async () => {
  const words = mnemonicWordList.slice(0, 24);
  for (const choice of ['1', '2']) {
    const input = new PassThrough(),
      prompts = new PassThrough();
    let output = '';
    prompts.on('data', chunk => {
      output += chunk;
    });
    const result = readRecoveryWords({ input, prompts, choose: true });
    input.write(choice + '\r');
    if (choice === '2') {
      input.write('notvalid\r');
      input.write(['invalidfixture', ...words.slice(1)].join(' ') + '\r');
      assert.match(output, /exactly 24/);
      assert.match(output, /Word 1 is not/);
    }
    input.write(words.join(choice === '1' ? '\r' : '  ').toUpperCase() + '\r');
    assert.deepEqual(await result, words);
    assert(!output.includes('invalidfixture'));
    assert(words.every(word => !output.includes(word.toUpperCase())));
  }
  const input = new PassThrough();
  const result = readRecoveryWords({ input, prompts: new PassThrough(), choose: true });
  input.write('2\r\x03');
  await assert.rejects(result, /Canceled/);
});

async function fixture(t, version) {
  const chain = await createChain();
  const funder = await chain.treasury('test');
  const wallet =
    version === 'v4r2'
      ? WalletContractV4.create({ workchain: 0, publicKey: keys.publicKey })
      : WalletContractV5R1.create({ publicKey: keys.publicKey, walletId: { networkGlobalId: -3 } });
  const admin = wallet.address;
  await funder.send({ to: admin, init: wallet.init, value: toNano('1.2') });
  // The command checks spendable balance after wallet activation fees.
  (await chain.getContract(admin)).balance = toNano('1.2');
  const review = await prepareDeployment([display(admin), display(treasury), '0.2']);
  const sent = [];
  const rpc = {
    async getState(address) {
      const account = await chain.getContract(address);
      const state = account.accountState;
      if (state?.type !== 'active') return { state: 'uninitialized', last_transaction_id: { lt: '0' } };
      return {
        state: 'active',
        balance: String(account.balance),
        code: state.state.code.toBoc().toString('base64'),
        data: state.state.data.toBoc().toString('base64'),
      };
    },
    async getMethod(address, method) {
      const { stack } = await chain.runGetMethod(address, method);
      return stack.map(x =>
        x.type === 'int' ? ['num', String(x.value)] : [x.type, { bytes: x.cell.toBoc().toString('base64') }],
      );
    },
    async sendBoc(boc) {
      const { transactions } = await chain.sendMessage(Cell.fromBase64(boc));
      for (const tx of transactions) {
        assert(!tx.description.aborted);
        if (tx.inMessage.info.src?.equals(admin)) sent.push(tx.inMessage.info.dest.toRawString());
      }
    },
  };
  const directory = mkdtempSync(join(tmpdir(), 'vimmer-testnet-'));
  t.after(() => rmSync(directory, { recursive: true, force: true }));
  let confirms = 0,
    unlocks = 0;
  const options = {
    rpc,
    directory,
    report: () => {},
    timeoutMs: 3000,
    confirm: async shown => {
      assert.equal(shown.version, version);
      confirms++;
      return true;
    },
    unlock: async (_, use) => {
      unlocks++;
      return use(keys);
    },
  };
  const run = overrides => deployTestnet(review, { ...options, ...overrides });
  return { chain, review, admin, rpc, funder, run, sent, counts: () => [confirms, unlocks] };
}

for (const version of ['w5r1', 'v4r2']) {
  test(version + ' deploys and authorizes with one unlock, then verifies without paying again', async t => {
    const { chain, admin, review, run, counts, sent } = await fixture(t, version);
    const path = await run();
    assert.deepEqual(counts(), [1, 1]);
    const publicConfig = JSON.parse(readFileSync(path, 'utf8'));
    assert.equal(publicConfig.network, 'testnet');
    assert.equal(publicConfig.release, '1');
    assert.equal((await chain.runGetMethod(review.validator.address, 'get_instance')).stackReader.readNumber(), 1);
    assert.equal(publicConfig.VIMMER_TON_VIMMERS_ADDRESS, review.config.contracts.collection.address);
    assert.equal(Object.keys(publicConfig.hashes).length, 7);
    assert.deepEqual(
      sent,
      [...review.messages, review.authorization].map(m => m.address.toRawString()),
    );
    const selected = await chain.runGetMethod(review.collection.address, 'get_mint_controller');
    assert(selected.stackReader.readAddress().equals(review.controller.address));
    const remaining = (await chain.getContract(admin)).balance;
    t.diagnostic('Net sandbox spending in nanoGRAM: ' + (toNano('1.2') - remaining));
    assert.equal(await run(), path);
    assert.deepEqual(counts(), [1, 1]);
    assert.equal((await chain.getContract(admin)).balance, remaining);
  });
}

test('uncertain delivery is never resubmitted and confirmed deployment resumes at authorization', async t => {
  const { run, rpc, sent } = await fixture(t, 'w5r1');
  let delayed;
  await assert.rejects(
    run({
      rpc: {
        ...rpc,
        sendBoc: async boc => {
          delayed = boc;
          throw Error('offline');
        },
      },
    }),
    /uncertain/,
  );
  await assert.rejects(run(), /not confirmed/);
  assert.equal(sent.length, 0);
  await rpc.sendBoc(delayed);
  assert.equal(sent.length, 4);
  await run();
  assert.equal(sent.length, 5);
});

test('skip an existing exact target and fail closed on unexpected activity, insufficient funds or a changed wallet', async t => {
  const { run, rpc, review, admin, sent, funder } = await fixture(t, 'v4r2');
  const { address, init, amount } = review.validator;
  await funder.send({ to: address, init, value: amount });
  const override = fn => ({ ...rpc, getState: async a => fn(a, await rpc.getState(a)) });
  await assert.rejects(
    run({ rpc: override((a, s) => (a.equals(address) ? { ...s, data: s.code } : s)) }),
    /configuration/,
  );
  await assert.rejects(run({ rpc: override((a, s) => (a.equals(admin) ? { ...s, balance: '1' } : s)) }), /headroom/);
  await assert.rejects(run({ confirm: async () => false }), /Canceled/);
  let changed = false;
  await assert.rejects(
    run({
      confirm: async () => {
        changed = true;
        return true;
      },
      rpc: override((a, s) =>
        changed && a.equals(address) ? { state: 'uninitialized', last_transaction_id: { lt: '0' } } : s,
      ),
    }),
    /changed/,
  );
  await assert.rejects(run({ unlock: (_, use) => use(keyPairFromSeed(Buffer.alloc(32, 9))) }), /does not match/);
  assert.equal(sent.length, 0);
  await run();
  assert.equal(sent.length, 4);
  assert(!sent.includes(address.toRawString()));
});

test('a wallet transfer without verified contract activation never authorizes or resends', async t => {
  const { review, rpc, run, sent } = await fixture(t, 'w5r1');
  let clock = Date.now();
  const delayed = {
    ...rpc,
    getState: async a =>
      a.equals(review.pricing.address) ? { state: 'uninitialized', last_transaction_id: { lt: '0' } } : rpc.getState(a),
  };
  const options = {
    rpc: delayed,
    now: () => clock,
    wait: async ms => {
      clock += ms;
    },
  };
  await assert.rejects(run(options), /deploy not confirmed/);
  assert.equal(sent.length, 4);
  await assert.rejects(run(options), /Previous deploy/);
  assert.equal(sent.length, 4);
  await run();
  assert.equal(sent.length, 5);
});
