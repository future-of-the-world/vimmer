import { existsSync, mkdirSync, renameSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { Cell, contractAddress, fromNano, loadStateInit, toNano } from '@ton/core';
import { actionAllowance } from '../protocol/client.mjs';
import { authorize } from '../protocol/collection-registry.mjs';
import { getterValues } from '../chain/collection-monitor.mjs';
import { deploymentHashes } from '../protocol/contract-releases.mjs';
import { checkRoute } from '../protocol/verify-contracts.mjs';
import { plan } from './testnet.mjs';
import {
  activeSigner,
  createTestnetRpc,
  prompt,
  requireTerminal,
  showSigner,
  signedPlan,
  submit,
  testnetAddress,
  walletVersion,
  withLocalKeys,
} from './testnet-local-sign.mjs';

const help = `Usage: ./bin/deploy-testnet [ADMIN TREASURY MINT_GRAM]
  With no arguments, enter the three public values interactively.
  Use testnet-only friendly addresses. ADMIN must be an active W5R1 or V4R2
  testnet wallet. Mint price is in GRAM (minimum 0.05).
  Review and confirm once, then enter 24 hidden words individually or in one line.
  Deploy missing accounts, verify, then authorize the Controller. Never deploy websites.
  Allow 1.2 testnet GRAM in the active wallet for a fresh deployment.
  Public results and submission guards: local/testnet/<collection hash>/
  Rerun with identical inputs to verify progress. Unconfirmed submissions are not retried.`;

// Keep fee headroom for each transfer, including authorization-only resumes.
const deployBuffer = toNano('0.04');
const authorizeBuffer = toNano('0.01');
const sum = messages => messages.reduce((n, m) => n + m.amount, 0n);
const root = fileURLToPath(new URL('../../local/testnet/', import.meta.url));

export async function prepareDeployment([admin, treasury, price]) {
  const address = testnetAddress(admin);
  testnetAddress(treasury);
  const release = '1';
  if (!/^\d+(\.\d{1,9})?$/.test(price)) throw Error('Expected a mint price in GRAM');
  const { contracts, transaction } = await plan(['plan-collection', treasury, admin, release, price]);
  const messages = transaction.messages.map(m => {
    const to = testnetAddress(m.address);
    const name = Object.keys(contracts).find(key => testnetAddress(contracts[key].address).equals(to));
    const init = loadStateInit(Cell.fromBase64(m.stateInit).beginParse());
    if (
      !name ||
      m.payload ||
      !contractAddress(0, init).equals(to) ||
      init.code.hash().toString('hex') !== deploymentHashes[name]
    ) {
      throw Error('Unexpected collection deployment target');
    }
    return { name, address: to, amount: BigInt(m.amount), init };
  });
  if (
    transaction.network !== '-3' ||
    messages.map(m => m.name).join() !== 'validator,pricing,collection,controller' ||
    sum(messages) !== toNano('1.1')
  )
    throw Error('Unexpected testnet deployment plan');
  const [validator, pricing, collection, controller] = messages;
  // Verify what will actually be embedded, not just separately compiled files.
  const settings = collection.init.data.refs[0];
  const [initializer, page] = settings.refs[3].refs;
  for (const [role, cell] of Object.entries({ initializer, page, item: settings.refs[0] })) {
    if (cell.hash().toString('hex') !== deploymentHashes[role]) throw Error('Unexpected ' + role + ' template');
  }
  const authorization = { address: collection.address, amount: actionAllowance, body: authorize(controller.address) };
  const config = {
    network: 'testnet',
    admin,
    treasury,
    release,
    price,
    contracts,
    hashes: deploymentHashes,
    VIMMER_TON_NETWORK: 'testnet',
    VIMMER_TON_VIMMERS_ADDRESS: contracts.collection.address,
    VIMMER_TON_COLLECTION_CODE_HASH: deploymentHashes.collection,
  };
  return { address, messages, validator, pricing, collection, controller, authorization, config };
}

async function inspect(review, rpc, deadline) {
  const { collection, controller, pricing, validator, config } = review;
  const states = new Map(),
    missing = [];
  for (const target of review.messages) {
    const state = await rpc.getState(target.address, deadline);
    if (state.state === 'uninitialized' && state.last_transaction_id?.lt === '0') {
      missing.push(target);
      continue;
    }
    if (state.state !== 'active' || !state.code || !state.data || !Cell.fromBase64(state.code).equals(target.init.code))
      throw Error('Unexpected ' + target.name + ' account');
    states.set(target.address.toRawString(), state);
  }
  const state = address => states.get(address.toRawString());
  const read = async (address, method) => getterValues(await rpc.getMethod(address, method, deadline));
  let authorized = false;
  if (state(collection.address)) {
    const [admin] = await read(collection.address, 'get_admin');
    if (!admin.beginParse().loadAddress().equals(review.address)) throw Error('Collection admin changed');
    const [issuer] = await read(collection.address, 'get_mint_controller');
    const current = issuer.beginParse().loadAddress();
    authorized = current.equals(controller.address);
    if (!authorized && (current.workChain !== 0 || !current.hash.equals(Buffer.alloc(32))))
      throw Error('Another Controller is already authorized');
    if (authorized && missing.length) throw Error('Authorized route has missing contracts; refusing to redeploy');
  }
  for (const target of review.messages) {
    const account = state(target.address);
    if (!account) continue;
    if (!authorized && !Cell.fromBase64(account.data).equals(target.init.data)) {
      throw Error('Unexpected initial ' + target.name + ' configuration');
    }
    if (!/^\d+$/.test(account.balance) || BigInt(account.balance) <= 0n) throw Error('Unfunded ' + target.name);
  }
  if (!missing.length) {
    const route = await checkRoute(collection.address, { state, read, expected: deploymentHashes }, controller.address);
    const quote = await read(pricing.address, 'get_quote');
    if (
      !route.validator.equals(validator.address) ||
      !route.pricing.equals(pricing.address) ||
      !quote[1].beginParse().loadAddress().equals(testnetAddress(config.treasury)) ||
      route.mintFee !== toNano(config.price) ||
      route.mintPaused
    )
      throw Error('Unexpected testnet mint route or terms');
  }
  return { missing, authorized, states };
}

function describe(state) {
  return state.authorized ? 'verified' : state.missing.map(t => t.name).join(', ') || 'authorize only';
}

// Record only a public message hash before the single broadcast attempt.
// Exclusive creation also stops two concurrent invocations from paying twice.
function guard(directory, step) {
  return join(directory, step + '.submission.json');
}

export async function deployTestnet(
  review,
  {
    rpc,
    directory = join(root, review.collection.address.hash.toString('hex')),
    confirm,
    unlock,
    now = Date.now,
    wait = ms => new Promise(resolve => setTimeout(resolve, ms)),
    report = console.log,
    timeoutMs = 120000,
  },
) {
  const { address, config, authorization } = review;
  const before = await inspect(review, rpc);
  const output = join(directory, 'deployment.json');
  function finish(state) {
    mkdirSync(directory, { recursive: true });
    const balancesNano = Object.fromEntries(
      review.messages.map(t => [t.name, state.states.get(t.address.toRawString()).balance]),
    );
    const temp = output + '.' + process.pid;
    writeFileSync(temp, JSON.stringify({ ...config, balancesNano }, null, 2) + '\n', { flag: 'wx' });
    renameSync(temp, output);
    report('Verified testnet deployment: ' + output);
    return output;
  }
  if (before.authorized) return finish(before);
  for (const step of before.missing.length ? ['deploy', 'authorize'] : ['authorize']) {
    if (existsSync(guard(directory, step)) || existsSync(output)) {
      throw Error('Previous ' + step + ' not confirmed. Check testnet before retrying; nothing sent.');
    }
  }
  const initial = await rpc.getState(address);
  const version = walletVersion(initial);
  const first = activeSigner(address, initial, version);
  const total = sum(before.missing) + authorization.amount;
  const minimum = total + authorizeBuffer + (before.missing.length ? deployBuffer : 0n);
  const checkBalance = (signer, required = minimum) => {
    if (signer.balance < required)
      throw Error('Need at least ' + fromNano(required) + ' testnet GRAM including fee headroom');
  };
  checkBalance(first);
  if (!(await confirm({ before, first, version, total }))) throw Error('Canceled before broadcast');
  return unlock(first, async keys => {
    const after = await inspect(review, rpc);
    let signer = activeSigner(address, await rpc.getState(address), version);
    if (describe(before) !== describe(after) || signer.seqno !== first.seqno)
      throw Error('Deployment or wallet changed; review a fresh plan');
    checkBalance(signer);
    mkdirSync(directory, { recursive: true });
    async function send(step, messages) {
      const message = signedPlan({ messages }, signer, keys, Math.floor(now() / 1000) + 300);
      const record = { step, seqno: signer.seqno, hash: message.hash().toString('hex'), contracts: config.contracts };
      writeFileSync(guard(directory, step), JSON.stringify(record) + '\n', { flag: 'wx', flush: true });
      await submit(rpc, message, step, report);
      const deadline = now() + timeoutMs;
      while (now() < deadline) {
        const current = activeSigner(address, await rpc.getState(address, deadline), version);
        if (current.seqno > signer.seqno + 1)
          throw Error('Unexpected wallet sequence number; no further messages sent');
        if (current.seqno === signer.seqno + 1) {
          const result = await inspect(review, rpc, deadline);
          if (step === 'deploy' && result.authorized) throw Error('Controller changed during deployment');
          if (!result.missing.length && (step === 'deploy' || result.authorized)) {
            signer = current;
            return result;
          }
        }
        await wait(Math.min(3000, Math.max(0, deadline - now())));
      }
      throw Error(step + ' not confirmed; check testnet before retrying');
    }
    if (after.missing.length) {
      await send('deploy', after.missing);
      const verified = activeSigner(address, await rpc.getState(address), version);
      if (verified.seqno !== signer.seqno) throw Error('Wallet changed after deployment; no authorization sent');
      signer = verified;
      checkBalance(signer, authorization.amount + authorizeBuffer);
      report('Verified deployed contracts and mint route');
    }
    return finish(await send('authorize', [authorization]));
  });
}

async function main(args) {
  if (args.length === 1 && ['--help', '-h'].includes(args[0])) return console.log(help);
  if ((process.env.VIMMER_TON_NETWORK ?? 'testnet') !== 'testnet') throw Error('Deployment is testnet-only');
  if (args.length && args.length !== 3) throw Error(help);
  requireTerminal();
  if (!args.length) {
    for (const label of ['Admin wallet', 'Treasury wallet', 'Mint price (GRAM)']) {
      args.push((await prompt(label + ': ')).trim());
    }
  }
  const review = await prepareDeployment(args);
  const { address, config } = review;
  await deployTestnet(review, {
    rpc: createTestnetRpc(),
    async confirm({ before, first, version, total }) {
      showSigner(address, version, 'deploy-testnet');
      console.error(
        `Treasury: ${config.treasury}\nMint price: ${config.price} GRAM\nValidator instance: ${config.release}`,
      );
      for (const t of review.messages) {
        console.error(
          t.name,
          config.contracts[t.name].address,
          before.missing.includes(t) ? fromNano(t.amount) + ' GRAM' : 'already deployed',
        );
      }
      console.error(`Authorize Controller: ${fromNano(review.authorization.amount)} GRAM`);
      console.error(`Total: ${fromNano(total)} GRAM + network fees\nWallet balance: ${fromNano(first.balance)} GRAM`);
      return (await prompt('Type "deploy-testnet" to confirm: ')) === 'deploy-testnet';
    },
    unlock: (first, use) => withLocalKeys(first, use, { choose: true }),
  });
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main(process.argv.slice(2)).catch(error => {
    console.error(error.message);
    process.exitCode = 1;
  });
}
