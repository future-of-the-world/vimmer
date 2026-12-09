import { prepareSandboxMint as prepareNamed, registerNameBody, activateNameBody, setPriceBody, nominateAdminBody, nominateTreasuryBody, acceptAdminBody, acceptTreasuryBody, packVma, mintAllowance, mintBudget, giftBody, collectionData, withdrawRevenueBody, registerPolicyBody, activatePolicyBody, reclaimBody, mintBody, retryBody } from './client.mjs';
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
import { Address, beginCell, Cell, contractAddress, Dictionary, toNano } from '@ton/core';
import { createReader } from './vimmers-reader.mjs';
import { runTolkCompiler } from '@ton/tolk-js';

const here = fileURLToPath(new URL('.', import.meta.url));
const root = join(here, '..');
let engine, chain, alice, bob, collection, init, validator, vInit, nameInit, nameValidator, tmp;
let serial = 0;
const quote = (version=1) => ({version,nameVersion:1,price:toNano('1'),handle:`drawing_${++serial}`});
function prepareSandboxMint(e,source,width=127,version=1) {
  const q = quote(version); return {...prepareNamed(e,source,q,width),handle:q.handle};
}
const MINT = 0x4d494e54, RETRY = 0x52545259, ACK = 0x41434b21;
const art = bytes => beginCell().storeBuffer(Buffer.from(bytes)).endCell();
const fingerprint = bytes => BigInt('0x' + createHash('sha256').update(bytes).digest('hex'));
const body = (op,payload) => {
  if (op === MINT) return mintBody(payload,quote());
  const s = payload.beginParse(); // these retry fixtures fit one cell
  return retryBody(fingerprint(s.loadBuffer(s.remainingBits/8)),payload);
};
function rejected(receipt, code) {
  assert(receipt.transactions.some(tx => {
    const s = tx.inMessage?.body?.beginParse();
    return s && s.remainingBits >= 64 && s.loadUint(32) === 0x52454a21 && s.loadUint(32) === code;
  }), 'missing rejection '+code);
}
async function waitForIssue(iter) {
  for (;;) {
    const {done,value} = await iter.next();
    assert(!done);
    exit(value,0);
    if (value.outMessages.values().some(m => m.init)) return value;
  }
}
async function deployValidator(wallet) {
  await wallet.send({to:nameValidator,value:toNano('0.15'),init:nameInit});
  await wallet.send({to:validator,value:toNano('0.15'),init:vInit});
}
const accountTx = (txs, addr) => txs.find(tx => tx.inMessage?.info.dest?.equals(addr));
const status = async id => (await chain.runGetMethod(collection, 'claim_status', [{type:'int', value:id}])).stackReader.readNumber();
const send = (user, msg, value = '1.12') => user.send({to:collection, value:toNano(value), body:msg, bounce:true});
function exit(tx, expected) {
  assert.equal(tx.description.computePhase.type, 'vm');
  assert.equal(tx.description.computePhase.exitCode, expected);
  assert.equal(tx.description.aborted, expected !== 0);
}
async function code(name) {
  const r = await runTolkCompiler({entrypointFileName:`contracts/nft/${name}.tolk`, fsReadCallback: f => readFileSync(join(here,f),'utf8')});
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
  chain = await Blockchain.create();
  alice = await chain.treasury('alice'); bob = await chain.treasury('bob');
  vInit = {code:await code('validator-v1'),data:beginCell().storeUint(1,32).endCell()};
  nameInit = {...vInit,code:await code('name-validator-v1')}; nameValidator = contractAddress(0,nameInit);
  validator = contractAddress(0,vInit);
  await deployValidator(alice);
  init = {code: await code('collection'), data:collectionData(await code('item'), alice.address,bob.address,validator,nameValidator)};
  collection = contractAddress(0,init);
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
  const first = await waitForIssue(it);
  exit(first,0);
  const refund = first.outMessages.values().find(m => m.info.dest.equals(alice.address));
  assert(refund.info.value.coins > 0n && refund.info.value.coins < toNano('0.12'));
  assert.equal(await status(id),1);
  const duplicateMint = await send(bob,body(MINT,art(engine.compile_vms('gjhklg'))));
  rejected(duplicateMint,411);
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
  rejected(await send(bob,body(MINT,payload)),411);
  // Duplicate bottom edge appended with delta from the last start back to (0,0).
  const duplicate = art(Buffer.concat([square,Buffer.from([3,0,5])]));
  rejected(await send(bob,body(MINT,duplicate)),410);
  const nextClaim = async cursor => (await chain.runGetMethod(collection,'next_claim_id',[
    {type:'int',value:cursor}
  ])).stackReader.readBigNumber();
  const big = prepareSandboxMint(engine, 'llkkhhjj');
  exit(accountTx((await send(bob,big.body)).transactions,collection),0);
  assert.equal(await status(fingerprint(big.bytes)),2);
  const complex = prepareSandboxMint(engine, 'kl'.repeat(8));
  const receipt = await send(alice,complex.body);
  exit(accountTx(receipt.transactions,collection),0);
  assert.equal(await status(fingerprint(complex.bytes)),2);
  const ids = [id,fingerprint(big.bytes),fingerprint(complex.bytes)].sort((a,b) => a < b ? -1 : 1);
  let cursor = -1n;
  for (const expected of ids) {
    cursor = await nextClaim(cursor);
    assert.equal(cursor,expected);
  }
  assert.equal(await nextClaim(cursor),-1n);
  t.diagnostic(`16-stroke mint collection transaction: ${accountTx(receipt.transactions,collection).description.computePhase.gasUsed} gas`);
  t.diagnostic(`square mint collection transaction: ${first.description.computePhase.gasUsed} gas, ${first.totalFees.coins} nanograms in transaction fees (sandbox)`);
});

