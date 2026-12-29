import { Writable } from 'node:stream';
import { tonNetwork } from '../protocol/network.mjs';
import { createInterface } from 'node:readline';
import {
  Address,
  beginCell,
  Cell,
  contractAddress,
  external,
  fromNano,
  internal,
  loadStateInit,
  SendMode,
  storeMessage,
} from '@ton/core';
import { mnemonicToPrivateKey, mnemonicValidate, mnemonicWordList } from '@ton/crypto';
import { WalletContractV4, WalletContractV5R1 } from '@ton/ton';
import { acceptAdminBody, actionAllowance, nominateAdminBody, setValidatorBody } from '../protocol/client.mjs';

export const walletVersions = ['w5r1', 'v4r2'];
export const adminCommands = ['nominate-admin', 'accept-admin', 'set-validator'];
export const validatorRolloutCommand = 'deploy-and-set-validator';

const testnet = Number(tonNetwork('testnet').chain);
const display = address => address.toString({ testOnly: true, bounceable: false });
const recoveryWordList = new Set(mnemonicWordList);

export function testnetAddress(value) {
  if (typeof value !== 'string' || !Address.isFriendly(value)) throw Error('Use a testnet-only friendly address');
  const parsed = Address.parseFriendly(value);
  if (!parsed.isTestOnly || parsed.address.workChain !== 0) throw Error('Use a testnet-only basechain address');
  return parsed.address;
}

// Local signing calls this without an override and remains testnet-only.
export function deploymentReview({ contracts, transaction }, network = 'testnet') {
  const { chain, testOnly } = tonNetwork(network);
  if (transaction.network !== chain || ![1, 2].includes(transaction.messages.length))
    throw Error(`Expected a ${network} deployment plan`);
  const parse = value => {
    if (testOnly) return testnetAddress(value);
    const parsed = Address.parseFriendly(value);
    if (parsed.isTestOnly || parsed.address.workChain !== 0) throw Error('Expected a mainnet basechain address');
    return parsed.address;
  };
  const targets = Object.entries(contracts).map(([name, contract]) => ({
    name,
    ...contract,
    address: parse(contract.address),
  }));
  const messages = transaction.messages.map(message => {
    const address = parse(message.address);
    const target = targets.find(t => t.address.equals(address));
    if (
      !target ||
      message.payload ||
      !message.stateInit ||
      !/^[0-9]+$/.test(message.amount) ||
      BigInt(message.amount) <= 0n
    ) {
      throw Error('Expected a deployment message with no payload');
    }
    const init = loadStateInit(Cell.fromBase64(message.stateInit).beginParse());
    if (!contractAddress(0, init).equals(address) || init.code?.hash().toString('hex') !== target.codeHash)
      throw Error('Deployment StateInit does not match the plan');
    return { ...target, init, amount: BigInt(message.amount) };
  });
  const validator = targets.find(t => t.name === 'validator');
  const collection = messages.find(m => m.name === 'collection');
  if (
    !validator ||
    new Set(messages.map(m => m.name)).size !== messages.length ||
    messages.some(m => !['validator', 'collection'].includes(m.name))
  ) {
    throw Error('Unexpected deployment targets');
  }
  let terms;
  if (collection) {
    const data = collection.init.data.beginParse();
    if (!data.loadAddress().equals(validator.address)) throw Error('Unexpected validator in collection StateInit');
    data.loadRef(); // item template
    const config = data.loadRef().beginParse();
    const admin = config.loadAddress(),
      treasury = config.loadAddress();
    const revision = config.loadUintBig(64);
    terms = {
      admin,
      treasury,
      revision,
      mintFee: config.loadCoins(),
      placementFee: config.loadCoins(),
      saleBps: config.loadUint(16),
      mintPaused: config.loadBit(),
      offersPaused: config.loadBit(),
    };
  }
  return { messages, terms, validator, action: messages.length === 2 ? 'deploy both' : `deploy ${messages[0].name}` };
}

export async function checkTargets(review, getState) {
  if (review.action === 'deploy collection') {
    const validator = await getState(review.validator.address);
    if (
      validator.state !== 'active' ||
      !validator.code ||
      Cell.fromBase64(validator.code).hash().toString('hex') !== review.validator.codeHash
    ) {
      throw Error('Deploy the expected validator first and check that it is active');
    }
  }
  for (const { name, address } of review.messages) {
    const state = await getState(address);
    if (state.state !== 'uninitialized' || state.last_transaction_id?.lt !== '0') {
      throw Error(`The ${name} address already has on-chain activity; verify its state before retrying`);
    }
  }
}

