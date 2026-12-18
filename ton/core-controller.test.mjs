import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { Blockchain, internal } from '@ton/sandbox';
import { Address, beginCell, contractAddress, toNano } from '@ton/core';
import { code } from './testnet.mjs';
import { canvasBudget, pageSize, submission, stageAmount, validatorData, validationAllowance } from './core-validator.mjs';
import { reclaimBody, setValidatorBody } from './client.mjs';
import { registryData, authorize, resume } from './core-collection.mjs';
import { controllerData } from './core-controller.mjs';
import { pricingData, policy } from './core-pricing.mjs';

const [item,registry,service,checker,pricer] = await Promise.all(['core/item','core/collection','core/controller','core/validator','core/pricing'].map(code));
const dot = Buffer.from('564d410100000000','hex');
const hash = bytes => BigInt('0x'+createHash('sha256').update(bytes).digest('hex'));
const price = toNano('0.2');
const arg = value => ({type:'int',value});
const op = tx => tx.inMessage?.body.bits.length >= 32 && tx.inMessage.body.beginParse().preloadUint(32);
const rejected = receipt => receipt.transactions.find(t=>op(t)===0x52454a32)?.inMessage.info.value.coins;
const setup = async () => {
  const chain = await Blockchain.create();
  chain.now = 1900000000;
  const [admin,alice,bob,treasury] = await Promise.all(['admin','alice','bob','treasury'].map(n=>chain.treasury(n)));
  async function deploy(code,data) {
    const init = {code,data}, to = contractAddress(0,init);
    await admin.send({to,init,value:toNano('0.4')});
    return to;
  }
  const collection = await deploy(registry,registryData(admin.address,new Address(0,Buffer.alloc(32)),item));
  const validator = await deploy(checker,validatorData(42));
  const pricing = await deploy(pricer,pricingData(admin.address,treasury.address,price));
  const controller = await deploy(service,controllerData(collection,admin.address,validator,pricing));
  const send = (from,body,to=controller,value=toNano('0.1')) => from.send({to,value,body});
  await send(admin,authorize(controller),collection);
  const read = async (to,method,...args) => (await chain.runGetMethod(to,method,args)).stackReader;
  const status = async bytes => (await read(collection,'claim_status',arg(hash(bytes)))).readNumber();
  const escrow = async () => (await read(controller,'get_escrow')).readBigNumber();
  const mint = async (bytes=dot,handle='Dot',revision=1,route=1) => {
    const request = submission(bytes,controller,{handle,revision,route});
    const transactions = [];
    for (const stage of request.stages) transactions.push(...(await send(alice,stage,validator,stageAmount)).transactions);
    transactions.push(...(await send(alice,request.mint,pricing,price+validationAllowance(bytes.length))).transactions);
    return {transactions};
  };
  const queued = async () => {
    const iter = await chain.sendMessageIter(internal({from:alice.address,to:pricing,
      value:price+validationAllowance(dot.length),body:submission(dot,controller,{handle:'Dot',revision:1,route:1}).mint}),{allowParallel:true});
    assert(!(await iter.next()).value.description.aborted);
    return iter;
  };
  return {chain,admin,alice,bob,treasury,collection,controller,validator,pricing,send,mint,read,status,escrow,queued};
};

function success(receipt) {
  for (const tx of receipt.transactions) {
    assert(!tx.description.aborted,`op ${op(tx)?.toString(16)}: ${tx.description.computePhase.exitCode}, action ${tx.description.actionPhase?.resultCode}`);
  }
}
test('mint pays treasury once on acknowledgement, refunds duplicates and validation failures',async()=>{
  const {treasury,mint,escrow,status,send,alice,collection} = await setup();
  const paid = receipt => receipt.transactions.filter(t=>t.inMessage?.info.dest.equals(treasury.address));
  const first = await mint();
  success(first);
  assert.equal(await status(dot),2);
  assert.equal(paid(first)[0].inMessage.info.value.coins,price);
  assert.equal(paid(await send(alice,resume(hash(dot)),collection)).length,0);
  assert.equal(rejected(await mint(dot,'Other')),price);
  assert.equal(rejected(await mint(Buffer.from('564d410100000200','hex'),'dot')),price);
  assert.equal(rejected(await mint(Buffer.from('564d4101','hex'),'Bad')),price);
  assert.equal(await escrow(),0n);
});

