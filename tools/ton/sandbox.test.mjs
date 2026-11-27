import { prepareSandboxMint } from './client.mjs';
import test, { after, before } from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createRequire } from 'node:module';
import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { Blockchain, internal } from '@ton/sandbox';
import { beginCell, Cell, contractAddress, toNano } from '@ton/core';
import { runTolkCompiler } from '@ton/tolk-js';

const here = fileURLToPath(new URL('.', import.meta.url));
const root = join(here, '../..');
let engine, chain, alice, bob, collection, init, tmp;
const MINT = 0x4d494e54, RETRY = 0x52545259, ACK = 0x41434b21;
const art = bytes => beginCell().storeBuffer(Buffer.from(bytes)).endCell();
const fingerprint = bytes => BigInt('0x' + createHash('sha256').update(bytes).digest('hex'));
const body = (op, payload) => beginCell().storeUint(op, 32).storeRef(payload).endCell();
const accountTx = (txs, addr) => txs.find(tx => tx.inMessage?.info.dest?.equals(addr));
const status = async id => (await chain.runGetMethod(collection, 'claim_status', [{type:'int', value:id}])).stackReader.readNumber();
const send = (user, msg, value = '1.12') => user.send({to:collection, value:toNano(value), body:msg, bounce:true});
function exit(tx, expected) {
  assert.equal(tx.description.computePhase.type, 'vm');
  assert.equal(tx.description.computePhase.exitCode, expected);
  assert.equal(tx.description.aborted, expected !== 0);
}
async function code(name) {
  const r = await runTolkCompiler({entrypointFileName:`contracts/${name}.tolk`, fsReadCallback: f => readFileSync(join(here,f),'utf8')});
  assert.equal(r.status,'ok',r.message);
  return Cell.fromBase64(r.codeBoc64);
}
before(async () => {
  // Exercise the same wasm-bindgen compiler export as the web build, from source.
  tmp = mkdtempSync(join(tmpdir(),'vimmer-mint-wasm-'));
  const cargo = args => execFileSync('cargo', args, {cwd:root, encoding:'utf8'});
  const {target_directory} = JSON.parse(cargo(['metadata','--no-deps','--format-version','1']));
  cargo(['build','--locked','-p','vimmer-script','--lib','--profile','preview-release','--target','wasm32-unknown-unknown','--features','preview-wasm']);
  execFileSync('wasm-bindgen',[join(target_directory,'wasm32-unknown-unknown/preview-release/vimmer_script.wasm'),'--target','nodejs','--out-dir',tmp]);
  engine = createRequire(import.meta.url)(join(tmp,'vimmer_script.js'));
  init = {code: await code('collection'), data:beginCell().storeRef(await code('item')).storeDict(null).endCell()};
  collection = contractAddress(0,init);
  chain = await Blockchain.create();
  alice = await chain.treasury('alice'); bob = await chain.treasury('bob');
  const deployment = await alice.send({to:collection,value:toNano('0.2'),init});
  exit(accountTx(deployment.transactions,collection),0);
});
after(() => { if (tmp) rmSync(tmp,{recursive:true,force:true}); });