test('treasury withdraws only confirmed revenue while preserving pending prices and reserves', async () => {
  const net = await Blockchain.create();
  net.now = 1800000000;
  const treasury = await net.treasury('alice'), minter = await net.treasury('payer');
  await deployValidator(minter);
  await minter.send({to:collection,value:toNano('0.08'),init}); // deliberately below the reserve
  const economics = async () => {
    const s = (await net.runGetMethod(collection,'get_economics')).stackReader;
    assert.equal(s.readBigNumber(),toNano('1'));
    assert(s.readAddress().equals(treasury.address));
    return s.readBigNumber();
  };
  const balance = async () => (await net.getContract(collection)).balance;
  const withdraw = async (wallet,amount) => accountTx((await wallet.send({to:collection,
    bounce:true,value:toNano('0.05'),body:withdrawRevenueBody(toNano(amount))})).transactions,collection);
  assert.equal(await economics(),0n);
  const first = prepareSandboxMint(engine,'glkhjg');
  const delayed = await net.sendMessageIter(internal({from:minter.address,to:collection,
    value:toNano('1.12'),body:first.body}), {allowParallel:true});
  await waitForIssue(delayed);
  assert.equal(await economics(),0n);
  exit(await withdraw(treasury,'1'),412);
  const other = prepareSandboxMint(engine,'llkkhhjj');
  await minter.send({to:collection,value:toNano('1.12'),body:other.body});
  assert.equal(await economics(),toNano('1'));
  exit(await withdraw(treasury,'1'),412); // the request itself cannot cover the rent floor
  await minter.send({to:collection,value:toNano('0.2')}); // top-up, not revenue
  exit(await withdraw(minter,'1'),413);
  exit(await withdraw(treasury,'1.01'),412);
  exit(await withdraw(treasury,'0'),412);
  assert.equal(await economics(),toNano('1'));
  for (const [amount,remaining] of [['0.25','0.75'],['0.75','0']]) {
    const before = await balance();
    const payout = await withdraw(treasury,amount);
    exit(payout,0);
    const [principal,change] = payout.outMessages.values();
    assert(principal.info.dest.equals(treasury.address)); assert.equal(principal.info.value.coins,toNano(amount));
    assert(change.info.dest.equals(treasury.address)); assert(change.info.value.coins > 0n);
    assert.equal(await balance(),before - toNano(amount));
    assert.equal(await economics(),toNano(remaining));
  }
  // Retry confirms the pending item; delivering its delayed original ack cannot earn a second price.
  await minter.send({to:collection,value:toNano('0.12'),body:body(RETRY,packVma(first.bytes))});
  assert.equal(await economics(),toNano('1'));
  for await (const tx of delayed) exit(tx,0);
  assert.equal(await economics(),toNano('1'));
  exit(await withdraw(treasury,'1'),0);
  assert.equal(await economics(),0n);
  assert(await balance() >= toNano('0.1'));
});