test('a changed quote or pause blocks new requests but cannot redirect existing fees',async()=>{
  const {admin,alice,bob,treasury,mint,escrow,status,send,queued,pricing} = await setup();
  const before = await treasury.getBalance();
  const iter = await queued();
  assert(!(await iter.next()).value.description.aborted);
  assert.equal(await escrow(),price);
  assert((await send(alice,policy(alice.address,0n,true),pricing)).transactions.some(t=>t.description.computePhase.exitCode===413));
  success(await send(admin,policy(bob.address,price,true),pricing));
  success(await send(admin,setValidatorBody(bob.address)));
  for await (const tx of iter) assert(!tx.description.aborted);
  assert.equal(await status(dot),2);
  assert.equal(await escrow(),0n);
  assert((await treasury.getBalance()) > before);
  for (const rev of [1,3]) assert((await mint(dot,'Cat',rev)).transactions.some(t=>t.description.computePhase.exitCode===416));
});

test('only the collection can settle; no timeout refund once issuance is submitted',async()=>{
  const {chain,alice,escrow,status,send,queued} = await setup();
  const iter = await queued();
  let tx;
  do { tx = (await iter.next()).value; } while (op(tx)!==0x44454349);
  const forged = beginCell().storeUint(0x444f4e49,32).storeUint(1,64).storeUint(hash(dot),256).storeBit(true).endCell();
  chain.now += 3601;
  for (const body of [forged,reclaimBody(1)]) {
    assert((await send(alice,body)).transactions.some(t=>t.description.computePhase.exitCode===413));
    assert.equal(await escrow(),price);
  }
  for await (const t of iter) assert(!t.description.aborted);
  assert.equal(await status(dot),2);
  assert.equal(await escrow(),0n);
});

test('expired validation is refundable, late verdict cannot resurrect it',async()=>{
  const {chain,alice,escrow,status,send,queued} = await setup();
  const iter = await queued();
  await iter.next();
  chain.now += 3601;
  assert.equal(rejected(await send(alice,reclaimBody(1))),price);
  for await (const tx of iter) assert(!tx.description.aborted);
  assert.equal(await status(dot),0);
  assert.equal(await escrow(),0n);
});

test('controller retirement refunds validation not yet registered by the collection',async()=>{
  const {collection,admin,alice,escrow,status,send,queued} = await setup();
  const iter = await queued();
  await iter.next();
  await send(admin,authorize(alice.address),collection);
  const transactions = [];
  for await (const tx of iter) transactions.push(tx);
  assert.equal(rejected({transactions}),price);
  assert.equal(await status(dot),0);
  assert.equal(await escrow(),0n);
});

test('lost collection notification can be replayed without a second charge or payout',async()=>{
  const {collection,treasury,alice,send,escrow,status,queued} = await setup();
  const before = await treasury.getBalance();
  const iter = await queued();
  // Stop after the collection commits its record but before the controller sees Issued.
  for await (const tx of iter) {
    if (op(tx)===0x53454144) break;
  }
  assert.equal(await status(dot),2);
  assert.equal(await escrow(),price);
  assert.equal(await treasury.getBalance(),before);
  success(await send(alice,resume(hash(dot)),collection));
  assert.equal(await escrow(),0n);
  const after = await treasury.getBalance();
  assert(after>before);
  success(await send(alice,resume(hash(dot)),collection));
  assert.equal(await treasury.getBalance(),after);
});

