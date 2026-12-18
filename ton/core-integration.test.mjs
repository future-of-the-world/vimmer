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
  const transport = { wait:async()=>{}, fetcher:async (url,{body})=>{
    if (!body) return Response.json({ok:true,result:await rpc.getState(Address.parse(new URL(url).searchParams.get('address')))});
    const {address,method,stack} = JSON.parse(body);
    return Response.json({ok:true,result:{exit_code:0,stack:await rpc.getMethod(Address.parse(address),method,stack)}});
  }};
  const reader = createReader(config,transport);
  assert.equal(reader.prepareOffer,undefined);
  const bytes = Buffer.from('564d410100000000','hex');
  const file = join(dir,'test.vma');
  writeFileSync(file,bytes);
  const quote = await reader.prepareMint(bytes,'Cat');
  const cli = await plan(['plan-mint',controller.address,'1',contracts.pricing.address,'1','0.2','Cat',file]);
  assert.deepEqual(quote.message,cli.transaction.messages[0]);
  await replay(artist,[quote.message]);
  const result = await reader.confirmedMint(quote.id);
  assert.equal(result.handle,'Cat');
  assert.equal(result.ownerKey,artist.address.toRawString());
  assert.deepEqual(Buffer.from(result.bytes),bytes);
  assert.deepEqual(Buffer.from(await reader.previewBytes(quote.id)),bytes);
  await assert.rejects(reader.prepareMint(bytes,'Dog'),/claim/);
  const second = Buffer.from('564d410100000200','hex');
  await assert.rejects(reader.prepareMint(second,'cat'),/name/);
  const replacement = await plan(['plan-controller',collection.address,str(admin),contracts.validator.address,str(treasury),'0.3']);
  await replay(admin,replacement.transaction.messages);
  const next = replacement.contracts.controller.address;
  await replay(admin,(await plan(['plan-authorize',collection.address,next])).transaction.messages);
  const changed = await reader.prepareMint(second,'Dog');
  assert.equal(changed.message.address,replacement.contracts.pricing.address);
  assert.equal(changed.price,toNano('0.3'));
  await assert.rejects(createReader({...config,controllerCodeHash:'wrong'},transport).prepareMint(second,'Dog'),/Unexpected/);
  await replay(artist,[changed.message]);
  assert.equal((await reader.confirmedMint(quote.id)).address,result.address);

  // A coordinate straddles the leaf boundary; repeated subtrees fit in one message.
  const wide = Buffer.concat([bytes,Buffer.from([128,1,128,128,2,0,0]),
    ...Array(canvasBudget.strokes-2).fill(Buffer.from([128,128,2,128,128,2,0,0]))]);
  writeFileSync(file,wide);
  const large = await reader.prepareMint(wide,'Wide');
  const args = ['plan-mint',next,'1',replacement.contracts.pricing.address,'1','0.3','Wide',file];
  const single = await plan(args);
  assert.deepEqual(single.transaction.messages,[large.message]);
  const size = Cell.fromBase64(large.message.payload).toBoc({idx:true}).length;
  assert(size<=maxMintBoc);
  const before = await artist.getBalance();
  await replay(artist,[large.message]);
  assert.deepEqual(Buffer.from(await reader.previewBytes(large.id)),wide);
  assert.equal((await reader.confirmedMint(large.id)).handle,'Wide');
  t.diagnostic(`${wide.length} bytes, ${canvasBudget.strokes} dots, ${size} BOC bytes: ${before-await artist.getBalance()-large.price} nanotons above mint fee`);

  // Irregular coordinates: even a smaller source can exceed the BOC budget.
  const scattered = [86,77,65,1];
  let previous = 0;
  for (let i=0;i<canvasBudget.strokes;i++) {
    const y = i ? createHash('sha256').update(String(i)).digest().readUInt32LE() % (2**31) : 0;
    scattered.push(i ? 4 : 0);
    let delta = y<previous ? 2*(previous-y)-1 : 2*(y-previous);
    while (delta>=128) { scattered.push(128+delta%128); delta = Math.floor(delta/128); }
    scattered.push(delta,0,0);
    previous = y;
  }
  const rejected = Buffer.from(scattered);
  assert(rejected.length < wide.length);
  writeFileSync(file,rejected);
  await assert.rejects(plan(args),{mintCode:'MESSAGE_TOO_LARGE'});
  await assert.rejects(reader.prepareMint(rejected,'Scatter'),{mintCode:'MESSAGE_TOO_LARGE'});
});
