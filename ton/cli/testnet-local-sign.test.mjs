import test from 'node:test';
import assert from 'node:assert/strict';
import { PassThrough } from 'node:stream';
import { Address, beginCell, Cell, toNano } from '@ton/core';
import { keyPairFromSeed, mnemonicWordList } from '@ton/crypto';
import { createChain } from '../sim/chain.mjs';
import { WalletContractV4, WalletContractV5R1 } from '@ton/ton';
import {
  activeSigner,
  adminReview,
  checkAdminTarget,
  checkTargets,
  checkValidatorRollout,
  createTestnetRpc,
  createTonRpc,
  deploymentReview,
  readRecoveryWords,
  runValidatorRollout,
  signedPlan,
  testnetAddress,
  validatorRolloutReview,
  verifyAdmin,
} from './testnet-local-sign.mjs';
import { code, deploymentOptions, plan, planValidatorRollout } from './testnet.mjs';
import { verifyDeployment, verifyGallery } from './testnet-deploy-verify.mjs';

const friendly = address => address.toString({ testOnly: true, bounceable: false });

test('gallery release verifies the staged collection code and getter interface, not mutable terms', async () => {
  const address = new Address(0, Buffer.alloc(32, 1));
  const config = {
    network: 'testnet',
    vimmersAddress: address.toRawString(),
    collectionCodeHash: (await code('collection')).hash().toString('hex'),
  };
  const bundle = (overrides = {}) =>
    `const VIMMER_TON_CONFIG = ${JSON.stringify({ ...config, ...overrides })};\nthrow Error("never execute staged code");`;
  const active = { state: 'active', code: (await code('collection')).toBoc().toString('base64') };
  let state = active,
    validator = ['slice', { bytes: beginCell().storeAddress(address).endCell().toBoc().toString('base64') }];
  const rpc = {
    async getState(target) {
      assert(target.equals(address));
      return state;
    },
    async getMethod(target, method) {
      assert(target.equals(address));
      assert.equal(method, 'get_validator');
      return [validator];
    },
  };
  await verifyGallery(bundle(), rpc);
  await assert.rejects(verifyGallery('unconfigured', rpc), /Missing staged/);
  assert.equal(await verifyGallery(bundle({ network: 'mainnet' }), rpc), 'mainnet');
  await assert.rejects(verifyGallery(bundle({ network: 'other' }), rpc), /Unsupported TON/);
  await assert.rejects(
    verifyGallery(bundle({ network: 'mainnet', rpc: 'https://testnet.toncenter.com' }), rpc),
    /does not match/,
  );
  await assert.rejects(verifyGallery(bundle({ collectionCodeHash: 'wrong' }), rpc), /Staged gallery/);
  validator = ['num', '1'];
  await assert.rejects(verifyGallery(bundle(), rpc), /Invalid address/);
  state = { ...active, state: 'frozen' };
  await assert.rejects(verifyGallery(bundle(), rpc), /inactive/);
  state = { ...active, code: beginCell().endCell().toBoc().toString('base64') };
  await assert.rejects(verifyGallery(bundle(), rpc), /code hash/);
  await assert.rejects(
    verifyGallery(bundle(), {
      getState: async () => {
        throw Error('offline');
      },
    }),
    /offline/,
  );
});