test('policy rotation, bounced checks and late verdicts settle only their own requests', async () => {
  const net = await Blockchain.create(); net.now = 1800000000;
  const treasury = await net.treasury('alice'), admin = await net.treasury('bob'), payer = await net.treasury('policy-payer');
  await deployValidator(payer);
  await payer.send({to:collection,value:toNano('0.25'),init});
  const v2 = {...vInit,data:beginCell().storeUint(2,32).endCell()}, b = contractAddress(0,v2);
  await payer.send({to:b,value:toNano('0.15'),init:v2});
  const post = async (who,body,value='0.04') => who.send({to:collection,value:toNano(value),bounce:true,body});
  const get = async (name,id) => (await net.runGetMethod(collection,name,id === undefined ? [] : [{type:'int',value:BigInt(id)}])).stackReader;
  const revenue = async () => { const s = await get('get_economics'); s.skip(2); return s.readBigNumber(); };
  const balance = async () => (await net.getContract(collection)).balance;
  const delayed = async (source,version) => {
    const m = prepareSandboxMint(engine,source,127,version);
    const it = await net.sendMessageIter(internal({from:payer.address,to:collection,value:toNano('1.5'),body:m.body}),{allowParallel:true});
    const first = (await it.next()).value; exit(first,0);
    const check = first.outMessages.values()[0].body.beginParse();
    assert.equal(check.loadUint(32),0x4e43484b);
    return {it,id:fingerprint(m.bytes),seq:check.loadUintBig(64)};
  };
  const a = await delayed('glkhjg',1);
  exit(accountTx((await post(treasury,registerPolicyBody(2,b))).transactions,collection),413);
  exit(accountTx((await post(admin,registerPolicyBody(2,b))).transactions,collection),0);
  exit(accountTx((await post(admin,registerPolicyBody(2,validator))).transactions,collection),411);
  exit(accountTx((await post(admin,activatePolicyBody(2))).transactions,collection),0);
  const job = await get('validation_request',a.seq);
  assert(job.readAddress().equals(payer.address)); assert(job.readAddress().equals(validator));
  assert.equal(job.readNumber(),1); assert.equal(job.readBigNumber(),toNano('1'));
  const fake = beginCell().storeUint(0x444f4e45,32).storeUint(a.seq,64).storeAddress(payer.address).storeUint(a.id,256).storeUint(0,32).endCell();
  exit(accountTx((await post(admin,fake)).transactions,collection),413);
  exit(accountTx((await post(payer,prepareSandboxMint(engine,'llkkhhjj').body,'1.5')).transactions,collection),416);
  const next = prepareSandboxMint(engine,'llkkhhjj',127,2);
  const second = await post(payer,next.body,'1.5'); exit(accountTx(second.transactions,b),0);
  for await (const tx of a.it) exit(tx,0);
  assert.equal(await revenue(),toNano('2'));
  const item = (await get('item_address',a.id)).readAddress();
  exit(accountTx((await payer.send({to:item,value:toNano('0.05'),body:giftBody(admin.address,payer.address)})).transactions,item),0);
  const owner = (await net.runGetMethod(item,'get_nft_data')).stackReader; owner.skip(3); assert(owner.readAddress().equals(admin.address));
  const expired = await delayed('kl'.repeat(20),2);
  exit(accountTx((await post(payer,reclaimBody(expired.seq))).transactions,collection),417);
  net.now += 3601;
  exit(accountTx((await post(admin,reclaimBody(expired.seq))).transactions,collection),413);
  const reclaimed = await post(payer,reclaimBody(expired.seq)); rejected(reclaimed,417);
  const payout = accountTx(reclaimed.transactions,collection).outMessages.values()[0];
  assert(payout.info.dest.equals(payer.address) && payout.info.value.coins >= toNano('1'));
  const afterRefund = await balance();
  let lateChange = 0n;
  for await (const tx of expired.it) {
    exit(tx,0);
    if (tx.inMessage?.info.src?.equals(collection) && tx.inMessage.info.dest.equals(payer.address)) lateChange += tx.inMessage.info.value.coins;
  }
  assert(lateChange > 0n && lateChange < toNano('0.5'));
  assert.equal(await balance(),afterRefund); assert.equal(await revenue(),toNano('2'));
  assert.equal((await get('claim_status',expired.id)).readNumber(),0);
  const missing = contractAddress(0,{...vInit,data:beginCell().storeUint(3,32).endCell()});
  await post(admin,registerPolicyBody(3,missing)); await post(admin,activatePolicyBody(3));
  const bounced = await post(payer,prepareSandboxMint(engine,'glkhjg',127,3).body,'1.5');
  rejected(bounced,415); assert.equal(await revenue(),toNano('2'));
  await post(admin,activatePolicyBody(0));
  const policy = await get('get_policy'); assert(policy.readAddress().equals(admin.address)); assert.equal(policy.readNumber(),0);
});

