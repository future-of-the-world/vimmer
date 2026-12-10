import { Writable } from 'node:stream';
import { createInterface } from 'node:readline';
import { Address, beginCell, Cell, contractAddress, external, fromNano, internal, loadStateInit, SendMode, storeMessage } from '@ton/core';
import { mnemonicToPrivateKey, mnemonicValidate } from '@ton/crypto';
import { WalletContractV5R1 } from '@ton/ton';

const testnet = -3;
const rpc = 'https://testnet.toncenter.com/api/v2/';
const display = address => address.toString({testOnly:true,bounceable:false});

export function testnetAddress(value) {
  if (typeof value !== 'string' || !Address.isFriendly(value)) throw Error('Use a testnet-only friendly address');
  const parsed = Address.parseFriendly(value);
  if (!parsed.isTestOnly || parsed.address.workChain !== 0) throw Error('Use a testnet-only basechain address');
  return parsed.address;
}

export function deploymentReview({contracts,transaction}) {
  if (transaction.network !== String(testnet) || ![1,2].includes(transaction.messages.length)) throw Error('Expected a testnet deployment plan');
  const targets = Object.entries(contracts).map(([name,contract]) => ({name, ...contract, address:testnetAddress(contract.address)}));
  const messages = transaction.messages.map(message => {
    const address = testnetAddress(message.address);
    const target = targets.find(t => t.address.equals(address));
    if (!target || message.payload || !message.stateInit || !/^[0-9]+$/.test(message.amount) || BigInt(message.amount) <= 0n) {
      throw Error('Expected a deployment message with no payload');
    }
    const init = loadStateInit(Cell.fromBase64(message.stateInit).beginParse());
    if (!contractAddress(0,init).equals(address) || init.code?.hash().toString('hex') !== target.codeHash) throw Error('Deployment StateInit does not match the plan');
    return {...target, init, amount:BigInt(message.amount)};
  });
  const validator = targets.find(t => t.name === 'validator');
  const collection = messages.find(m => m.name === 'collection');
  if (!validator || new Set(messages.map(m => m.name)).size !== messages.length || messages.some(m => !['validator','collection'].includes(m.name))) {
    throw Error('Unexpected deployment targets');
  }
  let terms;
  if (collection) {
    const data = collection.init.data.beginParse();
    if (!data.loadAddress().equals(validator.address)) throw Error('Unexpected validator in collection StateInit');
    data.loadRef(); // item template
    const config = data.loadRef().beginParse();
    const admin = config.loadAddress(), treasury = config.loadAddress();
    const revision = config.loadUintBig(64);
    terms = {admin,treasury,revision,mintFee:config.loadCoins(),placementFee:config.loadCoins(),saleBps:config.loadUint(16),
      mintPaused:config.loadBit(),offersPaused:config.loadBit()};
  }
  return {messages,terms,validator,action:messages.length === 2 ? 'deploy both' : `deploy ${messages[0].name}`};
}

export async function checkTargets(review, getState) {
  if (review.action === 'deploy collection') {
    const validator = await getState(review.validator.address);
    if (validator.state !== 'active' || !validator.code || Cell.fromBase64(validator.code).hash().toString('hex') !== review.validator.codeHash) {
      throw Error('Deploy the expected validator first and check that it is active');
    }
  }
  for (const {name,address} of review.messages) {
    const state = await getState(address);
    if (state.state !== 'uninitialized' || state.last_transaction_id?.lt !== '0') {
      throw Error(`The ${name} address already has on-chain activity; verify its testnet state before retrying`);
    }
  }
}