test('local signing requires explicit confirmation flags and a testnet-only address', () => {
  const addr = new Address(0, Buffer.alloc(32));
  const args = ['deploy-validator', '1', 'validator-v1'];
  const flags = ['--local-sign', '--signer', friendly(addr), '--broadcast'];
  assert.deepEqual(deploymentOptions([...args, ...flags]), {
    command: args,
    options: { 'local-sign': true, signer: friendly(addr), broadcast: true },
  });
  assert(testnetAddress(friendly(addr)).equals(addr));
  assert.throws(() => testnetAddress(addr.toString()), /testnet-only/);
  assert.throws(() => testnetAddress(addr.toRawString()), /testnet-only/);
  assert.throws(() => deploymentOptions([...args, ...flags.slice(0, -1)]), /requires.*--broadcast/);
  assert.throws(() => deploymentOptions([...args, '--broadcast']), /require --local-sign/);
  assert.throws(() => deploymentOptions([...args, ...flags, '--send']), /either/);
  assert.throws(() => deploymentOptions(['mint', ...flags]), /only available for deployments/);
  assert.deepEqual(deploymentOptions([...args, '--verify']), { command: args, options: { verify: true } });
  assert.throws(() => deploymentOptions([...args, '--verify', ...flags]), /without signing options/);
  assert.throws(() => deploymentOptions([...args, '--verify', '--send']), /without signing options/);
  assert.throws(() => deploymentOptions(['mint', '--verify']), /requires a deployment command/);
  const rotate = ['set-validator', friendly(addr), friendly(new Address(0, Buffer.alloc(32, 1)))];
  assert.deepEqual(deploymentOptions([...rotate, ...flags, '--wallet-version', 'v4r2']), {
    command: rotate,
    options: { 'local-sign': true, signer: friendly(addr), broadcast: true, 'wallet-version': 'v4r2' },
  });
  assert.throws(() => deploymentOptions([...rotate, ...flags, '--wallet-version', 'v3r2']), /w5r1 or v4r2/);
  assert.throws(() => deploymentOptions([...rotate, '--wallet-version', 'v4r2']), /require --local-sign/);
  const rollout = ['deploy-and-set-validator', friendly(addr), '2'];
  assert.deepEqual(deploymentOptions([...rollout, ...flags]).command, rollout);
  assert.throws(() => deploymentOptions([...rollout, '--send']), /--send is not supported/);
  assert.throws(() => deploymentOptions([...rollout, '--verify']), /requires a deployment command/);
});

test('recovery words are collected individually, with editing and no echo', async () => {
  const input = new PassThrough(),
    prompts = new PassThrough();
  let output = '';
  prompts.on('data', chunk => {
    output += chunk;
  });
  const result = readRecoveryWords({ input, prompts });
  const fixture = mnemonicWordList.slice(0, 24); // Parser fixture, not a recovery phrase.
  input.write('\r');
  input.write('invalid multiline\r');
  input.write(`${fixture[0].toUpperCase()}x\x7f\r`);
  assert.match(output, /Word  2 of 24:/);
  input.write('hiddenfixtureword\r');
  assert.match(output, /Word 2 is not on the TON recovery word list\. Try that position again\./);
  assert.equal((output.match(/Word  2 of 24:/g) ?? []).length, 2);
  assert.doesNotMatch(output, /Word  3 of 24:/);
  input.write(fixture.slice(1).join('\r') + '\r');
  assert.deepEqual(await result, fixture);
  assert.equal((output.match(/Word  1 of 24:/g) ?? []).length, 3);
  assert.match(output, /Word 24 of 24:/);
  assert.doesNotMatch(output, /hiddenfixture|invalid multiline/i);
  assert(fixture.every(word => !output.includes(word)));
});

test('canceling partway through the recovery prompt rejects without echoing words', async () => {
  const input = new PassThrough(),
    prompts = new PassThrough();
  let output = '';
  prompts.on('data', chunk => {
    output += chunk;
  });
  const result = readRecoveryWords({ input, prompts });
  const canceled = assert.rejects(result, /Canceled before broadcast/);
  const word = mnemonicWordList[0];
  input.write(`${word}\r\x03`);
  await canceled;
  assert.match(output, /Word  2 of 24:/);
  assert(!output.includes(word));
});

test('the RPC adapter queries and submits only to the fixed testnet host without redirects', async () => {
  const calls = [];
  const addr = new Address(0, Buffer.alloc(32));
  const { getState, sendBoc } = createTestnetRpc({
    apiKey: 'fixture',
    wait: async () => {},
    fetcher: async (url, init) => {
      calls.push([url, init]);
      return Response.json({ ok: true, result: { state: 'active' } });
    },
  });
  await getState(addr);
  await sendBoc('unsigned-fixture');
  assert.deepEqual(
    calls.map(([url, init]) => [url.host, url.pathname, init.method, init.redirect]),
    [
      ['testnet.toncenter.com', '/api/v2/getAddressInformation', 'GET', 'error'],
      ['testnet.toncenter.com', '/api/v2/sendBoc', 'POST', 'error'],
    ],
  );
  assert.equal(calls[0][0].searchParams.get('address'), addr.toRawString());
  assert.deepEqual(JSON.parse(calls[1][1].body), { boc: 'unsigned-fixture' });
});

