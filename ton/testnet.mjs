import { readFileSync } from 'node:fs';
import { createHash } from 'node:crypto';
import { join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { Address, beginCell, Cell, contractAddress, storeStateInit, toNano } from '@ton/core';
import { runTolkCompiler } from '@ton/tolk-js';
import { collectionData, registerPolicyBody, activatePolicyBody, withdrawRevenueBody, mintBody, packVma, reclaimBody, retryBody, registerNameBody, activateNameBody, setPriceBody, nominateAdminBody, nominateTreasuryBody, acceptAdminBody, acceptTreasuryBody } from './client.mjs';

const help = `Usage: node ton/testnet.mjs COMMAND [--send]
  deploy TREASURY ADMIN [RELEASE [TON]]   Deploy with distinct roles, optional new release and mint price
  validator RELEASE [ENTRY]               Deploy a validator; ENTRY defaults to validator-v1
  register COLLECTION VERSION VALIDATOR   Admin: register an immutable policy ID
  activate COLLECTION VERSION             Admin: select a policy (0 pauses new mints)
  name-validator RELEASE [ENTRY]          Deploy a name validator; default name-validator-v1
  register-name COLLECTION VERSION ADDR   Admin: register immutable name policy
  activate-name COLLECTION VERSION        Admin: select name policy (0 pauses)
  set-price COLLECTION TON                Admin: price for new requests (0 allows free mints)
  nominate-admin COLLECTION SUCCESSOR     Admin: nominate a new admin wallet
  accept-admin COLLECTION                 Nominee: accept admin role
  nominate-treasury COLLECTION SUCCESSOR  Treasury: nominate a new treasury wallet
  accept-treasury COLLECTION              Nominee: accept treasury role
  mint COLLECTION ART_VER NAME_VER PRICE_TON HANDLE FILE.vma ATTACHED_TON
  reclaim COLLECTION REQUEST_SEQ          Original payer: reclaim expired validation
  retry COLLECTION FILE.vma               Original payer: retry pending item deployment*
  withdraw COLLECTION TON                 Treasury: withdraw confirmed revenue
  status COLLECTION                       Read roles, active policy and revenue on testnet
  claim COLLECTION DRAWING_ID             Read claim status and item address on testnet
  resolve COLLECTION HANDLE               Find the drawing ID by case-insensitive handle
* retry assumes the original mint used this tool's cell packing.
Default: offline unsigned plan; --send asks a testnet wallet via TON Connect.
Set TONCONNECT_MANIFEST_URL to your own public HTTPS manifest; optional TONCONNECT_WALLET (default Tonkeeper).
No seed, private key or persistent wallet session. Amounts are decimal TON.`;
const dir = fileURLToPath(new URL('.',import.meta.url));
const str = a => a.toString({testOnly:true});
const boc = c => c.toBoc().toString('base64');
function uint(n,bits) {
  if (!/^\d+$/.test(n) || BigInt(n) >= 1n << BigInt(bits)) throw Error(`Expected uint${bits}`);
  return BigInt(n);
}
function coins(s,allowZero=false) {
  if (!/^\d+(\.\d{1,9})?$/.test(s) || (!allowZero && toNano(s) === 0n)) throw Error('Invalid TON amount');
  return toNano(s).toString();
}
async function code(name) {
  if (!/^[a-z][a-z0-9-]*$/.test(name)) throw Error('Invalid Tolk entry point');
  const r = await runTolkCompiler({entrypointFileName:`contracts/nft/${name}.tolk`,fsReadCallback:f=>readFileSync(join(dir,f),'utf8')});
  if (r.status !== 'ok') throw Error(r.message);
  return Cell.fromBase64(r.codeBoc64);
}
export async function plan([cmd,...args]) {
  const arity = {deploy:[2,3,4],validator:[1,2],register:[3],activate:[2],mint:[7],'set-price':[2],'register-name':[3],'activate-name':[2],'nominate-admin':[2],'accept-admin':[1],'nominate-treasury':[2],'accept-treasury':[1],'name-validator':[1,2],reclaim:[2],retry:[2],withdraw:[2]};
  if (!arity[cmd]?.includes(args.length)) throw Error(help);
  const [a,b,c,d] = args, messages = [], contracts = {};
  function deploy(name,init,value) {
    const address = contractAddress(0,init);
    contracts[name] = {address:str(address),codeHash:init.code.hash().toString('hex')};
    messages.push({address:address.toString({testOnly:true,bounceable:false}),amount:coins(value),stateInit:boc(beginCell().store(storeStateInit(init)).endCell())});
    return address;
  }
  function send(body,value) { messages.push({address:str(Address.parse(a)),amount:coins(value),payload:boc(body)}); }
  if (cmd === 'deploy' || cmd === 'validator' || cmd === 'name-validator') {
    const release = cmd === 'deploy' ? uint(c ?? '1',32) : uint(a,32);
    const initData = beginCell().storeUint(release,32).endCell();
    const isName = cmd === 'name-validator';
    const validator = deploy(isName ? 'nameValidator' : 'validator',{code:await code(cmd === 'deploy' ? 'validator-v1' : b ?? (isName ? 'name-validator-v1' : 'validator-v1')),data:initData},'0.15');
    if (cmd === 'deploy') {
      const admin = Address.parse(b), treasury = Address.parse(a);
      if (admin.equals(treasury)) throw Error('Choose distinct admin and treasury wallets');
      const nameValidator = deploy('nameValidator',{code:await code('name-validator-v1'),data:initData},'0.15');
      const price = BigInt(coins(d ?? '1',true));
      deploy('collection',{code:await code('collection'),data:collectionData(await code('item'),treasury,admin,validator,nameValidator,price)},'0.25');
    }
  } else if (cmd === 'register' || cmd === 'register-name') {
    const version = uint(b,32); if (version === 0n) throw Error('Version 0 is reserved');
    send((cmd === 'register' ? registerPolicyBody : registerNameBody)(version,Address.parse(c)),'0.04');
  } else if (cmd === 'activate') send(activatePolicyBody(uint(b,32)),'0.04');
  else if (cmd === 'activate-name') send(activateNameBody(uint(b,32)),'0.04');
  else if (cmd === 'set-price') send(setPriceBody(BigInt(coins(b,true))),'0.04');
  else if (cmd === 'nominate-admin') send(nominateAdminBody(Address.parse(b)),'0.04');
  else if (cmd === 'nominate-treasury') send(nominateTreasuryBody(Address.parse(b)),'0.04');
  else if (cmd === 'accept-admin') send(acceptAdminBody(),'0.04');
  else if (cmd === 'accept-treasury') send(acceptTreasuryBody(),'0.04');
  else if (cmd === 'withdraw') send(withdrawRevenueBody(BigInt(coins(b))),'0.05');
  else if (cmd === 'reclaim') send(reclaimBody(uint(b,64)),'0.05');
  else {
    const bytes = readFileSync(cmd === 'mint' ? args[5] : b), art = packVma(bytes);
    const id = '0x'+createHash('sha256').update(bytes).digest('hex');
    contracts.drawingId = id;
    if (cmd === 'mint') {
      const price = BigInt(coins(d,true)), attached = args[6];
      if (BigInt(coins(attached)) < price + toNano('0.12') || !uint(b,32) || !uint(c,32)) throw Error('Need active policies and price + at least 0.12 TON allowance');
      send(mintBody(art,{version:uint(b,32),nameVersion:uint(c,32),price,handle:args[4]}),attached);
    } else send(retryBody(BigInt(id),art),'0.12');
  }
  return {contracts,transaction:{network:'-3',validUntil:Math.floor(Date.now()/1000)+600,messages}};
}

async function getter(address,method,stack=[]) {
  for (let attempt=0; ; attempt++) {
    const res = await fetch('https://testnet.toncenter.com/api/v2/runGetMethod',{method:'POST',signal:AbortSignal.timeout(15000),headers:{'content-type':'application/json',...(process.env.TONCENTER_API_KEY ? {'X-API-Key':process.env.TONCENTER_API_KEY} : {})},body:JSON.stringify({address:str(Address.parse(address)),method,stack})});
    if (res.status === 429 && attempt < 2) {
      await new Promise(resolve=>setTimeout(resolve,1200*(attempt+1))); continue;
    }
    if (!res.ok) throw Error(`${method}: testnet RPC HTTP ${res.status}`);
    const data = await res.json();
    if (!data.ok || data.result.exit_code !== 0) throw Error(`${method}: ${data.error ?? data.result?.exit_code}`);
    return data.result.stack.map(([type,val]) => {
      if (type === 'num') return (val.startsWith('-') ? -BigInt(val.slice(1)) : BigInt(val)).toString();
      const addr = Cell.fromBase64(val.bytes).beginParse().loadMaybeAddress();
      return addr ? str(addr) : null;
    });
  }
}
async function status(address) {
  const call = (method,stack) => getter(address,method,stack);
  const [admin,activeVersion] = await call('get_policy');
  const [mintPriceNano,treasury,unwithdrawnNano] = await call('get_economics');
  const validator = activeVersion === '0' ? null : (await call('policy_validator',[['num',activeVersion]]))[0];
  const [activeNameVersion] = await call('name_policy');
  const nameValidator = activeNameVersion === '0' ? null : (await call('name_validator',[['num',activeNameVersion]]))[0];
  const [pendingAdmin,pendingTreasury] = await call('pending_roles');
  return {admin,activeVersion,validator,activeNameVersion,nameValidator,treasury,pendingAdmin,pendingTreasury,mintPriceNano,unwithdrawnNano};
}

async function sign(tx) {
  const manifestUrl = process.env.TONCONNECT_MANIFEST_URL;
  if (!manifestUrl || new URL(manifestUrl).protocol !== 'https:') throw Error('Set TONCONNECT_MANIFEST_URL to your public HTTPS manifest');
  const {TonConnect,CHAIN,isWalletInfoRemote} = await import('@tonconnect/sdk');
  const ram = new Map();
  const sdk = new TonConnect({manifestUrl,storage:{getItem:async k=>ram.get(k)??null,setItem:async(k,v)=>{ram.set(k,v)},removeItem:async k=>{ram.delete(k)}}});
  sdk.setConnectionNetwork(CHAIN.TESTNET);
  const name = process.env.TONCONNECT_WALLET ?? 'Tonkeeper';
  const wallet = (await sdk.getWallets()).find(w=>isWalletInfoRemote(w) && w.name.toLowerCase()===name.toLowerCase());
  if (!wallet) throw Error(`No remote TON Connect wallet named ${name}`);
  let off;
  try {
    const ready = new Promise((resolve,reject)=>{off = sdk.onStatusChange(w=>{if(w) resolve(w)},reject)});
    console.error('Open this link in your TESTNET wallet:',sdk.connect({universalLink:wallet.universalLink,bridgeUrl:wallet.bridgeUrl}));
    const {account} = await ready;
    if (account.chain !== CHAIN.TESTNET) throw Error('Refusing non-testnet wallet');
    const receipt = await sdk.sendTransaction({...tx,from:account.address,validUntil:Math.floor(Date.now()/1000)+300});
    console.log('Wallet submitted; verify execution on testnet. Signed message hash:',Cell.fromBase64(receipt.boc).hash().toString('hex'));
  } finally { off?.(); if(sdk.connected) await sdk.disconnect(); }
}
async function main(args) {
  if (!args.length || args.includes('--help')) { console.log(help); return; }
  if (args[0] === 'status' && args.length === 2) { console.log(await status(args[1])); return; }
  if (args[0] === 'resolve' && args.length === 3) {
    if (!/^[!-~]{1,64}$/.test(args[2])) throw Error('Expected a printable ASCII handle');
    const handle = beginCell().storeStringTail(args[2]).endCell();
    const [id] = await getter(args[1],'resolve_handle',[['tvm.Cell',boc(handle)]]);
    console.log({drawingId:id === '-1' ? null : '0x'+BigInt(id).toString(16).padStart(64,'0')}); return;
  }
  if (args[0] === 'claim' && args.length === 3) {
    const id = BigInt(args[2]);
    if (id < 0n || id >= 1n << 256n) throw Error('Expected uint256 drawing ID');
    const stack = [['num',id.toString()]];
    const [state] = await getter(args[1],'claim_status',stack);
    const item = state === '0' ? null : (await getter(args[1],'get_nft_address_by_index',stack))[0];
    console.log({status:['absent or validating','pending item','minted'][Number(state)],item}); return;
  }
  const send = args.at(-1) === '--send';
  const result = await plan(send ? args.slice(0,-1) : args);
  console.log(JSON.stringify(result,null,2));
  if (send) await sign(result.transaction);
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main(process.argv.slice(2)).catch(e=>{console.error(e.message); process.exitCode=1});
}