test('wallet submits only canonical bytes; reserve, deploy and authenticate item acknowledgment', async t => {
  const mint = prepareSandboxMint(engine, 'glkhjg');
  const square = mint.bytes, id = fingerprint(square);
  assert.deepEqual(engine.compile_vms('gjhklg'),square);
  const payload = art(square);
  assert.equal(await status(id),0);
  exit(accountTx((await send(alice,body(MINT,payload),'0.12')).transactions,collection),412);
  // Deliver the first mint transaction, but delay its outbound item deployment.
  const it = await chain.sendMessageIter(internal({from:alice.address,to:collection,value:toNano('1.12'),body:mint.body}), {allowParallel:true});
  const first = (await it.next()).value;
  exit(first,0);
  const refund = first.outMessages.values().find(m => m.info.dest.equals(alice.address));
  assert(refund.info.value.coins > 0n && refund.info.value.coins < toNano('0.12'));
  assert.equal(await status(id),1);
  const duplicateMint = await send(bob,body(MINT,art(engine.compile_vms('gjhklg'))));
  exit(accountTx(duplicateMint.transactions,collection),411);
  exit(accountTx((await send(bob,beginCell().storeUint(ACK,32).storeUint(id,256).endCell(),'0.05')).transactions,collection),413);
  exit(accountTx((await send(bob,body(RETRY,payload),'0.12')).transactions,collection),413);
  assert.equal(await status(id),1);
  // Simulate lost delivery. Owner retry is fee-only and creates the same item;
  // delivering the delayed original afterward cannot create a second item.
  const retried = await send(alice,body(RETRY,payload),'0.12');
  assert.equal(await status(id),2);
  const item = (await chain.runGetMethod(collection,'item_address',[{type:'int',value:id}])).stackReader.readAddress();
  exit(accountTx(retried.transactions,item),0);
  for await (const tx of it) exit(tx,0);
  const {stackReader:s} = await chain.runGetMethod(item,'get_nft_data');
  assert.equal(s.readNumber(),-1); assert.equal(s.readBigNumber(),id);
  assert(s.readAddress().equals(collection)); assert(s.readAddress().equals(alice.address));
  assert(s.readCell().equals(payload));
  exit(accountTx((await send(bob,body(MINT,payload))).transactions,collection),411);
  // Duplicate bottom edge appended with delta from the last start back to (0,0).
  const duplicate = art(Buffer.concat([square,Buffer.from([3,0,5])]));
  exit(accountTx((await send(bob,body(MINT,duplicate))).transactions,collection),410);
  const big = prepareSandboxMint(engine, 'llkkhhjj');
  exit(accountTx((await send(bob,big.body)).transactions,collection),0);
  assert.equal(await status(fingerprint(big.bytes)),2);
  const complex = prepareSandboxMint(engine, 'kl'.repeat(8));
  const receipt = await send(alice,complex.body);
  exit(accountTx(receipt.transactions,collection),0);
  assert.equal(await status(fingerprint(complex.bytes)),2);
  t.diagnostic(`16-stroke mint collection transaction: ${accountTx(receipt.transactions,collection).description.computePhase.gasUsed} gas`);
  t.diagnostic(`square mint collection transaction: ${first.description.computePhase.gasUsed} gas, ${first.totalFees.coins} nanograms in transaction fees (sandbox)`);
});

test('independent TVM check agrees with Rust normalize/reencode oracle', async t => {
  let maxGas = 0n;
  const check = async (bytes, expected) => {
    let valid = true;
    try { engine.validate_mint_vma(bytes,127,16); } catch { valid = false; }
    assert.equal(valid,expected);
    const get = chain.runGetMethod(collection,'scratch_id',[{type:'cell',cell:art(bytes)}]);
    if (valid) {
      const result = await get;
      assert.equal(result.stackReader.readBigNumber(),fingerprint(bytes));
      maxGas = result.gasUsed > maxGas ? result.gasUsed : maxGas;
    } else { await assert.rejects(get, e => e.exitCode === 410); }
  };
  for (const source of ["'glhg",'f(jl)','ag(kl)g',"l'lf(kl)f(hj)",'kl'.repeat(8)]) await check(engine.compile_vms(source),true);
  await check(engine.compile_vms('kl'.repeat(9)),false);
  const header = [0x56,0x4d,0x41,1];
  for (const tail of [[],[0,0],[0,0,128,0],[2,0,1],[1,0,1],[0,0,1,2,0,1],
    [0,0,0,0,0,1],[0,0,1,2,0,0],[2,0,0,1,0,0],
    [0,0,7,0,0,2,2,2,3], // overlapping diagonal separated by another record (also unsorted)
    [0,0,7,0,2,1,2,0,3], // sorted, nonadjacent overlapping diagonal
    [0,0,0xff,0xff,0xff,0xff,0xff,0x01]]) await check(Uint8Array.from([...header,...tail]),false);
  const square = art(engine.compile_vms('kljh'));
  const exotic = beginCell().storeUint(2,8).storeUint(0,256).endCell({exotic:true});
  for (const malformed of [exotic, beginCell().storeSlice(square.beginParse()).storeBit(0).endCell(),beginCell().storeSlice(square.beginParse()).storeRef(square).endCell()]) {
    exit(accountTx((await send(bob,body(MINT,malformed))).transactions,collection),410);
  }
  t.diagnostic(`highest validation getter cost in corpus (up to 16 strokes): ${maxGas} gas`);
});