test('named mint: immutable quotes, validator rotation, competing handles and independent wallet handoffs', async () => {
  const net = await Blockchain.create(); net.now = 1800000000;
  const admin = await net.treasury('bob'), treasury = await net.treasury('alice');
  const payer = await net.treasury('named-minter'), other = await net.treasury('named-other');
  await deployValidator(payer);
  await payer.send({to:collection,value:toNano('0.25'),init});
  const post = (wallet,body,value='0.05') => wallet.send({to:collection,value:toNano(value),bounce:true,body});
  const check = async (wallet,msg,result,value) => exit(accountTx((await post(wallet,msg,value)).transactions,collection),result);
  const get = async (name,args=[]) => (await net.runGetMethod(collection,name,args)).stackReader;
  const economics = async () => {
    const s = await get('get_economics'); return [s.readBigNumber(),s.readAddress().toString(),s.readBigNumber()];
  };
  const square = packVma(engine.compile_vms('glkhjg')), squareId = fingerprint(engine.compile_vms('glkhjg'));
  const second = packVma(engine.compile_vms('llkkhhjj'));
  const mint = (art,handle,price='1',nameVersion=1) => mintBody(art,{version:1,nameVersion,handle,price:toNano(price)});
  const delay = async (wallet,body) => {
    const it = await net.sendMessageIter(internal({from:wallet.address,to:collection,value:toNano('3'),body}),{allowParallel:true});
    const tx = (await it.next()).value; exit(tx,0);
    const check = tx.outMessages.values()[0].body.beginParse(); assert.equal(check.loadUint(32),0x4e43484b);
    return {it,seq:check.loadUintBig(64)};
  };
  for (const handle of ['abcd','2square','hy-phen','x'.repeat(33)]) rejected(await post(payer,mint(square,handle),'1.5'),418);
  await check(payer,beginCell().storeUint(0x4d494e54,32).storeUint(1,32).storeRef(square).endCell(),414,'1.5');
  const {it:winner} = await delay(payer,mint(square,'Square'));
  const {it:loser} = await delay(other,mint(second,'SQUARE'));
  const {it:third,seq} = await delay(payer,mint(second,'unused'));
  const forgedName = beginCell().storeUint(0x4e444f4e,32).storeUint(seq,64).storeAddress(payer.address).storeUint(0,32).endCell();
  await check(other,forgedName,413);
  await check(treasury,setPriceBody(toNano('2')),413);
  await check(admin,setPriceBody(toNano('2')),0);
  await check(payer,mint(square,'third'),416,'3'); // stale price, even with sufficient attachment
  const nInit = {...nameInit,data:beginCell().storeUint(2,32).endCell()}, n2 = contractAddress(0,nInit);
  await payer.send({to:n2,value:toNano('0.15'),init:nInit});
  await check(treasury,registerNameBody(2,n2),413);
  await check(admin,registerNameBody(2,n2),0);
  await check(admin,registerNameBody(2,nameValidator),411);
  await check(admin,activateNameBody(2),0);
  await check(payer,mint(square,'third','2'),416,'3'); // stale name policy
  for await (const tx of winner) exit(tx,0);
  const collision = []; for await (const tx of loser) collision.push(tx);
  rejected({transactions:collision},411);
  const refund = collision.find(tx=>tx.inMessage?.info.src?.equals(collection) && tx.inMessage.info.dest.equals(other.address));
  assert(refund.inMessage.info.value.coins > toNano('1'));
  assert.deepEqual(await economics(),[toNano('2'),treasury.address.toString(),toNano('1')]);
  const name = {type:'cell',cell:beginCell().storeStringTail('sQuAre').endCell()};
  assert.equal((await get('resolve_handle',[name])).readBigNumber(),squareId);
  await check(other,mint(second,'Square','2',2),411,'3');
  rejected(await post(other,mint(square,'another','2',2),'3'),411); // different name cannot duplicate the art
  const valid = await post(other,mint(second,'Second_2','2',2),'3'); exit(accountTx(valid.transactions,n2),0);
  assert.deepEqual(await economics(),[toNano('2'),treasury.address.toString(),toNano('3')]);
  net.now += 3601;
  const expired = accountTx((await post(payer,reclaimBody(seq))).transactions,collection);
  const returned = expired.outMessages.values()[0].info.value.coins;
  assert(returned >= toNano('1') && returned < toNano('1.05')); // old quote, not the new 2 TON price
  for await (const tx of third) exit(tx,0);
  const unused = {type:'cell',cell:beginCell().storeStringTail('unused').endCell()};
  assert.equal((await get('resolve_handle',[unused])).readBigNumber(),-1n);
  await check(admin,nominateTreasuryBody(other.address),413);
  await check(treasury,nominateAdminBody(payer.address),413);
  await check(admin,nominateAdminBody(payer.address),0);
  await check(other,acceptAdminBody(),413);
  await check(payer,setPriceBody(0n),413); // nomination alone grants nothing
  await check(payer,acceptAdminBody(),0);
  await check(admin,setPriceBody(0n),413);
  await check(payer,setPriceBody(0n),0);
  await check(treasury,nominateTreasuryBody(other.address),0);
  await check(admin,acceptTreasuryBody(),413);
  await check(other,withdrawRevenueBody(toNano('1')),413);
  await check(other,acceptTreasuryBody(),0);
  await check(treasury,withdrawRevenueBody(toNano('1')),413);
  await check(other,withdrawRevenueBody(toNano('3')),0);
  assert.deepEqual(await economics(),[0n,other.address.toString(),0n]);
});

