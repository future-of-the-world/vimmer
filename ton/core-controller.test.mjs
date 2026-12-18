import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { Blockchain, internal } from '@ton/sandbox';
import { Address, beginCell, Cell, contractAddress, toNano } from '@ton/core';
import { code, plan as makePlan } from './testnet.mjs';
import { canvasBudget, contentTree, expireScan, submission, validatorData, validationAllowance } from './core-validator.mjs';
import { actionAllowance, reclaimBody, setValidatorBody } from './client.mjs';
import { initializer,page,lookup } from './core-registry-fixture.mjs';
import { registryData, authorize, resume } from './core-collection.mjs';
import { controllerData } from './core-controller.mjs';
import { acceptQuote, pricingData, policy, itemStorage, defaultFunding } from './core-pricing.mjs';
import { canvasEngine } from './canvas-engine.mjs';

const [item,registry,service,checker,pricer] = await Promise.all(['core/item','core/collection','core/controller','core/validator','core/pricing'].map(code));
const engine = canvasEngine();
const dot = Buffer.from('564d4102e0','hex');
const allowance = bytes => validationAllowance(bytes,engine.validate_mint_vma(bytes,canvasBudget.bytes,canvasBudget.strokes));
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
  const collection = await deploy(registry,registryData(admin.address,new Address(0,Buffer.alloc(32)),item,initializer,page));
  const validator = await deploy(checker,validatorData(42));
  const pricing = await deploy(pricer,pricingData(admin.address,treasury.address,price));
  const controller = await deploy(service,controllerData(collection,admin.address,validator,pricing));
  const send = (from,body,to=controller,value=toNano('0.1')) => from.send({to,value,body});
  await send(admin,authorize(controller),collection);
  const read = async (to,method,...args) => (await chain.runGetMethod(to,method,args)).stackReader;
  const status = async bytes => Number(await lookup(chain,collection,hash(bytes)));
  const escrow = async () => (await read(controller,'get_escrow')).readBigNumber();
  const mint = async (bytes=dot,handle='Dot',revision=1,route=1,budget) => {
    const request = submission(bytes,controller,{handle,revision,route});
    if (budget===undefined) {
      const quote = (await chain.runGetMethod(pricing,'get_quote')).stack;
      const codeCells = (await read(collection,'get_item_cells')).readBigNumber();
      budget = allowance(bytes)+itemStorage(request,quote[5].value,codeCells);
    }
    return send(alice,request,pricing,price+budget);
  };
  const queued = async (bytes=dot) => {
    const iter = await chain.sendMessageIter(internal({from:alice.address,to:pricing,
      value:price+allowance(bytes),body:submission(bytes,controller,{handle:'Dot',revision:1,route:1})}),{allowParallel:true});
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
  assert.equal(paid(first)[0].inMessage.info.value.coins,price-toNano('0.05'));
  assert.equal(paid(await send(alice,resume(hash(dot)),collection)).length,0);
  assert.equal(rejected(await mint(dot,'Other')),price);
  assert.equal(rejected(await mint(Buffer.from('564d4102e2','hex'),'dot')),price);
  assert.equal(rejected(await mint(Buffer.from('564d410100000000','hex'),'Bad',1,1,toNano('0.4'))),price);
  assert.equal(await escrow(),0n);
});