export function createTestnetRpc({fetcher=fetch, apiKey=process.env.TONCENTER_API_KEY,
  now=Date.now, wait=ms=>new Promise(resolve=>setTimeout(resolve,ms))}={}) {
  let next = 0;
  async function request(path, {address,body,deadline=Infinity,broadcast=false}={}) {
    const url = new URL(path,rpc);
    if (address) url.searchParams.set('address',address.toRawString());
    for (let attempt=0; ; attempt++) {
      const delay = Math.max(0,next - now());
      if (delay >= deadline - now()) throw Error('Testnet verification deadline reached');
      if (delay > 0) await wait(delay);
      const remaining = deadline - now();
      if (remaining <= 0) throw Error('Testnet verification deadline reached');
      next = now() + 1500;
      const res = await fetcher(url,{
        method:body ? 'POST' : 'GET', redirect:'error', signal:AbortSignal.timeout(Math.min(15000,Math.ceil(remaining))),
        headers:{...(apiKey ? {'X-API-Key':apiKey} : {}),...(body ? {'Content-Type':'application/json'} : {})},
        ...(body ? {body:JSON.stringify(body)} : {}),
      });
      // The public tier is shared by clients on the same route. Retry reads, never a broadcast.
      if (!broadcast && res.status === 429 && attempt < 3) {
        const retryAfter = Number(res.headers.get('Retry-After')) * 1000;
        next = now() + Math.max(2000 * 2 ** attempt, Math.min(15000, retryAfter || 0));
        continue;
      }
      if (!res.ok) throw Error(`Testnet RPC returned HTTP ${res.status} for ${path}`);
      const data = await res.json();
      if (data.ok !== true || !data.result) throw Error(`Testnet RPC did not accept ${path}`);
      return data.result;
    }
  }
  return {
    getState:(address,deadline)=>request('getAddressInformation',{address,deadline}),
    async getMethod(address,method,deadline) {
      const result = await request('runGetMethod',{body:{address:address.toRawString(),method,stack:[]},deadline});
      if (![0,1].includes(result.exit_code) || !Array.isArray(result.stack)) throw Error(`Testnet getter did not succeed: ${method}`);
      return result.stack;
    },
    sendBoc:boc=>request('sendBoc',{body:{boc},broadcast:true}),
  };
}

function makeWallet(publicKey) {
  return WalletContractV5R1.create({publicKey,walletId:{networkGlobalId:testnet}});
}

// Inspect only public account data. An active default W5R1 testnet wallet is required.
export function activeSigner(address,state) {
  if (state.state !== 'active' || !state.code || !state.data) throw Error('The signer must be an active W5 wallet on testnet');
  const data = Cell.fromBase64(state.data).beginParse();
  if (!data.loadBit()) throw Error('The wallet has disabled key-based signatures');
  const seqno = data.loadUint(32);
  const id = data.loadUint(32);
  const wallet = makeWallet(data.loadBuffer(32));
  const expected = wallet.init.data.beginParse().skip(33).loadUint(32);
  if (!wallet.address.equals(address) || id !== expected || !Cell.fromBase64(state.code).equals(wallet.init.code)) {
    throw Error('Signer must use the default W5R1 testnet wallet configuration');
  }
  if (typeof state.balance !== 'string' || !/^\d+$/.test(state.balance)) throw Error('Could not read the signer balance');
  return {wallet,seqno,balance:BigInt(state.balance)};
}

export function signedDeployment(review, signer, keys, timeout) {
  if (!signer.wallet.publicKey.equals(keys.publicKey)) throw Error('The recovery phrase does not match the expected signer');
  const total = review.messages.reduce((sum,m)=>sum+m.amount,0n);
  if (signer.balance <= total) throw Error('The wallet needs enough testnet Gram for deployment plus network fees');
  const body = signer.wallet.createTransfer({
    seqno:signer.seqno,secretKey:keys.secretKey,timeout,
    sendMode:SendMode.PAY_GAS_SEPARATELY | SendMode.IGNORE_ERRORS,
    messages:review.messages.map(m=>internal({to:m.address,value:m.amount,bounce:false,init:m.init})),
  });
  return beginCell().store(storeMessage(external({to:signer.wallet.address,body}))).endCell();
}

function prompt(label) {
  const rl = createInterface({input:process.stdin,output:process.stderr,terminal:true,historySize:0});
  return new Promise((resolve,reject)=>{
    rl.once('close',()=>reject(Error('Canceled before broadcast')));
    rl.once('SIGINT',()=>rl.close());
    rl.question(label,answer=>{ resolve(answer); rl.close(); });
  });
}