test('gift changes the owner, not the scratch ID, item address, artwork or collection claim', async () => {
  const net = await Blockchain.create();
  net.now = 1800000000;
  const a = await net.treasury('gift-alice'), b = await net.treasury('gift-bob');
  await deployValidator(a);
  await a.send({to:collection, value:toNano('0.2'), init});
  const mint = prepareSandboxMint(engine,'glkhjg');
  const args = [{type:'int',value:fingerprint(mint.bytes)}];
  const receipt = await a.send({to:collection,value:toNano('1.12'),body:mint.body});
  exit(accountTx(receipt.transactions,collection),0);
  const lookup = async () => (await net.runGetMethod(collection,'item_address',args)).stackReader.readAddress();
  const item = await lookup();
  async function verify(owner) {
    assert((await lookup()).equals(item));
    const {stackReader:s} = await net.runGetMethod(item,'get_nft_data');
    assert.equal(s.readNumber(),-1); assert.equal(s.readBigNumber(),args[0].value);
    assert(s.readAddress().equals(collection)); assert(s.readAddress().equals(owner));
    assert(s.readCell().equals(packVma(mint.bytes)));
  }
  const sendItem = (user,msg) => user.send({to:item,value:toNano('0.05'),bounce:true,body:msg});
  const gift = giftBody(b.address,a.address,7n);
  await verify(a.address);
  exit(accountTx((await sendItem(b,gift)).transactions,item),413);
  const given = accountTx((await sendItem(a,gift)).transactions,item);
  exit(given,0);
  const changes = given.outMessages.values();
  assert.equal(changes.length,1); // no sale fee and no unsolicited notification
  assert(changes[0].info.dest.equals(a.address));
  assert(changes[0].info.value.coins > 0n);
  const excess = changes[0].body.beginParse();
  assert.equal(excess.loadUint(32),0xd53276db); assert.equal(excess.loadUintBig(64),7n);
  await verify(b.address);
  exit(accountTx((await sendItem(a,gift)).transactions,item),413);
  for (const wallet of [a,b]) {
    const duplicate = await wallet.send({to:collection,value:toNano('1.12'),body:prepareSandboxMint(engine,'gjhklg').body});
    rejected(duplicate,411);
  }
  // Bob can send it back, with a referenced payload and a funded notification.
  const memo = beginCell().storeUint(1234,16).endCell();
  const notifiedGift = amount => beginCell().storeUint(0x5fcc3d14,32).storeUint(8,64)
    .storeAddress(a.address).storeAddress(b.address).storeMaybeRef(null)
    .storeCoins(toNano(amount)).storeBit(1).storeRef(memo).endCell();
  exit(accountTx((await sendItem(b,notifiedGift('0.06'))).transactions,item),412);
  await verify(b.address);
  const back = accountTx((await sendItem(b,notifiedGift('0.01'))).transactions,item);
  exit(back,0);
  const notice = back.outMessages.values().find(msg => msg.info.dest.equals(a.address));
  assert.equal(notice.info.value.coins,toNano('0.01'));
  const s = notice.body.beginParse();
  assert.equal(s.loadUint(32),0x05138d91); assert.equal(s.loadUintBig(64),8n);
  assert(s.loadAddress().equals(b.address)); assert(s.loadBit()); assert(s.loadRef().equals(memo));
  await verify(a.address);
});

