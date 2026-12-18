import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createHash, randomBytes } from 'node:crypto';
import { Blockchain, internal } from '@ton/sandbox';
import { beginCell, contractAddress, Dictionary, toNano } from '@ton/core';
import { code } from './testnet.mjs';
import { pageSize } from './core-validator.mjs';
import { artwork, upload } from './core-item.mjs';
import { registryData, authorize, setPreview, resume } from './core-collection.mjs';
import { nominateAdminBody, acceptAdminBody, setItemTemplateBody } from './client.mjs';

const [item,registry] = await Promise.all(['core/item','core/collection'].map(code));
const hash = data => BigInt('0x'+createHash('sha256').update(data).digest('hex'));
const arg = value => ({type:'int',value});
const setup = async () => {
  const chain = await Blockchain.create();
  chain.now = 1900000000;
  const [admin,controller,owner] = await Promise.all(['admin','controller','owner'].map(n=>chain.treasury(n)));
  const init = {code:registry,data:registryData(admin.address,controller.address,item)};
  const to = contractAddress(0,init);
  await admin.send({to,init,value:toNano('1')});
  const send = async (wallet,body,exit=0,dest=to) => {
    const {transactions} = await wallet.send({to:dest,value:toNano('0.3'),body});
    const tx = transactions.find(t=>t.inMessage?.info.dest.equals(dest));
    assert.equal(tx.description.computePhase.exitCode,exit);
    assert.equal(tx.description.aborted,exit!==0);
    return transactions;
  };
  const read = async (method,...args) => (await chain.runGetMethod(to,method,args)).stackReader;
  const status = async id => (await read('claim_status',arg(id))).readNumber();
  const address = async id => (await read('get_nft_address_by_index',arg(id))).readAddress();
  const make = (bytes,name='Cat',id=hash(bytes)) => {
    const {descriptor,chunks} = artwork(bytes,name);
    const key = hash(name.toLowerCase());
    const body = beginCell().storeUint(0x49535355,32).storeUint(1,64).storeUint(id,256)
      .storeAddress(owner.address).storeUint(key,256).storeCoins(toNano('0.12'))
      .storeRef(descriptor).storeRef(chunks.get(0)).storeBit(false).endCell();
    return {id,key,body,chunks};
  };
  return {chain,admin,controller,owner,send,read,status,address,make,to};
};

test('only the controller can issue; identities and metadata survive template and admin rotation',async()=>{
  const {admin,controller,owner,send,read,status,address,make} = await setup();
  const bytes = Buffer.from('564d410100000000','hex');
  const {body,id,key} = make(bytes);
  await send(owner,body,413);
  await send(controller,body);
  assert.equal(await status(id),2);
  const original = await address(id);
  await send(controller,make(bytes,'Dog').body,411);
  await send(controller,make(Buffer.of(1),'cAt').body,411);
  assert.equal((await read('resolve_name',arg(key))).readBigNumber(),id);
  const image = async () => {
    const result = await read('get_nft_content',arg(id),{type:'cell',cell:beginCell().storeStringTail('Cat').endCell()});
    const metadata = result.readCell().beginParse();
    assert.equal(metadata.loadUint(8),0);
    const fields = metadata.loadDict(Dictionary.Keys.BigUint(256),Dictionary.Values.Cell());
    const image = fields.get(hash('image')).beginParse();
    assert.equal(image.loadUint(8),0);
    return image.loadStringTail();
  };
  const hex = id.toString(16).padStart(64,'0');
  assert.equal(await image(),'https://preview.vimmers.dev/'+hex+'.webp');
  await send(owner,setPreview('https://other.example/','.png'),413);
  await send(admin,nominateAdminBody(owner.address));
  await send(controller,acceptAdminBody(),413);
  await send(owner,acceptAdminBody());
  await send(admin,setItemTemplateBody(registry),413);
  await send(owner,setItemTemplateBody(registry));
  await send(owner,setPreview('https://other.example/','.png'));
  assert.equal(await image(),'https://other.example/'+hex+'.png');
  assert(original.equals(await address(id)));
});

test('bounced initialization unlocks the name and ID',async()=>{
  const {controller,send,read,status,make} = await setup();
  const {body,id,key} = make(Buffer.of(1),'Cat',123n);
  await send(controller,body);
  assert.equal(await status(id),0);
  assert.equal((await read('resolve_name',arg(key))).readNumber(),-1);
});

test('registered multipart issuance completes under original controller after rotation',async()=>{
  const {controller,admin,owner,send,read,status,address,make} = await setup();
  const {body,id,chunks} = make(randomBytes(pageSize+1));
  await send(controller,body);
  assert.equal(await status(id),1);
  await send(owner,authorize(owner.address),413);
  await send(admin,authorize(admin.address));
  await send(controller,body,413);
  const issuance = (await read('get_issuance',arg(id))).readBigNumber();
  await send(owner,upload(issuance,1,chunks.get(1)),0,await address(id));
  const result = await send(owner,resume(id));
  assert.equal(await status(id),2);
  assert(result.some(t=>t.inMessage?.info.dest.equals(controller.address)));
});

test('an abandoned session cannot claim an identical reissue with a stale callback',async()=>{
  const {chain,controller,owner,send,status,make,address,read,to} = await setup();
  const {body,id} = make(randomBytes(pageSize+1));
  await send(controller,body);
  const first = await address(id);
  const seq = (await read('get_issuance',arg(id))).readBigNumber();
  chain.now += 3601;
  await send(owner,resume(id));
  await send(controller,body);
  assert(!(await address(id)).equals(first));
  for (const op of [0x53454144,0x564f4944]) {
    const callback = beginCell().storeUint(op,32).storeUint(seq,64).storeUint(id,256).endCell();
    const late = await chain.sendMessage(internal({from:first,to,body:callback,value:toNano('0.05')}));
    assert.equal(late.transactions[0].description.computePhase.exitCode,413);
  }
  assert.equal(await status(id),1);
});

test('expiration requires item acknowledgement before releasing reserved identities',async()=>{
  const {chain,controller,owner,send,status,make} = await setup();
  const {body,id} = make(randomBytes(pageSize+1));
  await send(controller,body);
  chain.now += 3601;
  await send(owner,resume(id));
  assert.equal(await status(id),0);
  await send(controller,body);
  assert.equal(await status(id),1);
});
