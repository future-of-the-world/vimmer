import { Address, Cell } from '@ton/core';
import { readFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';
import { collectionHashes, deploymentHashes } from '../protocol/contract-releases.mjs';
import { approvedPolicy } from '../protocol/mint-policy.mjs';
import { checkRoute } from '../protocol/verify-contracts.mjs';
import { code } from './testnet.mjs';
import { createTonRpc, deploymentReview } from './testnet-local-sign.mjs';
import { networkForChain, publicRpc, tonNetwork } from '../protocol/network.mjs';
const sleep = ms => new Promise(resolve => setTimeout(resolve, ms));

function integer(entry) {
  if (entry?.[0] !== 'num' || typeof entry[1] !== 'string') throw Error('Invalid number from collection getter');
  const value = entry[1];
  return value.startsWith('-') ? -BigInt(value.slice(1)) : BigInt(value);
}
function address(entry) {
  if (!['cell', 'slice'].includes(entry?.[0]) || typeof entry[1]?.bytes !== 'string')
    throw Error('Invalid address from collection getter');
  return Cell.fromBase64(entry[1].bytes).beginParse().loadAddress();
}

// Website releases target an existing collection. Unlike a fresh deployment,
// its validator, fees and item template may legitimately have changed.
export async function verifyGallery(bundle, rpc) {
  const header = /^const VIMMER_TON_CONFIG = (\{[^\n]+\});\n/.exec(bundle);
  if (!header) throw Error('Missing staged Vimmers configuration');
  const config = JSON.parse(header[1]);
  const network = tonNetwork(config.network);
  publicRpc(network, config.rpc);
  rpc ??= createTonRpc(network.name, { apiKey: null });
  const collection = Address.parseRaw(config.vimmersAddress);
  const expected = await code(config.controllerCodeHash ? 'mint/collection' : 'collection');
  const compiled = expected.hash().toString('hex');
  if (
    config.controllerCodeHash
      ? compiled !== deploymentHashes.collection || !collectionHashes.includes(config.collectionCodeHash)
      : config.collectionCodeHash !== compiled
  )
    throw Error('Staged gallery collection code hash mismatch');
  const deadline = Date.now() + 60_000;
  const state = await rpc.getState(collection, deadline);
  if (
    state.state !== 'active' ||
    !state.code ||
    Cell.fromBase64(state.code).hash().toString('hex') !== config.collectionCodeHash
  ) {
    throw Error(`The ${network.name} collection is inactive or its code hash differs from the compiled contract`);
  }
  if (config.controllerCodeHash) {
    for (const role of ['initializer', 'page', 'item', 'controller', 'pricing', 'validator']) {
      const expected = (await code('mint/' + role)).hash().toString('hex');
      const staged = ['initializer', 'page', 'item'].includes(role)
        ? config.mintCode?.[role]
        : config[role + 'CodeHash'];
      if (staged !== expected) throw Error('Unexpected ' + role + ' code hash in staged gallery');
    }
    if (Cell.fromBase64(config.initializer).hash().toString('hex') !== config.mintCode.initializer) {
      throw Error('Unexpected discovery initializer');
    }
    const route = await checkRoute(collection, {
      config,
      expected: config.mintCode,
      state: target => (target.equals(collection) ? state : rpc.getState(target, deadline)),
      read: async (target, method) =>
        (await rpc.getMethod(target, method, deadline)).map(entry =>
          entry[0] === 'num' ? integer(entry) : Cell.fromBase64(entry[1].bytes),
        ),
    });
    if (config.mintPolicies) {
      const policy = approvedPolicy(config, {
        controller: route.controller.toRawString(),
        pricing: route.pricing.toRawString(),
        validator: route.validator.toRawString(),
        route: String(route.route),
        revision: String(route.revision),
        mintFeeNano: String(route.mintFee),
        years: route.years,
      });
      if (route.unit > BigInt(policy.maxUnitNano) || route.codeCells !== BigInt(config.itemCells))
        throw Error('Unapproved storage terms');
    }
    if (route.draining) throw Error('Controller is draining');
  } else {
    address((await rpc.getMethod(collection, 'get_validator', deadline))[0]);
  }
  return network.name;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    const network = await verifyGallery(readFileSync(process.argv[2], 'utf8'));
    console.log(`Verified ${network} collection code hash and getter interface.`);
  } catch (error) {
    console.error('Gallery verification failed:', error.message);
    process.exitCode = 1;
  }
}