test('outside client verifies membership, reads TEP-64, requests static data and transfers', async () => {
  const net = await Blockchain.create();
  const owner = await net.treasury('outside-owner'), viewer = await net.treasury('outside-viewer');
  await deployValidator(owner);
  await owner.send({to:collection,value:toNano('0.2'),init});
  const mint = prepareSandboxMint(engine,'glkhjg');
  const receipt = await owner.send({to:collection,value:toNano('1.12'),body:mint.body});
  // Fixture hands the client only the deployed item's address, not a private lookup API.
  const item = receipt.transactions.find(tx => tx.inMessage?.init?.code?.equals(init.data.beginParse().loadRef())).inMessage.info.dest;
  const get = async (addr,name,args = []) => (await net.runGetMethod(addr,name,args)).stackReader;
  const data = await get(item,'get_nft_data');
  assert.equal(data.readNumber(),-1);
  const index = data.readBigNumber(), parent = data.readAddress();
  assert(data.readAddress().equals(owner.address));
  const content = data.readCell(), arg = {type:'int',value:index};
  assert((await get(parent,'get_nft_address_by_index',[arg])).readAddress().equals(item));
  const metadata = cell => {
    const s = cell.beginParse();
    assert.equal(s.loadUint(8),0); // TEP-64 on-chain HashmapE, with SnakeData values
    const fields = s.loadDict(Dictionary.Keys.BigUint(256),Dictionary.Values.Cell());
    return key => {
      const value = fields.get(fingerprint(Buffer.from(key))).beginParse();
      assert.equal(value.loadUint(8),0);
      return value;
    };
  };
  const info = await get(parent,'get_collection_data');
  assert.equal(info.readNumber(),-1); // non-sequential hash indices
  assert.equal(metadata(info.readCell())('name').loadStringTail(),'Vimmer');
  assert.equal(info.readAddressOpt(),null);
  const fields = metadata((await get(parent,'get_nft_content',[arg,{type:'cell',cell:content}])).readCell());
  assert.equal(fields('name').loadStringTail(),mint.handle);
  assert.equal(fields('description').loadStringTail().includes('VimmerAssembly'),true);
  assert(fields('vma').loadRef().equals(packVma(mint.bytes)));
  const query = 0xfedcba9876543210n;
  const probe = await viewer.send({to:item,value:toNano('0.05'),body:beginCell().storeUint(0x2fcb26a2,32).storeUint(query,64).endCell()});
  const reply = accountTx(probe.transactions,item).outMessages.values()[0];
  assert(reply.info.dest.equals(viewer.address)); assert(reply.info.value.coins > 0n);
  const report = reply.body.beginParse();
  assert.equal(report.loadUint(32),0x8b771735); assert.equal(report.loadUintBig(64),query);
  assert.equal(report.loadUintBig(256),index); assert(report.loadAddress().equals(parent)); report.endParse();
  const transfer = await owner.send({to:item,value:toNano('0.05'),body:giftBody(viewer.address,owner.address)});
  exit(accountTx(transfer.transactions,item),0);
  const after = await get(item,'get_nft_data');
  assert.equal(after.readNumber(),-1); assert.equal(after.readBigNumber(),index);
  assert(after.readAddress().equals(parent)); assert(after.readAddress().equals(viewer.address));
  assert(after.readCell().equals(content));

  // Feed real sandbox getter results through the gallery's TON Center wire adapter.
  const reader = createReader({ vimmersAddress: parent.toRawString(), network: 'testnet', rpc: 'https://rpc.invalid' }, {
    now: () => 0, wait: async () => {},
    fetcher: async (_url, request) => {
      const { address, method, stack } = JSON.parse(request.body);
      const args = stack.map(([type, value]) => type === 'num' ? { type: 'int', value: BigInt(value) }
        : { type: 'cell', cell: Cell.fromBase64(value) });
      const { stack: result } = await net.runGetMethod(Address.parse(address), method, args);
      return Response.json({ ok: true, result: { exit_code: 0, stack: result.map(entry => {
        if (entry.type === 'int') {
          return ['num', entry.value < 0n ? `-0x${(-entry.value).toString(16)}` : `0x${entry.value.toString(16)}`];
        }
        return [entry.type, { bytes: entry.cell.toBoc().toString('base64') }];
      }) } });
    },
  });
  const page = await reader.page();
  assert.equal(page.done, true);
  assert.equal(page.pending, 0);
  assert.deepEqual(page.items, [{
    id: index.toString(16).padStart(64, '0'), handle: mint.handle,
    address: item.toString({ testOnly: true, bounceable: false }),
    owner: viewer.address.toString({ testOnly: true, bounceable: false }),
    ownerKey: viewer.address.toRawString(), bytes: mint.bytes,
  }]);

  const next = Uint8Array.from([0x56,0x4d,0x41,1,0,0,0]); // canonical dot
  await assert.rejects(reader.prepareMint(mint.bytes, 'other'), /already has an on-chain claim/);
  await assert.rejects(reader.prepareMint(next, mint.handle.toUpperCase()), /name is already claimed/);
  const { id, message } = await reader.prepareMint(next, 'Next_Drawing');
  assert.equal(await reader.confirmedMint(id), null);
  const destination = Address.parseFriendly(message.address);
  assert(destination.isBounceable && destination.isTestOnly && destination.address.equals(parent));
  assert.equal(BigInt(message.amount), toNano('1') + mintAllowance(next.length));
  const paid = await viewer.send({
    to: destination.address, value: BigInt(message.amount), body: Cell.fromBase64(message.payload),
  });
  assert(paid.transactions.every(tx => !tx.description.aborted));
  const confirmed = await reader.confirmedMint(id);
  assert(confirmed, 'the browser-formatted message confirmed a claim');
  assert.equal(confirmed.ownerKey, viewer.address.toRawString());
  assert.equal(confirmed.handle.toLowerCase(), 'next_drawing');
  assert.deepEqual(confirmed.bytes, next);
});

// Identical record positions and varint widths in all three fixtures. Only the
// opcode changes: 0 = isolated dot; 1 = horizontal line one half-cell long.
function boundaryScratch(kind, wideYs = 1) {
  const op = index => Number(kind === 'lines' || (kind === 'mixed' && index % 2 === 0));
  const bytes = [0x56,0x4d,0x41,1,0,0,op(0)];
  for (let i = 0; i < 1023; i++) {
    bytes.push(128,128,128,2);
    bytes.push(...(i < wideYs ? [128,128,128,2] : [128,128,1]), op(i+1));
  }
  return Uint8Array.from(bytes);
}