test('rate limited reads retry, but a broadcast is attempted only once', async () => {
  const calls = [],
    delays = [];
  const { getState, sendBoc } = createTestnetRpc({
    now: () => 0,
    wait: async ms => delays.push(ms),
    fetcher: async (_url, { method }) => {
      calls.push(method);
      return calls.length === 2
        ? Response.json({ ok: true, result: { state: 'active' } })
        : new Response(null, { status: 429 });
    },
  });
  await getState(new Address(0, Buffer.alloc(32)));
  await assert.rejects(sendBoc('fixture'), /429/);
  assert.deepEqual(calls, ['GET', 'GET', 'POST']);
  assert.deepEqual(delays, [2000, 1500]);
});

test('an exact signed W5 deployment activates both contracts in Sandbox; collection-only keeps the same address', async () => {
  const net = await createChain();
  const alice = await net.treasury('wallet-funder');
  const treasury = await net.treasury('treasury');
  const args = ['deploy', treasury.address.toString(), alice.address.toString(), '1', '0.05', '0.02', '500'];
  const full = await plan(args);
  const split = await plan(args, { only: 'collection' });
  await assert.rejects(plan(['deploy-validator', '1'], { only: 'collection' }), /only for deploy/);
  assert.deepEqual(split.contracts, full.contracts);
  assert.deepEqual(split.transaction.messages, full.transaction.messages.slice(1));
  const review = deploymentReview(full);
  const collectionOnly = deploymentReview(split);
  assert.equal(review.action, 'deploy both');
  assert.equal(collectionOnly.action, 'deploy collection');
  assert.equal(review.terms.mintFee, toNano('0.05'));
  assert.equal(review.terms.placementFee, toNano('0.02'));
  assert.equal(review.terms.saleBps, 500);
  assert(review.terms.admin.equals(alice.address));
  assert(review.terms.treasury.equals(treasury.address));
  assert.deepEqual(
    review.messages.map(m => m.amount),
    [toNano('0.15'), toNano('0.4')],
  );
  assert.throws(
    () => deploymentReview({ ...full, transaction: { ...full.transaction, network: '-239' } }),
    /testnet deployment plan/,
  );
  const bad = structuredClone(full);
  bad.transaction.messages[0].stateInit = bad.transaction.messages[1].stateInit;
  assert.throws(() => deploymentReview(bad), /StateInit does not match/);

  const absent = { state: 'uninitialized', last_transaction_id: { lt: '0' } };
  const validator = review.messages[0];
  await checkTargets(review, async () => absent);
  await assert.rejects(
    checkTargets(collectionOnly, async () => absent),
    /expected validator/,
  );
  await checkTargets(collectionOnly, async address =>
    address.equals(validator.address)
      ? { state: 'active', code: validator.init.code.toBoc().toString('base64') }
      : absent,
  );
  await assert.rejects(
    checkTargets(review, async () => ({ state: 'active' })),
    /already has on-chain activity/,
  );
  await assert.rejects(
    checkTargets(review, async () => ({ ...absent, last_transaction_id: { lt: '17' } })),
    /already has on-chain activity/,
  );

  const keys = keyPairFromSeed(Buffer.alloc(32, 7));
  const wallet = WalletContractV5R1.create({ publicKey: keys.publicKey, walletId: { networkGlobalId: -3 } });
  await alice.send({ to: wallet.address, init: wallet.init, value: toNano('1') });
  const deployed = await net.getContract(wallet.address);
  assert.equal(deployed.accountState.type, 'active');
  const state = {
    state: 'active',
    balance: deployed.balance.toString(),
    code: deployed.accountState.state.code.toBoc().toString('base64'),
    data: deployed.accountState.state.data.toBoc().toString('base64'),
  };
  const signer = activeSigner(wallet.address, state);
  assert.equal(signer.seqno, 0);
  assert.throws(() => activeSigner(treasury.address, state), /default W5R1/);
  const disabled = beginCell().storeBit(0).endCell().toBoc().toString('base64');
  assert.throws(() => activeSigner(wallet.address, { ...state, data: disabled }), /disabled/);
  assert.throws(() => signedPlan(review, signer, keyPairFromSeed(Buffer.alloc(32, 8)), 1), /does not match/);
  assert.throws(() => signedPlan(review, { ...signer, balance: toNano('0.55') }, keys, 1), /network fees/);
  const signed = signedPlan(review, signer, keys, Math.floor(Date.now() / 1000) + 300);
  const result = await net.sendMessage(signed);
  assert.equal(result.transactions.length, 3);
  assert(result.transactions.every(t => !t.description.aborted));
  for (const { address } of review.messages) assert.equal((await net.getContract(address)).accountState.type, 'active');
  const collection = review.messages[1].address;
  assert((await net.runGetMethod(collection, 'get_validator')).stackReader.readAddress().equals(validator.address));
  const config = (await net.runGetMethod(collection, 'get_config')).stackReader;
  config.skip(3);
  assert.equal(config.readBigNumber(), toNano('0.05'));

  // Exercise verification against the exact contracts signed and deployed above.
  let clock = 0;
  const timebox = {
    now: () => clock,
    wait: async ms => {
      clock += ms;
    },
    timeoutMs: 6000,
  };
  const rpc = {
    async getState(address) {
      const state = (await net.getContract(address)).accountState;
      return state.type === 'active' ? { state: 'active', code: state.state.code.toBoc().toString('base64') } : absent;
    },
    async getMethod(address, method) {
      const { stack } = await net.runGetMethod(address, method);
      return stack.map(x =>
        x.type === 'int' ? ['num', x.value.toString()] : [x.type, { bytes: x.cell.toBoc().toString('base64') }],
      );
    },
  };
  // Mainnet uses the same StateInit, but a different chain and address flags.
  // Reuse the sandbox contracts; never submit to an external wallet or RPC.
  const main = await plan(args, { network: 'mainnet' });
  assert.equal(main.transaction.network, '-239');
  assert.throws(() => deploymentReview(main), /testnet deployment plan/);
  assert.equal(deploymentReview(main, 'mainnet').messages.length, 2);
  assert(main.transaction.messages.every(m => !Address.parseFriendly(m.address).isTestOnly));
  await assert.rejects(
    plan(['deploy', friendly(treasury.address), args[2]], { network: 'mainnet' }),
    /mainnet friendly/,
  );
  const checked = await verifyDeployment(main, { rpc, ...timebox });
  assert.deepEqual(
    checked.map(row => row.status),
    ['verified', 'verified'],
  );
  assert(checked.every(row => !Address.parseFriendly(row.address).isTestOnly));
  const readOnly = createTonRpc('mainnet', {
    apiKey: null,
    fetcher: async url => {
      assert.equal(url.origin, 'https://toncenter.com');
      return Response.json({ ok: true, result: absent });
    },
  });
  assert.equal(readOnly.sendBoc, undefined);
  await readOnly.getState(collection);
  const verified = await verifyDeployment(full, { rpc, ...timebox });
  assert.deepEqual(
    verified.map(row => row.status),
    ['verified', 'verified'],
  );
  assert.deepEqual(
    (await verifyDeployment(split, { rpc, ...timebox })).map(row => row.status),
    ['verified', 'verified'],
  );
  const partial = await verifyDeployment(full, {
    ...timebox,
    rpc: { ...rpc, getState: async address => (address.equals(collection) ? absent : rpc.getState(address)) },
  });
  assert.deepEqual(
    partial.map(row => row.status),
    ['verified', 'pending'],
  );
  assert.equal(clock, timebox.timeoutMs);
  const drift = await verifyDeployment(full, {
    ...timebox,
    rpc: {
      ...rpc,
      async getMethod(address, method) {
        const stack = await rpc.getMethod(address, method);
        if (method === 'get_config') {
          stack[3] = ['num', toNano('0.06').toString()];
          stack[7] = ['num', '1'];
        }
        return stack;
      },
    },
  });
  assert.equal(drift[1].status, 'mismatch');
  assert.match(drift[1].detail, /mint fee, offers pause flag/);
  const changed = await verifyDeployment(full, {
    ...timebox,
    rpc: {
      ...rpc,
      getState: async address => (address.equals(validator.address) ? rpc.getState(collection) : rpc.getState(address)),
    },
  });
  assert.deepEqual(
    changed.map(row => row.status),
    ['mismatch', 'verified'],
  );
  assert.match(changed[0].detail, /unexpected code hash/);
});

