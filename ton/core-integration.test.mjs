import { test } from 'node:test';
import { createHash } from 'node:crypto';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { Blockchain } from '@ton/sandbox';
import { Address, Cell, loadStateInit, toNano } from '@ton/core';
import { plan, deploymentOptions } from './testnet.mjs';
import { verifyGallery } from './testnet-deploy-verify.mjs';
import { createReader } from './vimmers-reader.mjs';
import { canvasEngine } from './canvas-engine.mjs';
import { canvasBudget, maxMintBoc } from './core-validator.mjs';

test('unsigned core plans, verified gallery quotes, NFT reads and preview use the same sandbox contracts',async t=>{
  const chain = await Blockchain.create();
  const [admin,treasury,artist] = await Promise.all(['admin','treasury','artist'].map(n=>chain.treasury(n)));
  const str = x => x.address.toString({testOnly:true});
  const dir = mkdtempSync(join(tmpdir(),'vimmer-core-'));
  t.after(()=>rmSync(dir,{recursive:true,force:true}));
  async function replay(wallet,messages) {
    for (const m of messages) {
      const result = await wallet.send({to:Address.parse(m.address),value:BigInt(m.amount),
        init:m.stateInit ? loadStateInit(Cell.fromBase64(m.stateInit).beginParse()) : undefined,
        body:m.payload ? Cell.fromBase64(m.payload) : undefined});
      for (const tx of result.transactions) assert.equal(tx.description.aborted,false);
    }
  }
  const command = ['plan-core',str(treasury),str(admin),'128','0.2'];
  assert.throws(()=>deploymentOptions([...command,'--send']),/unsigned/);
  await assert.rejects(plan(command,{network:'mainnet'}),/testnet-only/);
  const {contracts,transaction} = await plan(command);
  await replay(admin,transaction.messages);
  const {collection,controller} = contracts;
  await replay(admin,(await plan(['plan-authorize',collection.address,controller.address])).transaction.messages);
  const bundle = join(dir,'gallery.mjs');
  const env = {...process.env,VIMMER_TON_NETWORK:'testnet',VIMMER_TON_VIMMERS_ADDRESS:collection.address,
    VIMMER_TON_COLLECTION_CODE_HASH:collection.codeHash};
  delete env.VIMMER_TON_RPC;
  execFileSync(process.execPath,['build-vimmers.mjs',bundle],{cwd:new URL('.',import.meta.url),env});
  const source = readFileSync(bundle,'utf8');
  const config = JSON.parse(/^const VIMMER_TON_CONFIG = (.+);\n/.exec(source)[1]);
  assert.equal(config.controllerCodeHash,controller.codeHash);
  const rpc = {
    async getState(address) {
      const account = await chain.getContract(address);
      return {state:'active',code:account.accountState.state.code.toBoc().toString('base64')};
    },
    async getMethod(address,method,stack=[]) {
      const args = Array.isArray(stack) ? stack.map(([type,value])=>type==='num'
        ? {type:'int',value:BigInt(value)} : {type:'cell',cell:Cell.fromBase64(value)}) : [];
      const result = await chain.runGetMethod(address,method,args);
      return result.stack.map(x=>x.type==='int' ? ['num',x.value.toString()] :
        [x.type,{bytes:x.cell.toBoc().toString('base64')}]);
    },
  };
  assert.equal(await verifyGallery(source,rpc),'testnet');
  await assert.rejects(verifyGallery(source,{...rpc,getMethod:(address,method,args)=>
    method==='get_registry_code' ? [['num','0'],['num','0']] : rpc.getMethod(address,method,args)}),
    /Unexpected initializer/);
  const workerRole = [['num','1'],['num','0'],['num','0'],['num','0']];
  await assert.rejects(verifyGallery(source,{...rpc,getMethod:(address,method,args)=>
    method==='get_pool' ? workerRole : rpc.getMethod(address,method,args)}),/primary Validator/);
  const transport = { wait:async()=>{}, fetcher:async (url,{body})=>{
    if (!body) return Response.json({ok:true,result:await rpc.getState(Address.parse(new URL(url).searchParams.get('address')))});
    const {address,method,stack} = JSON.parse(body);
    return Response.json({ok:true,result:{exit_code:0,stack:await rpc.getMethod(Address.parse(address),method,stack)}});
  }};
  const reader = createReader(config,transport);
  assert.equal(reader.prepareOffer,undefined);
  const engine = canvasEngine();
  const prepare = async (data,handle,client=reader) => client.prepareMint(data,handle,
    engine.validate_mint_vma(data,canvasBudget.bytes,canvasBudget.strokes));
  const bytes = Buffer.from('564d4102e0','hex');
  const file = join(dir,'test.vma');
  writeFileSync(file,bytes);
  const misrouted = createReader(config,{...transport,fetcher:(url,opts)=>
    opts.body && JSON.parse(opts.body).method==='get_pool'
      ? Response.json({ok:true,result:{exit_code:0,stack:workerRole}})
      : transport.fetcher(url,opts)});
  await assert.rejects(prepare(bytes,'Cat',misrouted),{mintCode:'CONTROLLER_MISMATCH'});
  const drain = ['plan-drain',controller.address,'1','1'];
  await replay(admin,(await plan(drain)).transaction.messages);
  await assert.rejects(prepare(bytes,'Cat'),{mintCode:'MINT_PAUSED'});
  await assert.rejects(verifyGallery(source,rpc),/draining/);
  await replay(admin,(await plan(['plan-drain',controller.address,'2','0'])).transaction.messages);
  const quote = await prepare(bytes,'Cat');
  const tariff = async pricing=>[
    (await rpc.getMethod(Address.parse(pricing),'get_quote'))[5][1],
    (await rpc.getMethod(Address.parse(collection.address),'get_item_cells'))[0][1],
  ];
  const cli = await plan(['plan-mint',controller.address,'3',contracts.pricing.address,'1','0.2',...await tariff(contracts.pricing.address),'Cat',file]);
  assert.deepEqual(quote.message,cli.transaction.messages[0]);
  await replay(artist,[quote.message]);
  const result = await reader.confirmedMint(quote.id);
  assert.equal(result.handle,'Cat');
  assert.equal((await chain.getContract(Address.parse(result.address))).balance,quote.storage);
  const update = ['plan-policy',contracts.pricing.address,str(treasury),'0.2','0',
    '25','0.005','0.005','0.005','0.012','0.005','0.015','0.015'];
  await replay(admin,(await plan(update)).transaction.messages);
  const terms = await rpc.getMethod(Address.parse(contracts.pricing.address),'get_quote');
  assert.equal(BigInt(terms[4][1]),toNano('0.062'));
  const adjusted = await prepare(Buffer.from('564d4102e2','hex'),'Dog');
  assert.equal(adjusted.storage*4n,quote.storage);
  await assert.rejects(plan([...update.slice(0,-1),'1']),/exceeds/);
  assert.equal(result.ownerKey,artist.address.toRawString());
  assert.deepEqual(Buffer.from(result.bytes),bytes);
  assert.deepEqual(Buffer.from(await reader.previewBytes(quote.id)),bytes);
  await assert.rejects(prepare(bytes,'Dog'),/claim/);
  const second = Buffer.from('564d4102e2','hex');
  await assert.rejects(prepare(second,'cat'),/name/);
  const replacement = await plan(['plan-controller',collection.address,str(admin),contracts.validator.address,str(treasury),'0.3']);
  await replay(admin,replacement.transaction.messages);
  const next = replacement.contracts.controller.address;
  await replay(admin,(await plan(['plan-authorize',collection.address,next])).transaction.messages);
  const changed = await prepare(second,'Dog');
  assert.equal(changed.message.address,replacement.contracts.pricing.address);
  assert.equal(changed.price,toNano('0.3'));
  await assert.rejects(prepare(second,'Dog',createReader({...config,controllerCodeHash:'wrong'},transport)),/Unexpected/);
  await replay(artist,[changed.message]);
  assert.equal((await reader.confirmedMint(quote.id)).address,result.address);

  // Skipped rows with long coordinates straddle cell and leaf boundaries.
  // Vary only the start to compare native subtree sharing with high entropy.
  function drawing(irregular) {
    const bytes = [86,77,65,2,224];
    for (let i=1;i<canvasBudget.strokes;i++) {
      const x = irregular ? createHash('sha256').update(String(i)).digest().readUInt32LE() % (2**30) : 2**28;
      bytes.push(255,129,128,2); // extended position, skip 16,384 rows
      for (let n of [x,2**28]) {
        while (n>=128) { bytes.push(128+n%128); n = Math.floor(n/128); }
        bytes.push(n);
      }
    }
    return Buffer.from(bytes);
  }
  const wide = drawing(false);
  writeFileSync(file,wide);
  const large = await prepare(wide,'Wide');
  const args = ['plan-mint',next,'1',replacement.contracts.pricing.address,'1','0.3',...await tariff(replacement.contracts.pricing.address),'Wide',file];
  const single = await plan(args);
  writeFileSync(file,Buffer.from('564d410100000000','hex'));
  await assert.rejects(plan(args),/not VMA version 2/);
  assert.deepEqual(single.transaction.messages,[large.message]);
  const size = Cell.fromBase64(large.message.payload).toBoc({idx:true}).length;
  assert(size<=maxMintBoc);
  const before = await artist.getBalance();
  await replay(artist,[large.message]);
  assert.deepEqual(Buffer.from(await reader.previewBytes(large.id)),wide);
  const wideItem = await reader.confirmedMint(large.id);
  assert.equal(wideItem.handle,'Wide');
  const account = await chain.getContract(Address.parse(wideItem.address));
  assert.equal(account.balance,large.storage);
  assert(account.account.account.storageStats.used.cells < BigInt(Math.ceil(wide.length/127)));
  assert.equal(large.storage,account.account.account.storageStats.used.cells*BigInt(args[6]));
  t.diagnostic(`${wide.length} bytes, ${canvasBudget.strokes} strokes, ${size} BOC bytes: ${before-await artist.getBalance()-large.price} nanotons above mint fee`);

  // Irregular coordinates: even a smaller source can exceed the BOC budget.
  const rejected = drawing(true);
  assert(rejected.length < wide.length);
  writeFileSync(file,rejected);
  await assert.rejects(plan(args),{mintCode:'MESSAGE_TOO_LARGE'});
  await assert.rejects(prepare(rejected,'Scatter'),{mintCode:'MESSAGE_TOO_LARGE'});
});
