import { Address, Cell } from '@ton/core';
import { readFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';
import { acceptsService } from './core-release.mjs';
import { code } from './testnet.mjs';
import { canvasBudget } from './core-validator.mjs';
import { createTonRpc, deploymentReview } from './testnet-local-sign.mjs';
import { networkForChain, publicRpc, tonNetwork } from './network.mjs';
const sleep = ms => new Promise(resolve=>setTimeout(resolve,ms));

function integer(entry) {
  if (entry?.[0] !== 'num' || typeof entry[1] !== 'string') throw Error('Invalid number from collection getter');
  const value = entry[1];
  return value.startsWith('-') ? -BigInt(value.slice(1)) : BigInt(value);
}
function address(entry) {
  if (!['cell','slice'].includes(entry?.[0]) || typeof entry[1]?.bytes !== 'string') throw Error('Invalid address from collection getter');
  return Cell.fromBase64(entry[1].bytes).beginParse().loadAddress();
}

// Website releases target an existing collection. Unlike a fresh deployment,
// its validator, fees and item template may legitimately have changed.
export async function verifyGallery(bundle, rpc) {
  const header = /^const VIMMER_TON_CONFIG = (\{[^\n]+\});\n/.exec(bundle);
  if (!header) throw Error('Missing staged Vimmers configuration');
  const config = JSON.parse(header[1]);
  const network = tonNetwork(config.network);
  publicRpc(network,config.rpc);
  rpc ??= createTonRpc(network.name,{apiKey:null});
  const collection = Address.parseRaw(config.vimmersAddress);
  const expected = await code(config.controllerCodeHash ? 'core/collection' : 'collection');
  if (config.collectionCodeHash !== expected.hash().toString('hex')) throw Error('Staged gallery collection code hash mismatch');
  const deadline = Date.now() + 60_000;
  const state = await rpc.getState(collection,deadline);
  if (state.state !== 'active' || !state.code || !Cell.fromBase64(state.code).hash().equals(expected.hash())) {
    throw Error(`The ${network.name} collection is inactive or its code hash differs from the compiled contract`);
  }
  if (config.controllerCodeHash) {
    const routing = await rpc.getMethod(collection,'get_registry_code',deadline);
    for (const [i,component] of ['initializer','page'].entries()) {
      const expected = (await code('core/'+component)).hash().toString('hex');
      if (integer(routing[i]) !== BigInt('0x'+expected)) throw Error('Unexpected '+component+' code hash');
    }
    const cells = integer((await rpc.getMethod(collection,'get_item_cells',deadline))[0]);
    if (cells<1n || cells>256n) throw Error('Invalid Item code size');
    const controller = address((await rpc.getMethod(collection,'get_mint_controller',deadline))[0]);
    const service = await rpc.getState(controller,deadline);
    const hash = (await code('core/controller')).hash().toString('hex');
    if (config.controllerCodeHash !== hash || service.state !== 'active' || !service.code ||
        !acceptsService(config,'controller',Cell.fromBase64(service.code).hash().toString('hex'))) throw Error('Unexpected controller code hash');
    const terms = await rpc.getMethod(controller,'get_config',deadline);
    if (integer(terms[5])!==0n) throw Error('Controller is draining');
    if (!address(terms[4]).equals(collection)) throw Error('Controller is not bound to this collection');
    for (const [component,index,getter] of [['pricing',2,'get_quote'],['validator',3,'get_limits']]) {
      const target = address(terms[index]);
      const state = await rpc.getState(target,deadline);
      const expected = (await code('core/'+component)).hash().toString('hex');
      if (config[component+'CodeHash'] !== expected || state.state !== 'active' || !state.code ||
          !acceptsService(config,component,Cell.fromBase64(state.code).hash().toString('hex'))) throw Error('Unexpected '+component+' code hash');
      const info = await rpc.getMethod(target,getter,deadline);
      if (component === 'validator') {
        const pool = await rpc.getMethod(target,'get_pool',deadline);
        if (integer(pool[0])!==0n || integer(pool[1])!==3n) throw Error('Expected the primary Validator');
        if (integer(pool[4])!==0n) throw Error('Validator is retired');
        if (integer(info[0]) !== BigInt(canvasBudget.bytes) || integer(info[1]) !== BigInt(canvasBudget.strokes)) throw Error('Unexpected validator limits');
      } else {
        address(info[1]);
        if (integer(info[4])>integer(info[2]) || integer(info[5])<=0n || integer(info[6])<=0n) {
          throw Error('Invalid mint funding terms');
        }
      }
    }
  } else {
    address((await rpc.getMethod(collection,'get_validator',deadline))[0]);
  }
  return network.name;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    const network = await verifyGallery(readFileSync(process.argv[2],'utf8'));
    console.log(`Verified ${network} collection code hash and getter interface.`);
  } catch (error) {
    console.error('Gallery verification failed:', error.message);
    process.exitCode = 1;
  }
}