test('one TON includes all six infrastructure allocations, with no second payout or failed-mint charge',async()=>{
  const {admin,alice,chain,collection,controller,validator,pricing,treasury,send,read,escrow} = await setup();
  const fee = toNano('1');
  success(await send(admin,policy(treasury.address,fee,false),pricing));
  const balance = async address=>(await chain.getContract(address)).balance;
  const before = await balance(controller);
  const request = submission(dot,controller,{handle:'Dot',revision:2,route:1});
  const quote = (await chain.runGetMethod(pricing,'get_quote')).stack;
  assert.equal(quote[4].value,toNano('0.05'));
  assert.equal(quote[6].value,100n);
  const storage = itemStorage(request,quote[5].value,(await read(collection,'get_item_cells')).readBigNumber());
  const mint = ()=>send(alice,request,pricing,fee+allowance(dot)+storage);
  const first = await mint();
  success(first);
  const paid = (receipt,address)=>receipt.transactions.filter(t=>
    t.inMessage?.info.src?.equals(controller) && t.inMessage.info.dest.equals(address))
    .map(t=>t.inMessage.info.value.coins);
  assert.deepEqual(paid(first,treasury.address),[toNano('0.95')]);
  assert.equal(await balance(controller)-before,defaultFunding.controller);
  const pages = first.transactions.filter(t=>op(t)===0x50414745).map(t=>t.inMessage.info.dest);
  assert.equal(pages.length,2);
  const recipients = [pricing,collection,validator,...pages];
  for (const [i,address] of recipients.entries()) {
    // The Controller also sends the Check and Issue messages. Only
    // empty-body transfers constitute the post-settlement allocation.
    const transfers = first.transactions.filter(t=>t.inMessage?.info.src?.equals(controller) &&
      t.inMessage.info.dest.equals(address) && t.inMessage.body.bits.length===0);
    assert.deepEqual(transfers.map(t=>t.inMessage.info.value.coins),[toNano(i<3?'0.005':'0.015')]);
  }
  const itemAddress = (await read(collection,'get_nft_address_by_index',arg(hash(dot)))).readAddress();
  assert.equal(await balance(itemAddress),storage);
  const tracked = [controller,...recipients,treasury.address];
  const balances = await Promise.all(tracked.map(balance));
  const duplicate = await mint();
  assert.equal(rejected(duplicate),fee);
  assert.deepEqual(await Promise.all(tracked.map(balance)),balances);
  const replay = await send(alice,resume(hash(dot)),collection);
  success(replay);
  for (const address of [...recipients,treasury.address]) assert.deepEqual(paid(replay,address),[]);
  assert.equal(await escrow(),0n);
});