export function readRecoveryWords({input=process.stdin, prompts=process.stderr}={}) {
  const count = 24, words = [];
  // Keep readline's editing keys but discard all input echo, including redraws.
  const muted = new Writable({write(_chunk,_encoding,done) { done(); }});
  const rl = createInterface({input,output:muted,terminal:true,historySize:0});
  const next = () => prompts.write(`Word ${String(words.length+1).padStart(2)} of ${count}: `);
  return new Promise((resolve,reject)=>{
    rl.once('close',()=>{
      if (words.length === count) resolve(words);
      else {
        words.fill('');
        prompts.write('\n');
        reject(Error('Canceled before broadcast'));
      }
    });
    rl.once('SIGINT',()=>rl.close());
    rl.on('line',line=>{
      if (words.length === count) return;
      prompts.write('\n');
      const word = line.trim().toLowerCase();
      if (!/^[a-z]+$/.test(word)) prompts.write('Enter one word and press Enter.\n');
      else words.push(word);
      if (words.length === count) rl.close();
      else next();
    });
    prompts.write('Recovery phrase — input is hidden. Press Ctrl+C to cancel.\n');
    next();
  });
}

export async function signLocally(plan, signerAddress) {
  if (!process.stdin.isTTY || !process.stderr.isTTY) throw Error('Local signing requires an interactive terminal; do not pipe a recovery phrase');
  const address = testnetAddress(signerAddress);
  const review = deploymentReview(plan);
  const {getState,sendBoc} = createTestnetRpc();
  await checkTargets(review,getState);
  // Reject incompatible or unfunded wallets before prompting for secrets.
  const first = activeSigner(address,await getState(address));
  const total = review.messages.reduce((sum,m)=>sum+m.amount,0n);
  if (first.balance <= total) throw Error('The wallet needs enough testnet Gram for deployment plus network fees');
  console.error(`Network: TON testnet\nSigner:  ${display(address)} (W5)\nAction:  ${review.action}`);
  for (const m of review.messages) console.error(`  ${m.name}: ${display(m.address)} — ${fromNano(m.amount)} Gram`);
  if (review.terms) {
    const {admin,treasury,mintFee,placementFee,saleBps} = review.terms;
    console.error(`Validator: ${display(review.validator.address)}\nAdmin:     ${display(admin)}\nTreasury:  ${display(treasury)}`);
    console.error(`Mint fee: ${fromNano(mintFee)} Gram; placement: ${fromNano(placementFee)} Gram; sale: ${saleBps / 100}%`);
  }
  console.error(`Total: ${fromNano(total)} testnet Gram + wallet network fees`);
  if (await prompt(`Type "${review.action}" to continue: `) !== review.action) throw Error('Canceled before broadcast');

  const words = await readRecoveryWords();
  let keys, message;
  try {
    if (!await mnemonicValidate(words)) {
      throw Error('Expected a valid 24-word TON recovery phrase');
    }
    keys = await mnemonicToPrivateKey(words);
    if (!first.wallet.publicKey.equals(keys.publicKey)) throw Error('The recovery phrase does not match the expected signer');
    words.fill('');
    // The user may have paused at either prompt. Do not reuse a stale deployment or wallet state.
    await checkTargets(review,getState);
    const current = activeSigner(address,await getState(address));
    if (current.seqno !== first.seqno) throw Error('The wallet sequence number changed; review a fresh deployment before signing');
    message = signedDeployment(review,current,keys,Math.floor(Date.now()/1000)+300);
  } finally {
    words.fill('');
    keys?.secretKey.fill(0);
  }
  const hash = message.hash().toString('hex');
  try {
    await sendBoc(message.toBoc().toString('base64'));
  } catch {
    throw Error(`Broadcast result uncertain; do not resend before checking the testnet destinations. Signed message hash: ${hash}`);
  }
  console.log(`Submitted to TON testnet. Signed message hash: ${hash}`);
}