export const createTestnetRpc = options => createTonRpc('testnet', options);

export function createTonRpc(
  network,
  {
    fetcher = fetch,
    apiKey = process.env.TONCENTER_API_KEY,
    now = Date.now,
    wait = ms => new Promise(resolve => setTimeout(resolve, ms)),
  } = {},
) {
  const rpc = tonNetwork(network).origin + '/api/v2/';
  let next = 0;
  async function request(path, { address, body, deadline = Infinity, broadcast = false } = {}) {
    const url = new URL(path, rpc);
    if (address) url.searchParams.set('address', address.toRawString());
    for (let attempt = 0; ; attempt++) {
      const delay = Math.max(0, next - now());
      if (delay >= deadline - now()) throw Error('TON verification deadline reached');
      if (delay > 0) await wait(delay);
      const remaining = deadline - now();
      if (remaining <= 0) throw Error('TON verification deadline reached');
      next = now() + 1500;
      const res = await fetcher(url, {
        method: body ? 'POST' : 'GET',
        redirect: 'error',
        signal: AbortSignal.timeout(Math.min(15000, Math.ceil(remaining))),
        headers: {
          ...(apiKey ? { 'X-API-Key': apiKey } : {}),
          ...(body ? { 'Content-Type': 'application/json' } : {}),
        },
        ...(body ? { body: JSON.stringify(body) } : {}),
      });
      // The public tier is shared by clients on the same route. Retry reads, never a broadcast.
      if (!broadcast && res.status === 429 && attempt < 3) {
        const retryAfter = Number(res.headers.get('Retry-After')) * 1000;
        next = now() + Math.max(2000 * 2 ** attempt, Math.min(15000, retryAfter || 0));
        continue;
      }
      if (!res.ok) throw Error(`TON RPC returned HTTP ${res.status} for ${path}`);
      const data = await res.json();
      if (data.ok !== true || !data.result) throw Error(`TON RPC did not accept ${path}`);
      return data.result;
    }
  }
  return {
    getState: (address, deadline) => request('getAddressInformation', { address, deadline }),
    async getMethod(address, method, deadline) {
      const result = await request('runGetMethod', {
        body: { address: address.toRawString(), method, stack: [] },
        deadline,
      });
      if (![0, 1].includes(result.exit_code) || !Array.isArray(result.stack))
        throw Error(`TON getter did not succeed: ${method}`);
      return result.stack;
    },
    ...(network === 'testnet' ? { sendBoc: boc => request('sendBoc', { body: { boc }, broadcast: true }) } : {}),
  };
}

const walletCode = {
  w5r1: WalletContractV5R1.create({ publicKey: Buffer.alloc(32) }).init.code,
  v4r2: WalletContractV4.create({ workchain: 0, publicKey: Buffer.alloc(32) }).init.code,
};

export function walletVersion(state) {
  if (state.state !== 'active' || !state.code) throw Error('The signer must already be an active wallet on testnet');
  const code = Cell.fromBase64(state.code);
  const version = walletVersions.find(v => walletCode[v].equals(code));
  if (!version) throw Error('Expected an active W5R1 or V4R2 wallet on testnet');
  return version;
}

// Inspect only public account data. Never attach wallet StateInit to a signed message.
export function activeSigner(address, state, version = 'w5r1') {
  if (!walletVersions.includes(version)) throw Error('Expected wallet version w5r1 or v4r2');
  if (state.state !== 'active' || !state.code || !state.data)
    throw Error('The signer must already be an active wallet on testnet');
  const code = Cell.fromBase64(state.code);
  if (!walletCode[version].equals(code)) {
    const actual = walletVersions.find(v => walletCode[v].equals(code));
    throw Error(
      actual ? `Signer uses ${actual}; select --wallet-version ${actual}` : `Signer code does not match ${version}`,
    );
  }
  const data = Cell.fromBase64(state.data).beginParse();
  if (version === 'w5r1' && !data.loadBit()) throw Error('The wallet has disabled key-based signatures');
  const seqno = data.loadUint(32);
  const id = data.loadUint(32);
  const publicKey = data.loadBuffer(32);
  const wallet =
    version === 'w5r1'
      ? WalletContractV5R1.create({ publicKey, walletId: { networkGlobalId: testnet } })
      : WalletContractV4.create({ workchain: 0, publicKey, walletId: id });
  if (
    !wallet.address.equals(address) ||
    (version === 'w5r1' && id !== wallet.init.data.beginParse().skip(33).loadUint(32))
  ) {
    throw Error(
      version === 'w5r1'
        ? 'Signer must use the default W5R1 testnet wallet configuration'
        : 'Signer does not match the V4R2 wallet address',
    );
  }
  if (typeof state.balance !== 'string' || !/^\d+$/.test(state.balance))
    throw Error('Could not read the signer balance');
  return { wallet, seqno, balance: BigInt(state.balance) };
}

