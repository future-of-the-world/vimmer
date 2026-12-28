import { Cell, Dictionary, loadShardAccount } from '@ton/core';
import { approvedService } from '../protocol/contract-releases.mjs';
import { tonNetwork } from '../protocol/network.mjs';
import { readTargets } from '../protocol/mint-pricing.mjs';

export function getterValues(stack) {
  return stack.map(([type,v]) => type === 'num'
    ? (v.startsWith('-') ? -BigInt(v.slice(1)) : BigInt(v))
    : Cell.fromBase64(v.bytes));
}

const year = 31536000n;
const ceilFee = units => (units+65535n)/65536n;
const positive = n => n>0n ? n : 0n;

// Config 18 is a direct dictionary of StoragePrices. Only basechain
// accounts are monitored. Keep the whole schedule for unpaid intervals.
function prices(cell) {
  const entries = cell.beginParse().loadDictDirect(Dictionary.Keys.Uint(32),{
    parse(s) {
      if (s.loadUint(8)!==0xcc) throw Error('Invalid storage price');
      const since = s.loadUint(32), bit = s.loadUintBig(64), cell = s.loadUintBig(64);
      s.skip(128); // masterchain rates
      s.endParse();
      return {since,bit,cell};
    },
  });
  return entries.values().sort((a,b)=>a.since-b.since);
}

// Intersect each price interval with [lastPaid, now). Never move the start
// backwards to a rate change before lastPaid. Round only once, as TVM does.
function storageCost({used,lastPaid,duePayment},schedule,now) {
  if (!lastPaid || lastPaid>now || !schedule.length || schedule[0].since>lastPaid) {
    throw Error('Incomplete storage history');
  }
  let accrued = 0n, rate = 0n;
  for (let i=0;i<schedule.length && schedule[i].since<=now;i++) {
    const {since,bit,cell} = schedule[i];
    rate = used.cells*cell + used.bits*bit;
    const end = Math.min(now,schedule[i+1]?.since ?? now);
    accrued += rate*BigInt(Math.max(0,end-Math.max(since,lastPaid)));
  }
  return {cells:used.cells,bits:used.bits,lastPaid,dueNano:duePayment ?? 0n,
    accruedNano:ceilFee(accrued),annualRentNano:ceilFee(rate*year)};
}

// Read obligations from the same account cell as the balance. In particular,
// the Controller can spend a recovery reserve before the request settles.
function obligations(role,data,worker) {
  if (role==='controller') {
    data.loadAddress();
    data.loadRef(); // terms
    data.skip(64);
    const escrowNano = data.loadCoins();
    data.loadMaybeRef(); // requests
    data.skip(1);
    data.loadMaybeAddress();
    data.loadMaybeRef(); // permits
    data.skip(32);
    const recoveryNano = data.loadCoins();
    return {escrowNano,recoveryNano};
  }
  if (role!=='validator') return {};
  data.skip(96); // release, sequence
  const active = data.loadUint(8), reservedCells = data.loadUint(16);
  data.loadMaybeRef(); // jobs
  const authority = data.loadAddress(), slot = data.loadUint(8);
  if (worker && (slot!==worker.slot || !authority.equals(worker.parent))) throw Error('Unexpected Validator worker');
  data.skip(8);
  const workerEarmarkNano = data.loadCoins();
  const cleanupNano = BigInt(active)*20000000n;
  return {slot,active,reservedCells,cleanupNano,workerEarmarkNano};
}

// Unchanged accounts keep their storage counters. Updating the rent estimate
// needs the price schedule and time, not another account request.
function withCosts(info,cost) {
  const net = BigInt(info.balanceNano)-cost.dueNano-cost.accruedNano;
  const remaining = net-BigInt(info.cleanupNano??0);
  const workerEarmarkNano = BigInt(info.workerEarmarkNano??0);
  // Match Service.available: the floor is part of primary operating funds,
  // not a second liability. Rent can leave the earmark only partly backed.
  const spare = positive(remaining-40000000n);
  const workerPoolNano = workerEarmarkNano<spare ? workerEarmarkNano : spare;
  const free = remaining-workerPoolNano-BigInt(info.escrowNano??0)-BigInt(info.recoveryNano??0);
  const availableNano = positive(free);
  const coverageYears = cost.annualRentNano ? Number(availableNano*100n/cost.annualRentNano)/100 : null;
  return {...info,...cost,...(info.slot!=null?{workerPoolNano}:{}),availableNano,shortfallNano:positive(-free),coverageYears};
}