test('V4R2 can deploy and nominate, then W5R1 can accept and switch validators in Sandbox', async () => {
  const net = await createChain();
  const funder = await net.treasury('funder');
  const oldKeys = keyPairFromSeed(Buffer.alloc(32, 9)),
    newKeys = keyPairFromSeed(Buffer.alloc(32, 10));
  const old = WalletContractV4.create({ workchain: 0, publicKey: oldKeys.publicKey, walletId: 123 });
  const next = WalletContractV5R1.create({ publicKey: newKeys.publicKey, walletId: { networkGlobalId: -3 } });
  const rpc = {
    async getState(address) {
      const account = await net.getContract(address);
      return account.accountState?.type === 'active'
        ? {
            state: 'active',
            balance: account.balance.toString(),
            code: account.accountState.state.code.toBoc().toString('base64'),
            data: account.accountState.state.data.toBoc().toString('base64'),
          }
        : { state: 'uninitialized' };
    },
  };
  assert.throws(() => activeSigner(old.address, { state: 'uninitialized' }, 'v4r2'), /already be an active wallet/);
  for (const wallet of [old, next]) await funder.send({ to: wallet.address, init: wallet.init, value: toNano('2') });
  assert.throws(() => activeSigner(old.address, { state: 'active' }), /already be an active wallet/);
  const oldState = await rpc.getState(old.address);
  assert.throws(() => activeSigner(old.address, oldState), /select --wallet-version v4r2/);
  assert.throws(() => activeSigner(next.address, oldState, 'v4r2'), /does not match the V4R2 wallet address/);

  async function send(review, wallet, version, keys) {
    const signer = activeSigner(wallet.address, await rpc.getState(wallet.address), version);
    const msg = signedPlan(review, signer, keys, Math.floor(Date.now() / 1000) + 300);
    const result = await net.sendMessage(msg);
    assert(result.transactions.every(t => !t.description.aborted));
  }
  const deployment = await plan(['deploy', friendly(funder.address), friendly(old.address)]);
  await send(deploymentReview(deployment), old, 'v4r2', oldKeys);
  const collection = deployment.contracts.collection;
  const make = async (action, target) => {
    const command = [action, collection.address, ...(target ? [target] : [])];
    return adminReview(await plan(command), command, collection.codeHash);
  };
  const nominate = await make('nominate-admin', friendly(next.address));
  const accept = await make('accept-admin');
  const undeployed = await plan(['deploy-validator', '2']);
  const rotate = await make('set-validator', undeployed.contracts.validator.address);
  await assert.rejects(checkAdminTarget(nominate, next.address, rpc), /not the current collection admin/);
  await assert.rejects(checkAdminTarget(accept, next.address, rpc), /not .* pending admin nominee/);
  await assert.rejects(checkAdminTarget(rotate, old.address, rpc), /not active/);
  await assert.rejects(
    checkAdminTarget({ ...nominate, codeHash: '0'.repeat(64) }, old.address, rpc),
    /expected code hash/,
  );

  await checkAdminTarget(nominate, old.address, rpc);
  await send(nominate, old, 'v4r2', oldKeys);
  assert(await verifyAdmin(nominate, old.address, rpc));
  await checkAdminTarget(accept, next.address, rpc);
  await send(accept, next, 'w5r1', newKeys);
  assert(await verifyAdmin(accept, next.address, rpc));
  await assert.rejects(checkAdminTarget(rotate, old.address, rpc), /not the current collection admin/);

  await send(deploymentReview(undeployed), next, 'w5r1', newKeys);
  const before = await checkAdminTarget(rotate, next.address, rpc);
  assert.equal(before.validatorCode, undeployed.contracts.validator.codeHash);
  await send(rotate, next, 'w5r1', newKeys);
  assert(await verifyAdmin(rotate, next.address, rpc));
  await assert.rejects(checkAdminTarget(rotate, next.address, rpc), /already selected/);
});