test('policy revisions pin the split and term and reject impossible allocations',async()=>{
  const {admin,chain,controller,pricing,treasury,queued,send,mint,escrow,read,collection} = await setup();
  const updated = {...defaultFunding,years:25,controller:toNano('0.015'),names:toNano('0.025')};
  assert.throws(()=>policy(treasury.address,1n,false,updated),/exceeds/);
  assert.throws(()=>policy(treasury.address,price,false,{...updated,years:0}),/term/);
  const tooLow = await send(admin,policy(treasury.address,1n,false),pricing);
  assert(tooLow.transactions.some(t=>t.description.computePhase.exitCode===416));
  const first = await queued();
  await first.next();
  success(await send(admin,policy(treasury.address,price,false,updated),pricing));
  const txs = [];
  for await (const tx of first) txs.push(tx);
  const payment = txs=>txs.find(t=>t.inMessage?.info.dest.equals(treasury.address)).inMessage.info.value.coins;
  assert.equal(payment(txs),toNano('0.15'));
  const storage = async bytes=>{
    const to = (await read(collection,'get_nft_address_by_index',arg(hash(bytes)))).readAddress();
    return (await chain.getContract(to)).balance;
  };
  const old = await storage(dot);
  const next = Buffer.from('564d4102e2','hex');
  const second = await mint(next,'Dog',2);
  success(second);
  assert.equal(payment(second.transactions),toNano('0.13'));
  assert.equal(await storage(next)*4n,old);
  const [name,drawing] = second.transactions.filter(t=>op(t)===0x50414745).map(t=>t.inMessage.info.dest);
  for (const [address,value] of [[name,updated.names],[drawing,updated.drawings]]) {
    assert(second.transactions.some(t=>t.inMessage?.info.src?.equals(controller) &&
      t.inMessage.info.dest.equals(address) && t.inMessage.info.value.coins===value));
  }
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
  const forged = beginCell().storeUint(0x444f4e49,32).storeUint(1,64).storeUint(hash(dot),256)
    .storeMaybeRef(beginCell().storeAddress(alice.address).storeAddress(alice.address)).endCell();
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

const rows = Buffer.concat([dot,Buffer.alloc(1023,16)]);
const capacity = async ({chain,validator}) =>
  (await chain.runGetMethod(validator,'get_capacity')).stack.map(x=>Number(x.value));

async function holdScan(fixture,bytes=rows) {
  const stream = await fixture.queued(bytes);
  let tx;
  do {
    tx = (await stream.next()).value;
    assert(tx && !tx.description.aborted);
  } while (op(tx)!==0x43484b21);
  const next = tx.outMessages.get(0);
  assert.equal(next.body.beginParse().preloadUint(32),0x5343414e);
  return stream;
}

test('permissionless expiry refunds the payer, never the caller; delayed allowance returns once',async()=>{
  const f = await setup();
  const {alice,bob,chain,escrow,send,status,validator,treasury} = f;
  const balance = async()=> (await chain.getContract(validator)).balance;
  const initial = await balance();
  const stream = await holdScan(f);
  assert.equal(await balance(),initial+toNano('0.02'));
  const [active,,reserved,,id,deadline] = await capacity(f);
  assert.equal(active,1);
  assert(reserved>0);
  assert.equal(deadline,chain.now+3600);
  const plan = await makePlan(['plan-expire-scan',validator.toRawString(),String(id)]);
  const [message] = plan.transaction.messages;
  const body = Cell.fromBase64(message.payload);
  assert(body.equals(expireScan(id)));
  assert(Address.parse(message.address).equals(validator));
  chain.now = deadline-1;
  const clean = ()=>send(bob,body,validator,BigInt(message.amount));
  assert((await clean()).transactions.some(t=>t.description.computePhase.exitCode===417));
  chain.now = deadline;
  assert((await send(bob,body,validator,toNano('0.01'))).transactions.some(t=>t.description.computePhase.exitCode===412));
  assert.equal(await escrow(),price);
  const bobBefore = await bob.getBalance();
  const receipt = await clean();
  success(receipt);
  assert.equal(rejected(receipt),price);
  assert(receipt.transactions.find(t=>op(t)===0x52454a32).inMessage.info.dest.equals(alice.address));
  assert(await bob.getBalance()<=bobBefore);
  assert.equal(await escrow(),0n);
  assert.equal((await capacity(f))[0],0);
  assert.equal((await capacity(f))[2],0);
  assert((await clean()).transactions.some(t=>t.description.computePhase.exitCode===417));
  const delayed = [];
  for await (const tx of stream) delayed.push(tx);
  success({transactions:delayed});
  assert(delayed.some(t=>t.inMessage?.info.dest.equals(alice.address) && t.inMessage.info.value.coins>0n));
  assert(!delayed.some(t=>[0x52454a32,0x44454349].includes(op(t)) || t.inMessage?.info.dest.equals(treasury.address)));
  assert.equal(await status(rows),0);
});

test('explicit expiry can cover a depleted reserve without taking another job’s allowance',async()=>{
  const f = await setup();
  const {chain,validator,escrow,send,bob} = f;
  const first = await holdScan(f);
  const second = await holdScan(f);
  const [,,,,id,expires] = await capacity(f);
  chain.now=expires;
  // Simulate long-unpaid storage leaving only one of the two allowances.
  const account = await chain.getContract(validator);
  const state = account.account;
  state.account.storage.balance.coins = toNano('0.02');
  state.account.storageStats.lastPaid = chain.now;
  account.account = state;
  const before = await bob.getBalance();
  const receipt = await send(bob,expireScan(id),validator,actionAllowance);
  success(receipt);
  assert.equal(rejected(receipt),price);
  assert.equal(account.balance,toNano('0.02'));
  assert(before-await bob.getBalance()>=toNano('0.02'));
  assert.equal(await escrow(),price);
  for (const stream of [first,second]) for await (const tx of stream) assert(!tx.description.aborted);
  assert.equal(await escrow(),0n);
  assert.equal((await capacity(f))[0],0);
});

test('one automatic expiry per new check does not shift deadlines or debit the next payer',async()=>{
  const f = await setup();
  const {chain,escrow,validator,mint,send,alice,bob,pricing,controller} = f;
  const start = (await chain.getContract(validator)).balance;
  const stream = await holdScan(f);
  const deadline = chain.now+3600;
  chain.now+=10;
  const second = await holdScan(f);
  // A checkpoint update must not refresh the original deadline or reorder jobs.
  const intermediate = (await stream.next()).value;
  assert.equal(op(intermediate),0x5343414e);
  assert.equal((await capacity(f))[5],deadline);
  const replay = await chain.sendMessage(internal({from:validator,to:validator,
    value:toNano('0.1'),body:intermediate.inMessage.body}));
  assert.equal(replay.transactions[0].description.computePhase.exitCode,417);
  assert.equal((await capacity(f))[0],2);
  assert.equal(await escrow(),2n*price);
  const before = (await chain.getContract(validator)).balance;
  assert(before>=start+toNano('0.04'));
  chain.now=deadline;
  const request = submission(dot,controller,{handle:'New',revision:1,route:1});
  const result = await send(bob,request,pricing,price+allowance(dot));
  success(result);
  assert.equal(rejected(result),price);
  assert(result.transactions.find(t=>op(t)===0x52454a32).inMessage.info.dest.equals(alice.address));
  assert.equal(await escrow(),price);
  const [jobs,,,,oldest,expiry] = await capacity(f);
  assert.equal(jobs,1);
  assert.equal(oldest,2);
  assert.equal(expiry,deadline+10);
  assert.equal(await f.status(dot),2);
  // Payer reclamation and a later sweep are independent, not two refunds.
  chain.now=expiry;
  assert.equal(rejected(await send(alice,reclaimBody(2))),price);
  const third = await mint(Buffer.from('564d4102e2','hex'),'Third');
  success(third);
  assert.equal(rejected(third),undefined);
  assert.equal(await escrow(),0n);
  for (const it of [stream,second]) for await (const tx of it) assert(!tx.description.aborted);
  assert.equal((await capacity(f))[0],0);
});

test('an indexed scan reserves its peak before a competing large request can grow',async()=>{
  const f = await setup();
  const {chain,escrow,validator,mint,status} = f;
  // 8187 non-axis directions (13/4/15 bits) followed by five dots.
  const vectors = Buffer.alloc(8187*4);
  for (let y=0;y<8187;y++) {
    vectors.writeUInt32BE(((y<<19)|((8+y%8)<<15)|(2*(8193+y)-1))>>>0,y*4);
  }
  const bytes = Buffer.concat([Buffer.from('564d4102fea2ff0700690f','hex'),vectors,Buffer.of(248,224,224,224,224)]);
  const cells = async()=> (await chain.getContract(validator)).account.account.storageStats.used.cells;
  const initial = await cells();
  const stream = await holdScan(f,bytes);
  // Framing can checkpoint before geometry. Stop as soon as the full
  // reservation is visible, without building the tens of thousands of cells.
  for (let i=0;i<5 && (await capacity(f))[2]<30000;i++) {
    assert(!(await stream.next()).value.description.aborted);
  }
  const snapshot = await capacity(f);
  assert.equal(snapshot[0],1);
  assert(snapshot[2]>snapshot[3]/2);
  assert((await cells())-initial<1000n);
  const refused = await mint(bytes,'Second');
  success(refused);
  assert.equal(rejected(refused),price);
  assert.equal(refused.transactions.find(t=>op(t)===0x52454a32).inMessage.body.beginParse().skip(32).loadUint(32),429);
  assert.deepEqual(await capacity(f),snapshot);
  assert.equal(await escrow(),price);
  success(await mint(dot,'Small'));
  assert.equal(await status(dot),2);
  assert.deepEqual(await capacity(f),snapshot);
  chain.now=snapshot[5];
  const pending = [];
  for await (const tx of stream) pending.push(tx);
  success({transactions:pending});
  assert.equal(rejected({transactions:pending}),price);
  assert.equal(await status(bytes),0);
  assert.equal(await cells(),initial);
  assert.equal((await capacity(f))[2],0);
  assert.equal(await escrow(),0n);
});

test('at the slot limit a new mint gets its fee back and can proceed after cleanup',async()=>{
  const f = await setup();
  const {chain,validator,escrow,mint,status} = f;
  const [,limit] = await capacity(f);
  assert.equal(limit,32);
  const held = [];
  for (let i=0;i<limit;i++) held.push(await holdScan(f));
  const full = await capacity(f);
  assert.equal(full[0],limit);
  assert(full[2]>0 && full[2]<full[3]);
  const refused = await mint();
  success(refused);
  assert.equal(rejected(refused),price);
  assert.equal(refused.transactions.find(t=>op(t)===0x52454a32).inMessage.body.beginParse().skip(32).loadUint(32),429);
  assert.deepEqual(await capacity(f),full);
  assert.equal(await status(dot),0);
  assert.equal(await escrow(),BigInt(limit)*price);
  chain.now = full[5];
  const retry = await mint();
  success(retry);
  assert.equal(rejected(retry),price); // one old request expired
  assert.equal(await status(dot),2);
  assert.equal((await capacity(f))[0],limit-1);
  for (const stream of held) for await (const tx of stream) assert(!tx.description.aborted);
  assert.equal(await escrow(),0n);
  assert.deepEqual(await capacity(f),[0,limit,0,60000,0,0]);
  assert((await chain.getContract(validator)).balance>toNano('0.39'));
});

test('only the validator can advance a checkpoint; expiry refunds once even if scanning finishes',async()=>{
  const {chain,alice,validator,escrow,status,send,queued,treasury} = await setup();
  const bytes = Buffer.concat([dot,Buffer.alloc(1023,16)]);
  const before = await treasury.getBalance();
  const iter = await queued(bytes);
  let tx;
  do { tx = (await iter.next()).value; } while (op(tx)!==0x5343414e);
  assert.equal(await escrow(),price);
  const forged = await send(alice,tx.inMessage.body,validator);
  assert(forged.transactions.some(t=>t.description.computePhase.exitCode===413));
  chain.now += 3601;
  assert.equal(rejected(await send(alice,reclaimBody(1))),price);
  assert.equal(await escrow(),0n);
  const transactions = [];
  for await (const pending of iter) transactions.push(pending);
  success({transactions});
  assert(transactions.some(t=>op(t)===0x44454349));
  assert.equal(rejected({transactions}),undefined);
  assert.equal(await status(bytes),0);
  assert.equal(await treasury.getBalance(),before);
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

test('the CLI resume value settles every interrupted installation and page acknowledgement',async()=>{
  for (const stop of [0,1,2]) {
    const {treasury,collection,alice,queued,status,escrow,send} = await setup();
    const iter = await queued();
    let writes = 0;
    for await (const tx of iter) {
      assert(!tx.description.aborted);
      if (stop===0 ? op(tx)===0x494e5354 : op(tx)===0x50414745 && ++writes===stop) break;
    }
    assert.equal(await status(dot),1);
    assert.equal(await escrow(),price);
    const replay = await send(alice,resume(hash(dot)),collection,actionAllowance);
    success(replay);
    assert.equal(await status(dot),2);
    assert.equal(await escrow(),0n);
    const payments = replay.transactions.filter(t=>t.inMessage?.info.dest.equals(treasury.address));
    assert.deepEqual(payments.map(t=>t.inMessage.info.value.coins),[price-toNano('0.05')]);
  }
});

test('lost collection notification can be replayed without a second charge or payout',async()=>{
  const {collection,treasury,alice,send,escrow,status,queued} = await setup();
  const before = await treasury.getBalance();
  const iter = await queued();
  // Stop after the collection commits its record but before the controller sees Issued.
  for await (const tx of iter) {
    if (op(tx)===0x50414744 && await status(dot)===2) break;
  }
  assert.equal(await status(dot),2);
  assert.equal(await escrow(),price);
  assert.equal(await treasury.getBalance(),before);
  success(await send(alice,resume(hash(dot)),collection,actionAllowance));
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
  const excessive = Buffer.concat([dot,Buffer.alloc(canvasBudget.strokes)]);
  for (const bad of [Buffer.concat([dot,Buffer.of(176,128,0)]),excessive]) {
    assert.equal(rejected(await mint(bad,'Bad',1,1,toNano('4'))),price);
    assert.equal(await status(bad),0);
    assert.equal(await escrow(),0n);
  }
});

test('validator rejects substituted bytes, malformed trees and oversized logical expansions',async()=>{
  const {alice,controller,pricing,send,escrow,status} = await setup();
  const branch = (...refs) => refs.reduce((b,c)=>b.storeRef(c),beginCell()).endCell();
  const leaf = contentTree(dot);
  let repeated = leaf;
  for (let i=0;i<5;i++) repeated = branch(repeated,repeated,repeated,repeated);
  for (const root of [contentTree(Buffer.from('564d4102e2','hex')),branch(),branch(leaf,leaf),
      beginCell().storeBit(true).endCell(),repeated]) {
    const art = beginCell().storeUint(hash(dot),256).storeRef(root);
    const draft = branch(beginCell().storeStringTail('Test'),art);
    const request = beginCell().storeUint(0x51554f54,32).storeAddress(controller)
      .storeUint(1,64).storeUint(1,64).storeRef(draft).endCell();
    assert.equal(rejected(await send(alice,request,pricing,toNano('1'))),price);
    assert.equal(await escrow(),0n);
    assert.equal(await status(dot),0);
  }
});

// 335 vectors from x=0, with 9 bits of y, 4 of dx and 11 of signed dy.
// The row stream begins at byte 1015, just before a leaf boundary.
function fan(dots,covered=false) {
  const prefix = Buffer.from('564d4102fee22900490b','hex');
  const vectors = Buffer.alloc(335*3);
  for (let y=0;y<335;y++) {
    const [dx,dy] = covered && y===334 ? [2,-333] : [8+y%8,513+y];
    const v = dy<0 ? -2*dy-2 : 2*dy-1;
    vectors.writeUIntBE((y<<15)|(dx<<11)|v,3*y,3);
  }
  return Buffer.concat([prefix,vectors,Buffer.of(0xf8),Buffer.alloc(dots-1,0xe0)]);
}

test('work quotes distinguish sparse fans, shared starts and indexed dots',()=>{
  const counts = bytes=>Array.from(engine.validate_mint_vma(bytes,canvasBudget.bytes,canvasBudget.strokes));
  const sparse = fan(4);
  const indexed = fan(5);
  assert.equal(counts(sparse)[4],0);
  assert(allowance(sparse)<allowance(indexed)/2n);
  // Two nonvertical vectors share a start, one is vertical. The other
  // two share the next start. All need direction or interval checks.
  const shared = Buffer.from('564d4102fe400008435b63be80','hex');
  assert.equal(counts(shared)[4],5);
  assert(allowance(shared)>validationAllowance(shared,[0,5,0,0,0]));
});

test('concurrent sparse scans use bounded state across split rows; larger dot sets use the full index',async()=>{
  const {chain,alice,controller,pricing,validator,escrow,status,treasury,mint} = await setup();
  const cells = async()=> (await chain.getContract(validator)).account.account.storageStats.used.cells;
  const initial = await cells();
  const drawings = [fan(2),fan(4)];
  const streams = drawings.map((bytes,i)=>{
    const data = beginCell().storeUint(hash(bytes),256).storeRef(contentTree(bytes,1016));
    const draft = beginCell().storeRef(beginCell().storeStringTail('Fan'+i)).storeRef(data).endCell();
    return chain.sendMessageIter(internal({from:alice.address,to:pricing,value:price+allowance(bytes),
      body:acceptQuote(controller,1,1,draft)}),{allowParallel:true});
  });
  const active = await Promise.all(streams);
  let peak = initial, paid = 0, checkpoints = 0;
  while (active.length) {
    for (const stream of [...active]) {
      const {value:tx,done} = await stream.next();
      if (done) { active.splice(active.indexOf(stream),1); continue; }
      assert(!tx.description.aborted);
      if (tx.inMessage?.info.dest.equals(treasury.address)) paid++;
      if (op(tx)===0x5343414e) {
        checkpoints++;
        const size = await cells();
        if (size>peak) peak = size;
      }
    }
  }
  assert(checkpoints>=2 && peak>initial && peak<initial+100n);
  assert.equal(await cells(),initial);
  assert.equal(paid,2);
  for (const bytes of drawings) assert.equal(await status(bytes),2);

  // The fifth dot requires distinct direction accounting over multiple pages.
  const indexed = fan(5);
  success(await mint(indexed,'Indexed'));
  assert.equal(await status(indexed),2);
  for (const count of [2,4,5]) {
    const bad = fan(count,true); // last vector ends at the second dot (2,1)
    assert.throws(()=>allowance(bad));
    assert.equal(rejected(await mint(bad,'Covered',1,1,toNano('3'))),price);
    assert.equal(await status(bad),0);
  }
  assert.equal(await escrow(),0n);
});

test('8192 packed verticals mint with the work quote and retain rent',async t=>{
  const {chain,mint,status,escrow,alice,collection,read} = await setup();
  // X steps 0,2,...,2 in two bits each. All other fields have width zero.
  const bytes = Buffer.concat([Buffer.from('564d4102fef9ff070200002a','hex'),Buffer.alloc(2047,0xaa)]);
  assert.equal(bytes.length,2059);
  const old = 340_000_000n + 600_000n*BigInt(bytes.length) + 17_000_000n;
  assert.equal(rejected(await mint(bytes,'Low',1,1,old)),price);
  assert.equal(await escrow(),0n);
  assert.equal(await status(bytes),0);
  const before = await alice.getBalance();
  const receipt = await mint(bytes);
  success(receipt);
  assert.equal(await status(bytes),2);
  assert.equal(await escrow(),0n);
  const itemAddress = (await read(collection,'get_nft_address_by_index',arg(hash(bytes)))).readAddress();
  const balance = (await chain.getContract(itemAddress)).balance;
  const spent = before-await alice.getBalance()-price;
  assert(spent>old && spent<allowance(bytes));
  t.diagnostic(`${bytes.length} bytes, ${allowance(bytes)} validation allowance, ${balance} Item storage: ${receipt.transactions.length} transactions, ${spent} nanotons above mint fee`);
  chain.now += 365*24*60*60;
  const refill = await alice.send({to:itemAddress,value:toNano('0.01')});
  success(refill);
  const rent = refill.transactions.find(t=>t.inMessage?.info.dest.equals(itemAddress)).description.storagePhase.storageFeesCollected;
  assert(rent > 0n && rent*100n <= balance && balance < rent*101n);
  t.diagnostic(`Sandbox year of item rent: ${rent} nanotons; initial balance ${balance}`);
  assert.equal((await read(itemAddress,'get_nft_data')).readNumber(),-1);
});
