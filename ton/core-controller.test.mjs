import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { Blockchain, internal } from '@ton/sandbox';
import { Address, beginCell, contractAddress, toNano } from '@ton/core';
import { code } from './testnet.mjs';
import { mintBody, packVma, reclaimBody, setValidatorBody } from './client.mjs';
import { registryData, authorize, resume } from './core-collection.mjs';
import { controllerData, policy, controllerAllowance } from './core-controller.mjs';

const [item,registry,service,checker] = await Promise.all(['core/item','core/collection','core/controller','validator-v1'].map(code));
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
  const validator = await deploy(checker,beginCell().storeUint(42,32).endCell());
  const controller = await deploy(service,controllerData(collection,admin.address,validator,treasury.address,price));
  const send = (from,body,to=controller,value=toNano('0.1')) => from.send({to,value,body});
  await send(admin,authorize(controller),collection);
  const read = async (to,method,...args) => (await chain.runGetMethod(to,method,args)).stackReader;
  const status = async bytes => (await read(collection,'claim_status',arg(hash(bytes)))).readNumber();
  const escrow = async () => (await read(controller,'get_escrow')).readBigNumber();
  const mint = (bytes=dot,handle='Dot',revision=1) =>
    send(alice,mintBody(packVma(bytes),{handle,revision}),controller,price+controllerAllowance(bytes.length));
  const queued = () => chain.sendMessageIter(internal({from:alice.address,to:controller,
    value:price+controllerAllowance(dot.length),body:mintBody(packVma(dot),{handle:'Dot',revision:1})}),{allowParallel:true});
  return {chain,admin,alice,bob,treasury,collection,controller,validator,send,mint,read,status,escrow,queued};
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
  const {admin,alice,bob,treasury,mint,escrow,status,send,queued} = await setup();
  const before = await treasury.getBalance();
  const iter = await queued();
  assert(!(await iter.next()).value.description.aborted);
  assert.equal(await escrow(),price);
  assert((await send(alice,policy(alice.address,0n,true))).transactions.some(t=>t.description.computePhase.exitCode===413));
  success(await send(admin,policy(bob.address,price,true)));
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
  do { tx = (await iter.next()).value; } while (op(tx)!==0x444f4e45);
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
  const receipt = await mint(dot,'Bounce',2);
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

test('current validator boundary mints end-to-end at quoted funding',async t=>{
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