for (const version of ['v4r2', 'w5r1']) {
  test(`one ${version} signer deploys then switches validators, skips an existing deployment, and stops on an unverified deploy`, async () => {
    const net = await createChain();
    const funder = await net.treasury('rollout');
    const keys = keyPairFromSeed(Buffer.alloc(32, 42));
    const wallet =
      version === 'v4r2'
        ? WalletContractV4.create({ workchain: 0, publicKey: keys.publicKey })
        : WalletContractV5R1.create({ publicKey: keys.publicKey, walletId: { networkGlobalId: -3 } });
    await funder.send({ to: wallet.address, init: wallet.init, value: toNano('2') });
    const deployed = [];
    const rpc = {
      async getState(address) {
        const account = await net.getContract(address);
        return account.accountState?.type === 'active'
          ? {
              state: 'active',
              balance: account.balance.toString(),
              code: account.accountState.state.code.toBoc().toString('base64'),
              data: account.accountState.state.data.toBoc().toString('base64'),
            }
          : { state: 'uninitialized', last_transaction_id: { lt: '0' } };
      },
      async sendBoc(boc) {
        const result = await net.sendMessage(Cell.fromBase64(boc));
        assert(result.transactions.every(t => !t.description.aborted));
        // Assert that every action actually comes from the admin wallet.
        const actions = result.transactions.filter(tx => tx.inMessage?.info.type === 'internal');
        assert.equal(actions.length, 1);
        assert(actions[0].inMessage.info.src.equals(wallet.address));
        deployed.push(actions[0].inMessage.info.dest);
      },
    };
    const deployment = await plan(['deploy', friendly(funder.address), friendly(wallet.address)]);
    const baseline = deploymentReview(deployment);
    await net.sendMessage(
      signedPlan(
        baseline,
        activeSigner(wallet.address, await rpc.getState(wallet.address), version),
        keys,
        Math.floor(Date.now() / 1000) + 300,
      ),
    );
    const { address: collection, codeHash } = deployment.contracts.collection;
    const plans = await planValidatorRollout([collection, '2', 'validator-v1']);
    const review = validatorRolloutReview(plans, collection, codeHash);
    const bad = structuredClone(plans);
    bad.rotation = await plan(['set-validator', collection, deployment.contracts.validator.address]);
    assert.throws(() => validatorRolloutReview(bad, collection, codeHash), /does not match the command/);
    const before = await checkValidatorRollout(review, wallet.address, version, rpc);
    assert.equal(before.ready, false);
    assert.equal(before.total, toNano('0.2'));
    await assert.rejects(
      checkValidatorRollout(review, funder.address, version, rpc),
      /not the current collection admin/,
    );
    await runValidatorRollout(review, wallet.address, version, keys, before, { rpc, report: () => {} });
    assert.deepEqual(deployed.map(friendly), [friendly(review.rotate.next), friendly(Address.parse(collection))]);
    assert(await verifyAdmin(review.rotate, wallet.address, rpc));
    assert.deepEqual(await checkValidatorRollout(review, wallet.address, version, rpc), {
      selected: true,
      ready: true,
    });

    const next = validatorRolloutReview(await planValidatorRollout([collection, '3']), collection, codeHash);
    const target = next.deploy.messages[0];
    await funder.send({ to: target.address, init: target.init, value: target.amount });
    const ready = await checkValidatorRollout(next, wallet.address, version, rpc);
    assert.equal(ready.ready, true);
    assert.equal(ready.total, toNano('0.05'));
    await runValidatorRollout(next, wallet.address, version, keys, ready, { rpc, report: () => {} });
    assert.equal(deployed.length, 3);
    assert(await verifyAdmin(next.rotate, wallet.address, rpc));

    const missing = validatorRolloutReview(await planValidatorRollout([collection, '4']), collection, codeHash);
    const initial = await checkValidatorRollout(missing, wallet.address, version, rpc);
    let sends = 0,
      clock = Date.now();
    const blocked = {
      ...rpc,
      sendBoc: async () => {
        sends++;
      },
    };
    await assert.rejects(
      runValidatorRollout(missing, wallet.address, version, keys, initial, {
        rpc: blocked,
        now: () => clock,
        wait: async ms => {
          clock += ms;
        },
        timeoutMs: 1,
        report: () => {},
      }),
      /Deployment not verified; no switch was sent/,
    );
    assert.equal(sends, 1);
    assert(await verifyAdmin(next.rotate, wallet.address, rpc));
    await assert.rejects(
      checkValidatorRollout(missing, wallet.address, version, {
        ...rpc,
        getState: async address =>
          address.equals(missing.rotate.next) ? rpc.getState(wallet.address) : rpc.getState(address),
      }),
      /unexpected on-chain state or code/,
    );

    let rolloutSends = 0;
    const concurrent = {
      ...rpc,
      sendBoc: async boc => {
        rolloutSends++;
        await rpc.sendBoc(boc);
        // An independent use of this wallet consumes the sequence number reserved
        // by the rollout for the switch. It leaves the existing pointer unchanged.
        const signer = activeSigner(wallet.address, await rpc.getState(wallet.address), version);
        await net.sendMessage(signedPlan(next.rotate, signer, keys, Math.floor(Date.now() / 1000) + 300));
      },
    };
    await assert.rejects(
      runValidatorRollout(missing, wallet.address, version, keys, initial, {
        rpc: concurrent,
        report: () => {},
      }),
      /sequence number advanced unexpectedly.*no switch/,
    );
    assert.equal(rolloutSends, 1);
    assert(await verifyAdmin(next.rotate, wallet.address, rpc));
  });
}
