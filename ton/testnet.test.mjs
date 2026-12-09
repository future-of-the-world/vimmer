import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdtempSync, writeFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { Address, Cell, loadStateInit, toNano } from '@ton/core';
import { Blockchain } from '@ton/sandbox';
import { plan } from './testnet.mjs';

test('unsigned testnet plans deploy, rotate, mint and withdraw from their encoded wallet messages', async () => {
  const net = await Blockchain.create();
  const payer = await net.treasury('payer'), admin = await net.treasury('admin'), treasury = await net.treasury('treasury');
  async function replay(wallet,args) {
    const {contracts,transaction} = await plan(args);
    assert.equal(transaction.network,'-3');
    for (const msg of transaction.messages) {
      assert(Address.parseFriendly(msg.address).isTestOnly);
      const tx = await wallet.send({to:Address.parse(msg.address),value:BigInt(msg.amount),
        init:msg.stateInit ? loadStateInit(Cell.fromBase64(msg.stateInit).beginParse()) : undefined,
        body:msg.payload ? Cell.fromBase64(msg.payload) : undefined});
      for (const t of tx.transactions) assert.equal(t.description.aborted,false);
    }
    return contracts;
  }
  const targets = await replay(payer,['deploy',treasury.address.toString(),admin.address.toString()]);
  const collection = targets.collection.address;
  const v2 = await replay(payer,['validator','2']);
  await replay(admin,['register',collection,'2',v2.validator.address]);
  await replay(admin,['activate',collection,'2']);
  const names = await replay(payer,['name-validator','2']);
  await replay(admin,['register-name',collection,'2',names.nameValidator.address]);
  await replay(admin,['activate-name',collection,'2']);
  await replay(admin,['nominate-admin',collection,payer.address.toString()]);
  await replay(payer,['accept-admin',collection]);
  await replay(payer,['set-price',collection,'0.75']);
  await replay(treasury,['nominate-treasury',collection,admin.address.toString()]);
  await replay(admin,['accept-treasury',collection]);
  const dir = mkdtempSync(join(tmpdir(),'vimmer-testnet-'));
  try {
    const file = join(dir,'dot.vma'); writeFileSync(file,Buffer.from('564d4101000000','hex'));
    const {drawingId} = await replay(payer,['mint',collection,'2','2','0.75','First_Dot',file,'1.5']);
    const get = async (method,args=[]) => (await net.runGetMethod(Address.parse(collection),method,args)).stackReader;
    assert.equal((await get('claim_status',[{type:'int',value:BigInt(drawingId)}])).readNumber(),2);
    await replay(admin,['withdraw',collection,'0.75']);
    const state = await get('get_economics'); assert.equal(state.readBigNumber(),toNano('0.75'));
    assert(state.readAddress().equals(admin.address)); assert.equal(state.readBigNumber(),0n);
  } finally { rmSync(dir,{recursive:true,force:true}); }
});