export function signedPlan(review, signer, keys, timeout) {
  if (!signer.wallet.publicKey.equals(keys.publicKey))
    throw Error('The recovery phrase does not match the expected signer');
  const total = review.messages.reduce((sum, m) => sum + m.amount, 0n);
  if (signer.balance <= total) throw Error('The wallet needs enough testnet Gram for the messages plus network fees');
  const body = signer.wallet.createTransfer({
    seqno: signer.seqno,
    secretKey: keys.secretKey,
    timeout,
    sendMode: SendMode.PAY_GAS_SEPARATELY | SendMode.IGNORE_ERRORS,
    messages: review.messages.map(m =>
      internal({ to: m.address, value: m.amount, bounce: !m.init, init: m.init, body: m.body }),
    ),
  });
  return beginCell()
    .store(storeMessage(external({ to: signer.wallet.address, body })))
    .endCell();
}

export function adminReview({ transaction }, [action, destination, target], codeHash) {
  if (
    !adminCommands.includes(action) ||
    !/^[0-9a-f]{64}$/.test(codeHash) ||
    transaction.network !== String(testnet) ||
    transaction.messages.length !== 1
  )
    throw Error('Expected a testnet collection admin plan');
  const address = testnetAddress(destination);
  const next = target === undefined ? null : testnetAddress(target);
  if ((action === 'accept-admin') !== (next === null) || next?.equals(address))
    throw Error('Invalid collection admin target');
  const body =
    action === 'set-validator'
      ? setValidatorBody(next)
      : action === 'nominate-admin'
        ? nominateAdminBody(next)
        : acceptAdminBody();
  const msg = transaction.messages[0];
  if (
    !address.equals(testnetAddress(msg.address)) ||
    msg.stateInit ||
    msg.amount !== actionAllowance.toString() ||
    !body.equals(Cell.fromBase64(msg.payload))
  ) {
    throw Error('Collection admin message does not match the command');
  }
  return { action, next, codeHash, messages: [{ address, name: 'collection', body, amount: actionAllowance }] };
}

async function collectionRoles(review, rpc, deadline) {
  const state = await rpc.getState(review.messages[0].address, deadline);
  if (
    state.state !== 'active' ||
    !state.code ||
    !state.data ||
    Cell.fromBase64(state.code).hash().toString('hex') !== review.codeHash
  ) {
    throw Error('Collection is not active with the expected code hash');
  }
  // The nominee has no getter. Only read this storage layout after checking its code.
  const registry = Cell.fromBase64(state.data).beginParse();
  const validator = registry.loadAddress();
  registry.loadRef(); // item template
  const config = registry.loadRef().beginParse();
  const admin = config.loadAddress();
  config.loadAddress(); // treasury
  config.skip(64); // revision
  config.loadCoins();
  config.loadCoins();
  config.skip(18); // sale bps and pause flags
  const nominee = config.loadMaybeRef()?.beginParse().loadAddress() ?? null;
  config.endParse();
  return { admin, validator, nominee };
}

export async function checkAdminTarget(review, signer, rpc) {
  const roles = await collectionRoles(review, rpc);
  if (review.action === 'accept-admin') {
    if (!roles.nominee?.equals(signer)) throw Error('Signer is not the collection’s pending admin nominee');
  } else if (!roles.admin.equals(signer)) throw Error('Signer is not the current collection admin');
  let validatorCode;
  if (review.action === 'set-validator') {
    if (roles.validator.equals(review.next)) throw Error('This validator is already selected');
    const next = await rpc.getState(review.next);
    if (next.state !== 'active' || !next.code) throw Error('Replacement validator is not active');
    validatorCode = Cell.fromBase64(next.code).hash().toString('hex');
  } else if (
    review.action === 'nominate-admin' &&
    (roles.admin.equals(review.next) || roles.nominee?.equals(review.next))
  ) {
    throw Error('This address is already the admin or pending nominee');
  }
  return { ...roles, validatorCode };
}

