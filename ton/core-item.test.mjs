import test from 'node:test';
import assert from 'node:assert/strict';
import { createHash, randomBytes } from 'node:crypto';
import { Blockchain } from '@ton/sandbox';
import { beginCell, contractAddress, toNano } from '@ton/core';
import { code } from './testnet.mjs';
import { giftBody } from './client.mjs';
import { readDrawing } from './vimmers-reader.mjs';
import { pageSize } from './core-validator.mjs';
import { artwork, drawingData, seal, upload } from './core-item.mjs';

const itemCode = await code('core/item');
const fixture = async bytes => {
  const chain = await Blockchain.create();
  chain.now = 1900000000; // Do not charge a second of rent during transfer assertions.
  const [collection,alice,bob] = await Promise.all(['collection','alice','bob'].map(n=>chain.treasury(n)));
  const id = BigInt('0x'+createHash('sha256').update(bytes).digest('hex'));
  const { chunks,descriptor } = artwork(bytes,'Test');
  const init = {code:itemCode,data:drawingData({collection:collection.address,owner:alice.address,id,issuance:7,descriptor})};
  const to = contractAddress(0,init);
  const get = async (method,...args) => (await chain.runGetMethod(to,method,args.map(value=>({type:'int',value:BigInt(value)})))).stackReader;
  async function send(wallet,body,expected=0,deploy=false) {
    const receipt = await wallet.send({to,body,value:toNano('0.1'),init:deploy ? init : undefined});
    const tx = receipt.transactions.find(t=>t.inMessage?.info.dest.equals(to));
    assert.equal(tx.description.computePhase.exitCode,expected);
    assert.equal(tx.description.aborted,expected!==0);
    return tx.description.computePhase.gasUsed;
  }
  return {chain,to,collection,alice,bob,id,chunks,get,send};
};

test('a complete authorized page seals on deployment; transfers cannot rewrite it',async()=>{
  const {collection,alice,bob,id,chunks,get,send} = await fixture(Buffer.from('564d410100000000','hex'));
  const page = upload(7,0,chunks.get(0));
  await send(collection,page,0,true);
  await send(collection,page,417);
  await send(bob,giftBody(bob.address,bob.address,1),413);
  await send(alice,giftBody(bob.address,alice.address,2));
  await send(collection,seal(7,id)); // lost acknowledgement
  const nft = await get('get_nft_data');
  assert.equal(nft.readNumber(),-1);
  assert.equal(nft.readBigNumber(),id);
  assert(nft.readAddress().equals(collection.address));
  assert(nft.readAddress().equals(bob.address));
  assert.equal(nft.readCell().beginParse().loadStringTail(),'Test');
});

test('standard static-data and ownership callbacks preserve query IDs and forward payloads',async()=>{
  const {chain,to,collection,alice,bob,id,chunks,send} = await fixture(Buffer.from('564d410100000000','hex'));
  await send(collection,upload(7,0,chunks.get(0)),0,true);
  const request = beginCell().storeUint(0x2fcb26a2,32).storeUint(19,64).endCell();
  const info = await bob.send({to,body:request,value:toNano('0.1')});
  const bodyFor = (receipt,dest) => receipt.transactions.find(t=>
    t.inMessage?.info.src?.equals(to) && t.inMessage.info.dest.equals(dest)).inMessage.body.beginParse();
  const data = bodyFor(info,bob.address);
  assert.equal(data.loadUint(32),0x8b771735);
  assert.equal(data.loadUint(64),19);
  assert.equal(data.loadUintBig(256),id);
  assert(data.loadAddress().equals(collection.address));
  const before = (await chain.getContract(to)).balance;
  const transfer = beginCell().storeUint(0x5fcc3d14,32).storeUint(20,64)
    .storeAddress(bob.address).storeAddress(alice.address).storeMaybeRef(null).storeCoins(toNano('0.01'))
    .storeBit(true).storeRef(beginCell().storeStringTail('gift').endCell()).endCell();
  const sent = await alice.send({to,body:transfer,value:toNano('0.1')});
  const assigned = bodyFor(sent,bob.address);
  assert.equal(assigned.loadUint(32),0x05138d91);
  assert.equal(assigned.loadUint(64),20);
  assert(assigned.loadAddress().equals(alice.address));
  assert(assigned.loadBit());
  assert.equal(assigned.loadRef().beginParse().loadStringTail(),'gift');
  const excess = bodyFor(sent,alice.address);
  assert.equal(excess.loadUint(32),0xd53276db);
  assert.equal(excess.loadUint(64),20);
  assert.equal((await chain.getContract(to)).balance,before);
});

test('pending items reject forged seals, wrong sessions, gaps and corrupted content',async()=>{
  const {collection,alice,bob,id,chunks,get,send} = await fixture(randomBytes(pageSize+1));
  await send(collection,beginCell().endCell(),0,true);
  await send(bob,upload(7,0,chunks.get(0)),413);
  await send(alice,upload(6,0,chunks.get(0)),417);
  await send(alice,upload(7,1,chunks.get(1)),416);
  await send(alice,upload(7,0,chunks.get(0)));
  await send(alice,upload(7,0,chunks.get(0)),416);
  await send(alice,seal(7,id),413);
  await send(collection,seal(7,id),410);
  await send(alice,giftBody(bob.address,alice.address,1),417);
  const bad = beginCell().storeUint(chunks.get(1).beginParse().loadUint(8)^1,8).endCell();
  await send(alice,upload(7,1,bad));
  await send(collection,seal(7,id),410);
  assert.equal((await get('get_nft_data')).readNumber(),0);
  await send(collection,beginCell().storeUint(0x41425254,32).storeUint(7,64).storeUint(id,256).endCell());
});

test('storage-only benchmark: 256 KiB uploads and round trips without enlarging transfers',async t=>{
  // Incompressible, distinct pages exercise rent and dictionary depth, not VMA eligibility.
  const bytes = randomBytes(256*1024);
  const {chain,to,collection,alice,bob,id,chunks,get,send} = await fixture(bytes);
  await send(collection,beginCell().endCell(),0,true);
  let gas = 0n;
  for (const [index,chunk] of chunks) gas += await send(alice,upload(7,index,chunk));
  const final = await send(collection,seal(7,id));
  const transfer = await send(alice,giftBody(bob.address,alice.address,3));
  const info = await get('get_drawing_info');
  assert.equal(info.readBigNumber(),id);
  assert.equal(info.readCell().beginParse().loadStringTail(),'Test');
  assert.equal(info.readNumber(),bytes.length);
  const pages = info.readNumber();
  assert.equal(pages,info.readNumber());
  const read = [];
  for (let i=0;i<pages;i++) read.push(readDrawing((await get('get_drawing_chunk',i)).readCell(),pageSize));
  assert.deepEqual(Buffer.concat(read),bytes);
  const {bits,cells} = (await chain.getContract(to)).account.account.storageStats.used;
  t.diagnostic(`${pages} pages, ${bits} bits, ${cells} cells; gas: ${gas} upload, ${final} seal, ${transfer} transfer`);
});