test('full-mint cost ledger including the 1024-stroke and 8192-byte boundaries', async t => {
  // Isolate from the retry/race scenarios; measure a normal complete wallet mint.
  const net = await Blockchain.create();
  net.now = 1800000000; // isolate mint costs from rent accrued between test cases
  const payer = await net.treasury('cost');
  await deployValidator(payer);
  await payer.send({to:collection,value:toNano('0.2'),init});
  const initial = net.snapshot();
  const balance = async a => (await net.getContract(a)).balance;
  const gram = n => (Number(n) / 1e9).toFixed(9);
  for (const [name,source] of [
    ['square','glkhjg'], ['16-stroke','kl'.repeat(8)],
    ['Vimmy',readFileSync(join(root,'assets/vimmy.vms'),'utf8')],
    ['1024-stroke staircase','kl'.repeat(512)],
    ...['dots','lines','mixed'].map(kind => [`controlled/${kind}`,boundaryScratch(kind)])
  ]) {
    await net.loadFrom(initial);
    // Pack the boundary fixture into exactly 66 cells to exercise all three limits together.
    const width = typeof source === 'string' ? 127 : 125;
    const mint = typeof source === 'string' ? prepareSandboxMint(engine,source) : {bytes:source, body:body(MINT,packVma(source,width))};
    if (name.startsWith('controlled/')) {
      assert.equal(mint.bytes.length,8192);
      assert.equal(Math.ceil(mint.bytes.length / width),66);
      assert.throws(() => engine.validate_mint_vma(mint.bytes,8192,1023));
    }
    engine.validate_mint_vma(mint.bytes,mintBudget.bytes,mintBudget.strokes);
    const id = fingerprint(mint.bytes);
    const before = await balance(payer.address), oldRegistry = await balance(collection);
    const attached = toNano('1') + mintAllowance(mint.bytes.length);
    const receipt = await payer.send({to:collection,value:attached,body:mint.body});
    let refunds = 0n, validationGas = 0n;
    for (const tx of receipt.transactions) {
      exit(tx,0);
      const info = tx.inMessage?.info;
      if (info?.type === 'internal' && info.src.equals(collection) && info.dest.equals(payer.address)) refunds += info.value.coins;
      if (info?.type === 'internal' && info.dest.equals(validator)) validationGas += tx.description.computePhase.gasUsed;
    }
    const args = [{type:'int',value:id}];
    assert.equal((await net.runGetMethod(collection,'claim_status',args)).stackReader.readNumber(),2,`mint did not confirm: ${name} (${mint.bytes.length} bytes)`);
    const item = (await net.runGetMethod(collection,'item_address',args)).stackReader.readAddress();
    const {stackReader:s} = await net.runGetMethod(item,'get_nft_data');
    assert.equal(s.readNumber(),-1); assert.equal(s.readBigNumber(),id); assert(s.readAddress().equals(collection)); assert(s.readAddress().equals(payer.address));
    assert(s.readCell().equals(packVma(mint.bytes,width)));
    const debit = before - await balance(payer.address), retained = await balance(collection) - oldRegistry;
    const storage = await balance(item), fees = debit - retained - storage;
    assert.equal(retained,toNano('1'));
    assert(refunds > 0n && fees > 0n && storage > 0n);
    t.diagnostic(`${name}: ${mint.bytes.length} bytes; ${receipt.transactions.length} transactions; ${validationGas} validator gas; Gram: wallet debit ${gram(debit)}, fees ${gram(fees)}, collection ${gram(retained)}, item balance ${gram(storage)}, refunds ${gram(refunds)}`);
    if (name === 'Vimmy') {
      const alt = prepareSandboxMint(engine,source,71);
      assert(!alt.body.equals(mint.body));
      const duplicate = await payer.send({to:collection,value:attached,body:alt.body});
      rejected(duplicate,411);
    }
  }
});

test('byte and cell limits apply independently to raw mint messages', async () => {
  const bytes = boundaryScratch('dots'), over = boundaryScratch('dots',2);
  assert.equal(bytes.length,8192); assert.equal(over.length,8193);
  assert.throws(() => packVma(over));
  assert.throws(() => packVma(bytes,124)); // 67 cells
  for (const [data,width] of [[over,127],[bytes,124]]) {
    let cell;
    for (let i = Math.floor((data.length-1)/width)*width; i >= 0; i -= width) {
      const chunk = beginCell().storeBuffer(Buffer.from(data.subarray(i,i+width)));
      if (cell) chunk.storeRef(cell);
      cell = chunk.endCell();
    }
    rejected(await send(bob,body(MINT,cell)),410);
  }
});

test('forged continuation, invalid late record, and underfunded continuation cannot mint', async () => {
  exit(accountTx((await bob.send({to:validator,value:toNano('0.1'),body:beginCell().storeUint(0x434f4e54,32).endCell()})).transactions,validator),413);
  const mint = prepareSandboxMint(engine,'kl'.repeat(110));
  for (const [bytes,value,code] of [[Uint8Array.from([...mint.bytes,0xff]),'1.5',410],[mint.bytes,'1.12',412]]) {
    const receipt = await send(bob,body(MINT,packVma(bytes)),value);
    const refund = receipt.transactions.find(tx => tx.inMessage?.info.src?.equals(collection) && tx.inMessage?.info.dest?.equals(bob.address));
    const msg = refund.inMessage.body.beginParse();
    assert.equal(msg.loadUint(32),0x52454a21); assert.equal(msg.loadUint(32),code);
    assert(refund.inMessage.info.value.coins > toNano('1'));
    assert.equal(await status(fingerprint(bytes)),0);
  }
});