test('an inactive validator bounces and returns the held fee',async()=>{
  const {admin,escrow,mint,send,status} = await setup();
  success(await send(admin,setValidatorBody(new Address(0,Buffer.alloc(32,91)))));
  const receipt = await mint(dot,'Bounce',1,2);
  assert.equal(rejected(receipt),price);
  assert.equal(await escrow(),0n);
  assert.equal(await status(dot),0);
});

test('two simultaneous claims for the same drawing settle exactly one mint',async()=>{
  const {queued,mint,treasury,escrow,status} = await setup();
  const iter = await queued();
  await iter.next();
  const first = await mint(dot,'Second');
  success(first);
  assert.equal(await escrow(),price);
  const transactions = [];
  for await (const tx of iter) transactions.push(tx);
  assert.equal(rejected({transactions}),price);
  assert.equal(transactions.filter(t=>t.inMessage?.info.dest.equals(treasury.address)).length,0);
  assert.equal(await status(dot),2);
  assert.equal(await escrow(),0n);
});

test('validator enforces Canvas limits and rejects malformed bytes without leaking escrow',async()=>{
  const {validator,read,mint,escrow,status} = await setup();
  const limits = await read(validator,'get_limits');
  assert.equal(limits.readNumber(),canvasBudget.bytes);
  assert.equal(limits.readNumber(),canvasBudget.strokes);
  const excessive = Buffer.concat([dot,...Array(canvasBudget.strokes).fill(Buffer.of(4,0,0,0))]);
  for (const bad of [Buffer.concat([dot,Buffer.of(128,0,0,0,0)]),excessive]) {
    assert.equal(rejected(await mint(bad)),price);
    assert.equal(await status(bad),0);
    assert.equal(await escrow(),0n);
  }
});

test('prefix uploads are bound to payer and controller and expire even when never completed',async()=>{
  const {chain,alice,bob,validator,controller,pricing,send,escrow} = await setup();
  const bytes = Buffer.alloc(2*pageSize+32,1);
  const request = submission(bytes,controller,{handle:'Test',route:1,revision:1});
  const key = BigInt('0x'+beginCell().storeAddress(controller).storeAddress(alice.address)
    .storeUint(hash(bytes),256).endCell().hash().toString('hex'));
  const cleanup = beginCell().storeUint(0x434c454e,32).storeUint(key,256).endCell();
  success(await send(alice,request.stages[0],validator,stageAmount));
  assert.equal(rejected(await send(bob,request.mint,pricing,toNano('1'))),price);
  assert((await send(bob,cleanup,validator)).transactions.some(t=>t.description.computePhase.exitCode===417));
  chain.now += 3601;
  assert.equal(rejected(await send(alice,request.mint,pricing,toNano('1'))),price);
  success(await send(bob,cleanup,validator));
  assert.equal(await escrow(),0n);
});

test('legacy boundary still mints end-to-end at quoted funding',async t=>{
  const {chain,mint,status,escrow,alice,collection,read} = await setup();
  const bytes = Buffer.concat([dot,...Array(1023).fill(Buffer.from([128,128,2,128,128,2,0,0]))]);
  const before = await alice.getBalance();
  const receipt = await mint(bytes);
  success(receipt);
  assert.equal(await status(bytes),2);
  assert.equal(await escrow(),0n);
  const itemAddress = (await read(collection,'get_nft_address_by_index',arg(hash(bytes)))).readAddress();
  const balance = (await chain.getContract(itemAddress)).balance;
  t.diagnostic(`${bytes.length} bytes: ${receipt.transactions.length} transactions, ${before-await alice.getBalance()-price} nanotons above mint fee`);
  chain.now += 365*24*60*60;
  const refill = await alice.send({to:itemAddress,value:toNano('0.01')});
  success(refill);
  const rent = refill.transactions.find(t=>t.inMessage?.info.dest.equals(itemAddress)).description.storagePhase.storageFeesCollected;
  assert(rent > 0n && rent < balance);
  t.diagnostic(`Sandbox year of item rent: ${rent} nanotons; initial balance ${balance}`);
  assert.equal((await read(itemAddress,'get_nft_data')).readNumber(),-1);
});