export async function verifyAdmin(
  review,
  signer,
  rpc,
  { now = Date.now, wait = ms => new Promise(r => setTimeout(r, ms)), timeoutMs = 60000 } = {},
) {
  const deadline = now() + timeoutMs;
  while (now() < deadline) {
    try {
      const { admin, nominee, validator } = await collectionRoles(review, rpc, deadline);
      if (
        review.action === 'set-validator'
          ? validator.equals(review.next)
          : review.action === 'nominate-admin'
            ? nominee?.equals(review.next)
            : admin.equals(signer) && !nominee
      )
        return true;
    } catch {
      /* An RPC error does not establish a transaction result. */
    }
    if (now() < deadline) await wait(Math.min(3000, deadline - now()));
  }
  return false;
}

export function prompt(label) {
  const rl = createInterface({ input: process.stdin, output: process.stderr, terminal: true, historySize: 0 });
  return new Promise((resolve, reject) => {
    rl.once('close', () => reject(Error('Canceled before broadcast')));
    rl.once('SIGINT', () => rl.close());
    rl.question(label, answer => {
      resolve(answer);
      rl.close();
    });
  });
}

export function readRecoveryWords({ input = process.stdin, prompts = process.stderr, choose = false } = {}) {
  const count = 24,
    words = [];
  // Keep readline's editing keys but discard all input echo, including redraws.
  const muted = new Writable({
    write(_chunk, _encoding, done) {
      done();
    },
  });
  const rl = createInterface({ input, output: muted, terminal: true, historySize: 0 });
  let mode = choose ? null : '1';
  const next = () =>
    prompts.write(
      mode === '1'
        ? `Word ${String(words.length + 1).padStart(2)} of ${count}: `
        : mode === '2'
          ? 'All 24 words separated by spaces: '
          : '1. One word at a time\n2. All words separated by spaces\nChoose 1 or 2: ',
    );
  return new Promise((resolve, reject) => {
    rl.once('close', () => {
      if (words.length === count) resolve(words);
      else {
        words.fill('');
        prompts.write('\n');
        reject(Error('Canceled before broadcast'));
      }
    });
    rl.once('SIGINT', () => rl.close());
    rl.on('line', line => {
      if (words.length === count) return;
      prompts.write('\n');
      const word = line.trim().toLowerCase();
      if (!mode) {
        if (word === '1' || word === '2') mode = word;
      } else if (mode === '2') {
        const phrase = word.split(/\s+/);
        if (phrase.length !== count) prompts.write('Enter exactly 24 words.\n');
        else {
          const bad = phrase.findIndex(w => !recoveryWordList.has(w));
          if (bad !== -1) prompts.write(`Word ${bad + 1} is not on the TON recovery word list. Try again.\n`);
          else words.push(...phrase);
        }
        phrase.fill('');
      } else if (!/^[a-z]+$/.test(word)) prompts.write('Enter one word and press Enter.\n');
      else if (!recoveryWordList.has(word)) {
        prompts.write(`Word ${words.length + 1} is not on the TON recovery word list. Try that position again.\n`);
      } else words.push(word);
      if (words.length === count) rl.close();
      else next();
    });
    prompts.write('Recovery phrase — input is hidden. Press Ctrl+C to cancel.\n');
    next();
  });
}

export function requireTerminal() {
  if (!process.stdin.isTTY || !process.stderr.isTTY)
    throw Error('Local signing requires an interactive terminal; do not pipe a recovery phrase');
}

export async function withLocalKeys(first, use, { choose = false } = {}) {
  const words = await readRecoveryWords({ choose });
  let keys;
  try {
    if (!(await mnemonicValidate(words))) throw Error('Expected a valid 24-word TON recovery phrase');
    keys = await mnemonicToPrivateKey(words);
    if (!first.wallet.publicKey.equals(keys.publicKey))
      throw Error('The recovery phrase does not match the expected signer');
    words.fill('');
    return await use(keys);
  } finally {
    words.fill('');
    keys?.secretKey.fill(0);
  }
}

export async function submit(rpc, message, action, report = console.log) {
  const hash = message.hash().toString('hex');
  try {
    await rpc.sendBoc(message.toBoc().toString('base64'));
  } catch {
    throw Error(
      `${action} broadcast result uncertain; do not resend before checking testnet. Signed message hash: ${hash}`,
    );
  }
  report(`Submitted to TON testnet (${action}). Signed message hash: ${hash}`);
}