async function compareCollection(review, target, rpc, deadline) {
  const collection = target.address;
  const validator = address((await rpc.getMethod(collection, 'get_validator', deadline))[0]);
  const data = await rpc.getMethod(collection, 'get_config', deadline);
  const t = review.terms;
  const checks = [
    ['validator', validator.equals(review.validator.address)],
    ['configuration revision', integer(data[0]) === t.revision],
    ['admin', address(data[1]).equals(t.admin)],
    ['treasury', address(data[2]).equals(t.treasury)],
    ['mint fee', integer(data[3]) === t.mintFee],
    ['placement fee', integer(data[4]) === t.placementFee],
    ['sale fee', integer(data[5]) === BigInt(t.saleBps)],
    ['mint pause flag', integer(data[6]) === BigInt(t.mintPaused)],
    ['offers pause flag', integer(data[7]) === BigInt(t.offersPaused)],
  ];
  return checks.filter(([, matches]) => !matches).map(([field]) => field);
}

export async function verifyDeployment(plan, { now = Date.now, wait = sleep, timeoutMs = 60_000, rpc } = {}) {
  const network = networkForChain(plan.transaction.network);
  if (!network) throw Error('Unsupported TON deployment network');
  const review = deploymentReview(plan, network.name);
  rpc ??= createTonRpc(network.name, { now, wait });
  const display = address => address.toString({ testOnly: network.testOnly, bounceable: false });
  const deadline = now() + timeoutMs;
  // With --only collection, the validator is not a message destination, but it still must match.
  const targets = [review.validator, ...review.messages.filter(m => m.name === 'collection')];
  const results = targets.map(({ name, address }) => ({
    name,
    address: display(address),
    status: 'pending',
    detail: 'not yet observed',
  }));
  while (now() < deadline && results.some(row => row.status === 'pending')) {
    for (const [i, target] of targets.entries()) {
      const row = results[i];
      if (row.status !== 'pending' || now() >= deadline) continue;
      try {
        const state = await rpc.getState(target.address, deadline);
        if (state.state === 'frozen') {
          Object.assign(row, { status: 'mismatch', detail: 'account is frozen' });
          continue;
        }
        if (state.state !== 'active') {
          row.detail = 'not active yet';
          continue;
        }
        if (!state.code) {
          row.detail = 'active, but RPC did not return code';
          continue;
        }
        if (Cell.fromBase64(state.code).hash().toString('hex') !== target.codeHash) {
          Object.assign(row, { status: 'mismatch', detail: 'active with an unexpected code hash' });
          continue;
        }
        const mismatches = target.name === 'collection' ? await compareCollection(review, target, rpc, deadline) : [];
        if (mismatches.length)
          Object.assign(row, { status: 'mismatch', detail: `active, but differs from plan: ${mismatches.join(', ')}` });
        else
          Object.assign(row, {
            status: 'verified',
            detail:
              target.name === 'collection'
                ? `active; code hash, validator and initial configuration match`
                : 'active; code hash matches',
          });
      } catch {
        row.detail = 'could not complete the on-chain reads';
      }
    }
    if (results.some(row => row.status === 'pending') && now() < deadline) await wait(Math.min(3000, deadline - now()));
  }
  return results;
}

export async function printDeploymentVerification(plan) {
  console.log(`Checking TON ${networkForChain(plan.transaction.network)?.name} for up to 60 seconds…`);
  const rows = await verifyDeployment(plan);
  const labels = { verified: 'Verified', mismatch: 'Unexpected state', pending: 'Not confirmed yet' };
  for (const { name, address, status, detail } of rows)
    console.log(`${labels[status]} — ${name} ${address}: ${detail}`);
  const verified = rows.every(row => row.status === 'verified');
  if (!verified)
    console.error('Do not resend based on this result. Recheck the same plan with --verify (omit signing flags).');
  return verified;
}