async function compareCollection(review,target,rpc,deadline) {
  const collection = target.address;
  const validator = address((await rpc.getMethod(collection,'get_validator',deadline))[0]);
  const data = await rpc.getMethod(collection,'get_config',deadline);
  const t = review.terms;
  const checks = [
    ['validator',validator.equals(review.validator.address)],
    ['configuration revision',integer(data[0]) === t.revision],
    ['admin',address(data[1]).equals(t.admin)],
    ['treasury',address(data[2]).equals(t.treasury)],
    ['mint fee',integer(data[3]) === t.mintFee],
    ['placement fee',integer(data[4]) === t.placementFee],
    ['sale fee',integer(data[5]) === BigInt(t.saleBps)],
    ['mint pause flag',integer(data[6]) === BigInt(t.mintPaused)],
    ['offers pause flag',integer(data[7]) === BigInt(t.offersPaused)],
  ];
  return checks.filter(([,matches])=>!matches).map(([field])=>field);
}

export async function verifyDeployment(plan,{now=Date.now, wait=sleep, timeoutMs=60_000, rpc}={}) {
  const network = networkForChain(plan.transaction.network);
  if (!network) throw Error('Unsupported TON deployment network');
  const review = deploymentReview(plan,network.name);
  rpc ??= createTonRpc(network.name,{now,wait});
  const display = address => address.toString({testOnly:network.testOnly,bounceable:false});
  const deadline = now()+timeoutMs;
  // With --only collection, the validator is not a message destination, but it still must match.
  const targets = [review.validator,...review.messages.filter(m=>m.name === 'collection')];
  const results = targets.map(({name,address})=>({name,address:display(address),status:'pending',detail:'not yet observed'}));
  while (now() < deadline && results.some(row=>row.status === 'pending')) {
    for (const [i,target] of targets.entries()) {
      const row = results[i];
      if (row.status !== 'pending' || now() >= deadline) continue;
      try {
        const state = await rpc.getState(target.address,deadline);
        if (state.state === 'frozen') {
          Object.assign(row,{status:'mismatch',detail:'account is frozen'});
          continue;
        }
        if (state.state !== 'active') { row.detail = 'not active yet'; continue; }
        if (!state.code) { row.detail = 'active, but RPC did not return code'; continue; }
        if (Cell.fromBase64(state.code).hash().toString('hex') !== target.codeHash) {
          Object.assign(row,{status:'mismatch',detail:'active with an unexpected code hash'});
          continue;
        }
        const mismatches = target.name === 'collection' ? await compareCollection(review,target,rpc,deadline) : [];
        if (mismatches.length) Object.assign(row,{status:'mismatch',detail:`active, but differs from plan: ${mismatches.join(', ')}`});
        else Object.assign(row,{status:'verified',detail:target.name === 'collection'
          ? `active; code hash, validator and initial configuration match`
          : 'active; code hash matches'});
      } catch {
        row.detail = 'could not complete the on-chain reads';
      }
    }
    if (results.some(row=>row.status === 'pending') && now() < deadline) await wait(Math.min(3000,deadline-now()));
  }
  return results;
}

export async function printDeploymentVerification(plan) {
  console.log(`Checking TON ${networkForChain(plan.transaction.network)?.name} for up to 60 seconds…`);
  const rows = await verifyDeployment(plan);
  const labels = {verified:'Verified',mismatch:'Unexpected state',pending:'Not confirmed yet'};
  for (const {name,address,status,detail} of rows) console.log(`${labels[status]} — ${name} ${address}: ${detail}`);
  const verified = rows.every(row=>row.status === 'verified');
  if (!verified) console.error('Do not resend based on this result. Recheck the same plan with --verify (omit signing flags).');
  return verified;
}