export function showSigner(address, version, action) {
  console.error(`Network: TON testnet\nSigner:  ${display(address)} (${version.toUpperCase()})\nAction:  ${action}`);
  if (version === 'v4r2') console.error('Use a dedicated testnet wallet: V4R2 signatures are not network-bound.');
}

export async function signLocally(plan, signerAddress, { version = 'w5r1', command, collectionCodeHash } = {}) {
  requireTerminal();
  const address = testnetAddress(signerAddress);
  const admin = adminCommands.includes(command?.[0]);
  const review = admin ? adminReview(plan, command, collectionCodeHash) : deploymentReview(plan);
  const rpc = createTestnetRpc();
  const preflight = () => (admin ? checkAdminTarget(review, address, rpc) : checkTargets(review, rpc.getState));
  const before = await preflight();
  // Reject incompatible or unfunded wallets before prompting for secrets.
  const first = activeSigner(address, await rpc.getState(address), version);
  const total = review.messages.reduce((sum, m) => sum + m.amount, 0n);
  if (first.balance <= total) throw Error('The wallet needs enough testnet Gram for the messages plus network fees');
  showSigner(address, version, review.action);
  if (admin) {
    console.error(`Current admin: ${display(before.admin)}`);
    if (review.action === 'set-validator')
      console.error(
        `Current validator: ${display(before.validator)}\nNew validator: ${display(review.next)}\nNew code hash: ${before.validatorCode}`,
      );
    else
      console.error(
        `Current nominee: ${before.nominee ? display(before.nominee) : 'none'}${review.next ? `\nNew nominee: ${display(review.next)}` : ''}`,
      );
  }
  for (const m of review.messages) console.error(`  ${m.name}: ${display(m.address)} — ${fromNano(m.amount)} Gram`);
  if (review.terms) {
    const { admin, treasury, mintFee, placementFee, saleBps } = review.terms;
    console.error(
      `Validator: ${display(review.validator.address)}\nAdmin:     ${display(admin)}\nTreasury:  ${display(treasury)}`,
    );
    console.error(
      `Mint fee: ${fromNano(mintFee)} Gram; placement: ${fromNano(placementFee)} Gram; sale: ${saleBps / 100}%`,
    );
  }
  console.error(`Total: ${fromNano(total)} testnet Gram + wallet network fees`);
  if ((await prompt(`Type "${review.action}" to continue: `)) !== review.action)
    throw Error('Canceled before broadcast');

  const message = await withLocalKeys(first, async keys => {
    // The user may have paused at either prompt. Do not reuse a stale plan or wallet state.
    const after = await preflight();
    if (
      admin &&
      !['admin', 'validator', 'nominee', 'validatorCode'].every(k => String(before[k]) === String(after[k]))
    ) {
      throw Error('Collection or validator changed; review a fresh plan before signing');
    }
    const current = activeSigner(address, await rpc.getState(address), version);
    if (current.seqno !== first.seqno)
      throw Error('The wallet sequence number changed; review a fresh plan before signing');
    return signedPlan(review, current, keys, Math.floor(Date.now() / 1000) + 300);
  });
  await submit(rpc, message, review.action);
  if (admin) {
    if (!(await verifyAdmin(review, address, rpc)))
      throw Error('Collection change not confirmed yet; check testnet before retrying');
    console.log(`Verified on TON testnet: ${review.action}`);
  }
}

export function validatorRolloutReview({ deployment, rotation }, collection, codeHash) {
  const deploy = deploymentReview(deployment);
  if (deploy.action !== 'deploy validator') throw Error('Expected a standalone validator deployment');
  const rotate = adminReview(rotation, ['set-validator', collection, display(deploy.validator.address)], codeHash);
  return { deploy, rotate };
}

function isExpectedValidator(review, state) {
  return (
    state.state === 'active' &&
    state.code &&
    Cell.fromBase64(state.code).hash().toString('hex') === review.deploy.validator.codeHash
  );
}