test('seeded differential fuzz: WASM reference vs TVM, including fragmented varints', async t => {
  const seed = 0x564d4101;
  let state = seed, accepted = 0, rejected = 0;
  function random(n) {
    state ^= state << 13; state ^= state >>> 17; state ^= state << 5;
    return (state >>> 0) % n;
  }
  async function compare(bytes, width, label) {
    let ok = true;
    try { engine.validate_mint_vma(bytes, mintBudget.bytes, mintBudget.strokes); } catch { ok = false; }
    const payload = packVma(bytes,width);
    let actual;
    try {
      const r = await chain.runGetMethod(validator,'scratch_id',[{type:'cell',cell:payload}],{gasLimit:10000000n});
      actual = r.stackReader.readBigNumber();
    } catch (e) { if (e.exitCode !== 410) throw e; actual = null; }
    assert.equal(actual,ok ? fingerprint(bytes) : null, `seed=${seed} case=${label} width=${width} bytes=${Buffer.from(bytes).toString('hex')}`);
    if (ok) accepted++; else rejected++;
  }
  const ops = ['h','j','k','l','f(kl)','(jl)','(hj)','(kh)',"'gfljg",'agkljhg','ddddddddddddddl'];
  for (let i = 0; i < 128; i++) {
    const source = Array.from({length:4+random(48)}, () => ops[random(ops.length)]).join('');
    const bytes = engine.compile_vms(source);
    function width(n) { const min = Math.ceil(n/mintBudget.cells); return min+random(128-min); }
    await compare(bytes,width(bytes.length),`${i}/original`);
    let mut = Array.from(bytes);
    const at = 4+random(mut.length-4);
    switch (i%6) {
      case 0: mut.splice(at,0,128,0); break;
      case 1: mut[at] ^= 1 << random(8); break;
      case 2: mut = mut.slice(0,at); break;
      case 3: mut.push(0,0,0); break;
      case 4: mut.splice(at,1); break;
      case 5: mut.push(...mut.slice(4)); break;
    }
    await compare(Uint8Array.from(mut),width(mut.length),`${i}/mutation`);
  }
  const limit = engine.compile_vms('kl'.repeat(512));
  await compare(limit,64,'1024 records');
  await compare(engine.compile_vms('kl'.repeat(512)+'k'),64,'1025 records');
  // Valid at one cell per byte, even when the magic and every field are split.
  await compare(engine.compile_vms('ddddddddddddddddddddddddddl'),1,'single-byte chunks');
  assert(accepted >= 130 && rejected > 64);
  t.diagnostic(`seed 0x${seed.toString(16)}: ${accepted} accepted, ${rejected} rejected, no disagreements`);
});

test('independent TVM check agrees with Rust normalize/reencode oracle', async t => {
  let maxGas = 0n;
  const check = async (bytes, expected) => {
    let valid = true;
    try { engine.validate_mint_vma(bytes,mintBudget.bytes,mintBudget.strokes); } catch { valid = false; }
    assert.equal(valid,expected);
    const get = chain.runGetMethod(validator,'scratch_id',[{type:'cell',cell:packVma(bytes)}]);
    if (valid) {
      const result = await get;
      assert.equal(result.stackReader.readBigNumber(),fingerprint(bytes));
      maxGas = result.gasUsed > maxGas ? result.gasUsed : maxGas;
    } else { await assert.rejects(get, e => e.exitCode === 410); }
  };
  for (const source of ["'glhg",'f(jl)','ag(kl)g',"l'lf(kl)f(hj)",'kl'.repeat(8)]) await check(engine.compile_vms(source),true);
  await check(engine.compile_vms('kl'.repeat(9)),true);
  const header = [0x56,0x4d,0x41,1];
  for (const tail of [[],[0,0],[0,0,128,0],[2,0,1],[1,0,1],[0,0,1,2,0,1],
    [0,0,0,0,0,1],[0,0,1,2,0,0],[2,0,0,1,0,0],
    [0,0,7,0,0,2,2,2,3], // overlapping diagonal separated by another record (also unsorted)
    [0,0,7,0,2,1,2,0,3], // sorted, nonadjacent overlapping diagonal
    [0,0,0xff,0xff,0xff,0xff,0xff,0x01]]) await check(Uint8Array.from([...header,...tail]),false);
  const square = art(engine.compile_vms('kljh'));
  const exotic = beginCell().storeUint(2,8).storeUint(0,256).endCell({exotic:true});
  for (const malformed of [exotic, beginCell().storeSlice(square.beginParse()).storeBit(0).endCell(),beginCell().storeSlice(square.beginParse()).storeRef(square).endCell()]) {
    rejected(await send(bob,body(MINT,malformed)),410);
  }
  t.diagnostic(`highest validation getter cost in small corpus: ${maxGas} gas`);
});