export function accountHealth(cell,address,role,schedule,now,worker,details) {
  if (address.workChain!==0 || cell.refs[0]?.isExotic) throw Error('Invalid basechain account');
  const slice = cell.beginParse();
  const {account,lastTransactionLt,lastTransactionHash} = loadShardAccount(slice);
  slice.endParse();
  if (!account) return {status:'missing'};
  if (!account.addr.equals(address)) throw Error('Unexpected monitoring account');
  const {state,balance} = account.storage;
  const balanceNano = balance.coins;
  if (state.type!=='active') return {status:state.type,balanceNano};
  const hash = state.state.code?.hash().toString('hex');
  if (!hash || !approvedService(role,hash) || (worker && hash!==worker.hash)) {
    throw Error('Unexpected '+role+' code hash');
  }
  const cost = storageCost(account.storageStats,schedule,now);
  if (details) details.data = state.state.data.toBoc().toString('base64');
  const lastHash = lastTransactionHash.toString(16).padStart(64,'0');
  return withCosts({status:'active',hash,lastTransactionLt,lastHash,balanceNano,
    ...obligations(role,state.state.data.beginParse(),worker)},cost);
}

// Pin all reads, including route discovery, to one masterchain block. This
// is an RPC snapshot, not an independent proof of the returned chain state.
export async function monitor(network,{fetcher=fetch,apiKey,wait=ms=>new Promise(resolve=>setTimeout(resolve,ms))}={}) {
  const {origin,testOnly} = tonNetwork(network);
  const format = address=>address.toString({testOnly,bounceable:false});
  let next = 0;
  async function read(path,params={}) {
    const post = path==='runGetMethod';
    const now = Date.now();
    const delay = next-now;
    if (delay>0) await wait(delay);
    next = Date.now()+(apiKey ? 110 : 1100);
    const url = new URL((path==='transactions' ? '/api/v3/' : '/api/v2/')+path,origin);
    if (!post) url.search = new URLSearchParams(params);
    const res = await fetcher(url,{redirect:'manual',signal:AbortSignal.timeout(15000),
      headers:{...(apiKey ? {'X-API-Key':apiKey} : {}),...(post ? {'Content-Type':'application/json'} : {})},
      ...(post ? {method:'POST',body:JSON.stringify(params)} : {})});
    if (!res.ok) throw Error(`Monitoring ${path} HTTP ${res.status}`);
    const reply = await res.json();
    if (path==='transactions') return reply;
    if (reply.ok!==true || !reply.result) throw Error('Monitoring unavailable: '+path);
    return reply.result;
  }
  const {last} = await read('getMasterchainInfo');
  const {workchain,shard,seqno} = last;
  if (workchain!==-1 || !Number.isSafeInteger(seqno) || seqno<=0) throw Error('Invalid masterchain block');
  const {id,gen_utime:time} = await read('getBlockHeader',{workchain,shard,seqno});
  if (id.seqno!==seqno || id.root_hash!==last.root_hash || !Number.isSafeInteger(time) || time<=0) {
    throw Error('Inconsistent monitoring block');
  }
  const {config} = await read('getConfigParam',{param:18,seqno});
  const schedule = prices(Cell.fromBase64(config.bytes));
  const rate = schedule.findLast(p=>p.since<=time);
  if (!rate) throw Error('Missing active storage price');
  const block = {network,seqno,time,rate};
  function reprice(info) {
    return withCosts(info,storageCost({used:{bits:BigInt(info.bits),cells:BigInt(info.cells)},
      lastPaid:info.lastPaid,duePayment:BigInt(info.dueNano)},schedule,time));
  }
  async function health(address,role,worker,details) {
    const {bytes} = await read('getShardAccountCell',{address:address.toRawString(),seqno});
    return accountHealth(Cell.fromBase64(bytes),address,role,schedule,time,worker,details);
  }
  async function getter(address,method,stack=[]) {
    const result = await read('runGetMethod',{address:address.toRawString(),method,stack,seqno});
    if (![0,1].includes(result.exit_code)) throw Error('Monitoring getter failed: '+method);
    return getterValues(result.stack);
  }
  async function capacity(address,known) {
    const validator = known ?? await health(address,'validator');
    const report = {block,address:format(address),health:validator};
    if (validator.status!=='active') return report;
    const [active,maxJobs,reservedCells,cellBudget,oldest,expires] = await getter(address,'get_capacity');
    const [slot,count,workerReserveNano,funded,retired] = await getter(address,'get_pool');
    if (count<0n || count>3n || slot!==BigInt(validator.slot) || workerReserveNano!==validator.workerEarmarkNano ||
        active!==BigInt(validator.active) || reservedCells!==BigInt(validator.reservedCells)) {
      throw Error('Inconsistent Validator snapshot');
    }
    const workers = [];
    for (let i=1n;i<=count;i++) {
      const [cell] = await getter(address,'get_worker',[['num',String(i)]]);
      const child = cell.beginParse().loadAddress();
      const worker = {slot:Number(i),parent:address,hash:validator.hash};
      workers.push({slot:i,address:format(child),funded:!!(funded & (1n<<(i-1n))),
        health:await health(child,'validator',worker)});
    }
    return {...report,slot,retired:retired!==0n,workerReserveNano,workers,active,maxJobs,reservedCells,cellBudget,
      oldestJob:oldest || null,expiresAt:expires ? new Date(Number(expires)*1000).toISOString() : null};
  }
  async function collectionStatus(address) {
    const accounts = {collection:await health(address,'collection')};
    const report = {block,address:format(address),health:accounts};
    if (accounts.collection.status!=='active') return report;
    const [issuer] = await getter(address,'get_mint_controller');
    const controller = issuer.beginParse().loadAddress();
    accounts.controller = await health(controller,'controller');
    report.controller = format(controller);
    if (accounts.controller.status!=='active') return report;
    const [route,admin,pricer,validator,collection,draining] = await getter(controller,'get_config');
    if (!collection.beginParse().loadAddress().equals(address)) throw Error('Controller for wrong collection');
    const pricing = pricer.beginParse().loadAddress(), primary = validator.beginParse().loadAddress();
    Object.assign(report,{route,admin:format(admin.beginParse().loadAddress()),draining:draining!==0n,
      pricing:format(pricing),validator:format(primary)});
    accounts.validator = await health(primary,'validator');
    if (accounts.validator.slot) throw Error('Expected primary Validator');
    accounts.pricing = await health(pricing,'pricing');
    if (accounts.pricing.status!=='active') return report;
    const [revision,treasury,mintFeeNano,paused,reserveNano,storageUnitNano,years,allocation,targets] = await getter(pricing,'get_quote');
    const [itemCodeCells] = await getter(address,'get_item_cells');
    const split = allocation.beginParse();
    const fundingNano = Object.fromEntries(['collection','controller','validator','workers','pricing','drawings','names']
      .map(key=>[key,split.loadCoins()]));
    return {...report,revision,treasury:format(treasury.beginParse().loadAddress()),mintFeeNano,
      reserveNano,storageUnitNano,years,itemCodeCells,fundingNano,targets:targets ? readTargets(targets) : null,paused:paused!==0n};
  }
  const history = (account,lt,limit)=>read('transactions',{
    account,start_lt:String(BigInt(lt)+1n),sort:'asc',limit:String(limit),
  });
  return {block,health,collectionStatus,capacity,history,getter,reprice};
}