export async function checkValidatorRollout(review, address, version, rpc, deadline) {
  const roles = await collectionRoles(review.rotate, rpc, deadline);
  if (!roles.admin.equals(address)) throw Error('Signer is not the current collection admin');
  const target = await rpc.getState(review.rotate.next, deadline);
  const ready = Boolean(isExpectedValidator(review, target));
  if (!ready && (target.state !== 'uninitialized' || target.last_transaction_id?.lt !== '0')) {
    throw Error('Replacement address has unexpected on-chain state or code; refusing to deploy or switch');
  }
  if (roles.validator.equals(review.rotate.next)) {
    if (!ready) throw Error('The selected validator is not active with the expected code');
    return { selected: true, ready };
  }
  const signer = activeSigner(address, await rpc.getState(address, deadline), version);
  const total = review.rotate.messages[0].amount + (ready ? 0n : review.deploy.messages[0].amount);
  if (signer.balance <= total)
    throw Error('The wallet needs enough testnet Gram for both planned messages and network fees');
  return { selected: false, ready, previous: roles.validator, signer, total };
}

export async function runValidatorRollout(
  review,
  address,
  version,
  keys,
  before,
  { rpc, now = Date.now, wait = ms => new Promise(r => setTimeout(r, ms)), timeoutMs = 60000, report = console.log },
) {
  const preflight = deadline => checkValidatorRollout(review, address, version, rpc, deadline);
  const after = await preflight();
  if (
    after.selected ||
    before.ready !== after.ready ||
    !after.previous.equals(before.previous) ||
    after.signer.seqno !== before.signer.seqno
  )
    throw Error('Collection, validator or wallet changed; review a fresh plan before signing');
  let { signer } = after;
  const expiration = () => Math.floor(now() / 1000) + 300;
  if (!after.ready) {
    await submit(rpc, signedPlan(review.deploy, signer, keys, expiration()), 'deploy validator', report);
    const deadline = now() + timeoutMs;
    const expectedSeqno = signer.seqno + 1;
    let observed;
    while (now() < deadline) {
      let state;
      try {
        state = await rpc.getState(review.rotate.next, deadline);
      } catch {
        /* Retry reads only. Never resend a deployment automatically. */
      }
      if (state?.state === 'active') {
        if (!isExpectedValidator(review, state))
          throw Error('Validator code does not match. Collection was not switched');
        const current = await preflight(deadline);
        if (current.selected || !current.ready || !current.previous.equals(before.previous)) {
          throw Error('Collection or validator changed after deployment; no switch was sent by this command');
        }
        if (current.signer.seqno > expectedSeqno) {
          throw Error('Wallet sequence number advanced unexpectedly after deployment; no switch was sent');
        }
        if (current.signer.seqno === expectedSeqno) {
          observed = current.signer;
          break;
        }
      }
      if (now() < deadline) await wait(Math.min(3000, deadline - now()));
    }
    if (!observed)
      throw Error('Deployment not verified; no switch was sent. Check deploy-validator --verify before retrying');
    signer = observed;
    report(`Verified validator code at ${display(review.rotate.next)}`);
  }
  await submit(rpc, signedPlan(review.rotate, signer, keys, expiration()), 'set-validator', report);
}

export async function signValidatorRollout(plans, collection, codeHash, signerAddress, version = 'w5r1') {
  requireTerminal();
  const address = testnetAddress(signerAddress);
  const review = validatorRolloutReview(plans, collection, codeHash);
  const rpc = createTestnetRpc();
  const before = await checkValidatorRollout(review, address, version, rpc);
  if (before.selected) {
    console.log('The collection already points to the verified validator. Nothing to send.');
    return;
  }
  showSigner(address, version, validatorRolloutCommand);
  console.error(
    `Collection: ${display(review.rotate.messages[0].address)}\nCurrent validator: ${display(before.previous)}\nReplacement: ${display(review.rotate.next)}\nExpected code hash: ${review.deploy.validator.codeHash}`,
  );
  if (before.ready) console.error('Deployment: skip; active code already matches.');
  else
    console.error(`1. Deploy validator: ${fromNano(review.deploy.messages[0].amount)} Gram. Verify before switching.`);
  console.error(
    `Switch collection: ${fromNano(review.rotate.messages[0].amount)} Gram.\nTotal: ${fromNano(before.total)} testnet Gram + wallet network fees`,
  );
  if (
    (await prompt(`Type "${validatorRolloutCommand}" to confirm the displayed actions: `)) !== validatorRolloutCommand
  ) {
    throw Error('Canceled before broadcast');
  }
  await withLocalKeys(before.signer, keys => runValidatorRollout(review, address, version, keys, before, { rpc }));
  if (!(await verifyAdmin(review.rotate, address, rpc)))
    throw Error('Collection switch not confirmed yet; check the validator pointer before retrying');
  console.log(`Verified collection validator: ${display(review.rotate.next)}`);
}
