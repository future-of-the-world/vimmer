import { test } from 'node:test';
import assert from 'node:assert/strict';
import { createHash, randomBytes } from 'node:crypto';
import { Blockchain, internal } from '@ton/sandbox';
import { beginCell, contractAddress, Dictionary, toNano } from '@ton/core';
import { code } from './testnet.mjs';
import { artwork } from './core-item.mjs';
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
  const make = (bytes,name='Cat',wrong=false) => {
    const {descriptor,content} = artwork(bytes,name);
    const id = hash(bytes);
    const key = hash(name.toLowerCase());
    const body = beginCell().storeUint(0x49535355,32).storeUint(1,64).storeUint(id,256)
      .storeAddress(owner.address).storeUint(key,256).storeCoins(toNano('0.12'))
      .storeRef(descriptor).storeRef(wrong ? beginCell().endCell() : content).endCell();
    return {id,key,body};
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

test('bounced content unlocks both identities; stale seals cannot claim a reissue',async()=>{
  const {chain,controller,read,send,status,make,address,to} = await setup();
  const bytes = Buffer.of(1);
  const {body,id,key} = make(bytes,'Cat',true);
  const failed = await send(controller,body);
  const first = failed.find(t=>t.inMessage?.info.src?.equals(to) &&
    t.inMessage.body.bits.length>=32 && t.inMessage.body.beginParse().preloadUint(32)===0x494e5354).inMessage.info.dest;
  assert.equal(await status(id),0);
  assert.equal((await read('resolve_name',arg(key))).readNumber(),-1);
  await send(controller,make(bytes).body);
  assert(!(await address(id)).equals(first));
  const callback = beginCell().storeUint(0x53454144,32).storeUint(1,64).storeUint(id,256).endCell();
  const late = await chain.sendMessage(internal({from:first,to,body:callback,value:toNano('0.05')}));
  assert.equal(late.transactions[0].description.computePhase.exitCode,413);
  assert.equal(await status(id),2);
});

test('lost acknowledgement after rotation returns to the original controller without replacing content',async()=>{
  const {chain,controller,admin,owner,send,status,make,address,to} = await setup();
  const {body,id} = make(randomBytes(4097));
  const iter = await chain.sendMessageIter(internal({from:controller.address,to,body,value:toNano('0.3')}),{allowParallel:true});
  assert(!(await iter.next()).value.description.aborted);
  const original = await address(id);
  for await (const tx of iter) {
    if (tx.inMessage?.info.dest.equals(original)) break;
  }
  assert.equal(await status(id),1);
  await send(owner,authorize(owner.address),413);
  await send(admin,authorize(admin.address));
  await send(controller,body,413);
  chain.now += 3601;
  const result = await send(owner,resume(id));
  assert.equal(await status(id),2);
  assert(result.some(t=>t.inMessage?.info.dest.equals(controller.address)));
  assert(original.equals(await address(id)));
});
