import { Address, Cell } from '@ton/core';
import { approvedService } from '../protocol/contract-releases.mjs';
import { transactionHash, verifiedPage } from './history-page.mjs';

const shares = ['treasury','collection','controller','validator','workers','pricing','drawings','names'];
const amounts = ['revenue','refunds',...shares];
const counts = ['registered','admitted','settled','refunded','declined'];
const emptyTotals = () => Object.fromEntries([...counts.map(k=>[k,0]),...amounts.map(k=>[k,'0'])]);
function add(total,delta) {
  for (const k of counts) total[k]+=delta[k];
  for (const k of amounts) total[k]=String(BigInt(total[k])+BigInt(delta[k]));
}

function message(m,op) {
  if (!m || (m.opcode!=null && Number(m.opcode)!==op)) return;
  const s = Cell.fromBase64(m.message_content.body).beginParse();
  if (s.remainingBits>=32 && s.loadUint(32)===op) return s;
  if (m.opcode!=null) throw Error('Inconsistent activity message');
}

// Count effects, not intents. Issued also acknowledges replays; the original
// registration alone includes the owner. Minted is optional on untagged mints.
function classify(role,tx,controllers,discover) {
  if (tx.description?.aborted) return;
  const input = tx.in_msg, out = tx.out_msgs;
  if (tx.description?.aborted!==false || !Array.isArray(out)) throw Error('Incomplete activity transaction');
  // TON Center reports an account's state only around a block: before its
  // first transaction there and after its last. Within a block the code is
  // one of those states, so every reported state must be an approved service.
  const before = tx.account_state_before, after = tx.account_state_after;
  for (const state of [before,after]) {
    if (state?.account_status!=='active') continue;
    if (!approvedService(role,transactionHash(state.code_hash))) throw Error('Unexpected historical '+role+' code');
  }
  const event = emptyTotals();
  if (role==='collection') {
    const authorize = message(input,0x4354524c);
    const handover = message(input,0x47524345);
    if (authorize) discover('controller',authorize.loadAddress());
    if (handover) {
      handover.skip(64);
      handover.loadAddress();
      discover('controller',handover.loadAddress());
    }
    for (const m of out) {
      const issued = message(m,0x444f4e49);
      const pages = issued?.skip(320).loadMaybeRef()?.beginParse();
      if (!pages) continue;
      pages.loadAddress();
      pages.loadAddress();
      if (pages.loadMaybeAddress()) event.registered++;
    }
  } else if (role==='controller') {
    const change = message(input,0x50524953);
    if (change) discover('pricing',change.loadAddress());
    if (out.some(m=>message(m,0x43484b21))) {
      event.admitted++;
      discover('pricing',Address.parse(input.source));
    }
    for (const m of out) {
      if (!message(m,0x52454a32)) continue;
      if (typeof m.value!=='string' || !/^\d+$/.test(m.value)) throw Error('Missing refund value');
      event.refunded++;
      event.refunds = m.value;
    }
    const distribution = message(input,0x53504c54);
    if (distribution) {
      // A late duplicate can return gas but cannot delete the request again.
      // Alone in its block, its unchanged data shows it; between other
      // transactions only the missing payouts do: a duplicate sends nothing
      // but the payer's refund, while a settlement pays the shares.
      distribution.skip(64);
      const payer = distribution.loadAddress();
      const known = before?.account_status==='active' && after?.account_status==='active' && before.data_hash && after.data_hash;
      if (known ? transactionHash(before.data_hash)===transactionHash(after.data_hash)
        : !out.some(m=>m.opcode!=null || !Address.parse(m.destination).equals(payer))) return;
      const split = distribution.loadRef().beginParse();
      let revenue = 0n;
      for (const key of shares) {
        const value = split.loadCoins();
        revenue+=value;
        event[key]=String(value);
      }
      split.endParse();
      event.settled++;
      event.revenue=String(revenue);
    }
  } else if (out.some(m=>message(m,0x4d464149))) {
    // Pricing may serve several Collections. A returned handoff comes back
    // from the Controller; a stale tagged quote names it in the request.
    const dest = input.bounced ? Address.parse(input.source) : message(input,0x514d494e)?.skip(128).loadAddress();
    if (dest && controllers.has(dest.toRawString())) event.declined++;
  }
  if (counts.some(k=>event[k])) return event;
}

const limit = 250;
const dayStart = time=>time-time%86400;

// Replay contiguous account chains to their pinned heads. Keep old service
// cursors after rotation so delayed settlements still appear on their UTC day.
export async function aggregate(db,{scope,snapshot,report}) {
  const {time} = snapshot.block;
  const saved = await db.prepare('SELECT revision,state FROM activity WHERE scope=?').bind(scope).first();
  const revision = saved?.revision ?? 0;
  const state = revision ? JSON.parse(saved.state) : {streams:[],totals:emptyTotals()};
  if (state.published?.through>=time) return;
  const streams = state.streams;
  function discover(role,address) {
    const key = address.toRawString();
    if (!streams.some(s=>s.address===key)) streams.push({role,address:key,lt:'0',hash:'0'.repeat(64)});
  }
  const known = new Map();
  for (const role of ['collection','controller','pricing']) {
    const value = role==='collection' ? report.address : report[role];
    if (!value || report.health[role]?.status!=='active') throw Error('Inactive monitoring route');
    const address = Address.parse(value);
    known.set(address.toRawString(),report.health[role]);
    discover(role,address);
  }
  const changes = new Map(),controllers = new Set();
  const deadline = Date.now()+480000;
  let pages = 0;
  state.complete = true;
  for (const role of ['collection','controller','pricing']) {
    for (const stream of streams) {
      if (stream.role!==role) continue;
      const account = Address.parse(stream.address);
      const info = known.get(stream.address) ?? await snapshot.health(account,role);
      if (info.status!=='active') throw Error('Missing historical '+role);
      if (role==='controller') {
        controllers.add(stream.address);
        if (!known.has(stream.address) && stream.lt==='0') {
          const terms = await snapshot.getter(account,'get_config');
          if (!terms[4].beginParse().loadAddress().equals(Address.parse(report.address))) throw Error('Wrong historical Collection');
          discover('pricing',terms[2].beginParse().loadAddress());
        }
      }
      const head = BigInt(info.lastTransactionLt);
      if (BigInt(stream.lt)>head) throw Error('Activity head regressed');
      while (BigInt(stream.lt)<head) {
        if (pages++>=50 || changes.size>=250 || Date.now()>=deadline) { state.complete=false; break; }
        const result = await snapshot.history(stream.address,stream.lt,limit);
        const {finalized} = verifiedPage(result,account,stream,limit);
        if (!finalized.length) { state.complete=false; break; }
        for (const tx of finalized) {
          if (BigInt(tx.lt)>head || !Number.isSafeInteger(tx.now) || tx.now>time) throw Error('Inconsistent activity head');
          const delta = classify(role,tx,controllers,discover);
          if (delta) {
            const day = dayStart(tx.now);
            if (!changes.has(day)) changes.set(day,emptyTotals());
            add(changes.get(day),delta);
            add(state.totals,delta);
          }
          stream.lt = tx.lt;
          stream.hash = transactionHash(tx.hash);
          if (BigInt(tx.lt)===head) break;
        }
      }
      if (BigInt(stream.lt)===head && stream.hash!==info.lastHash) throw Error('Activity head mismatch');
    }
    if (!state.complete) break;
  }
  // A concurrent poll can only win once. Guard the daily updates with the
  // same revision as the cursor update, all in one D1 transaction.
  if (!saved) await db.prepare("INSERT OR IGNORE INTO activity VALUES(?,0,'{}')").bind(scope).run();
  const writes = [];
  for (const [day,delta] of changes) {
    const row = await db.prepare('SELECT totals FROM daily WHERE scope=? AND day=?').bind(scope,day).first();
    const totals = row ? JSON.parse(row.totals) : emptyTotals();
    add(totals,delta);
    changes.set(day,totals);
    writes.push(db.prepare(`INSERT INTO daily SELECT scope,?,? FROM activity WHERE scope=? AND revision=?
      ON CONFLICT(scope,day) DO UPDATE SET totals=excluded.totals`).bind(day,JSON.stringify(totals),scope,revision));
  }
  // Publish the rolling window only after every role reaches the same block.
  // While rebuilding, the prior publication stays intact for public readers.
  if (state.complete) {
    const last = dayStart(time);
    const rows = await db.prepare('SELECT day,totals FROM daily WHERE scope=? AND day BETWEEN ? AND ?')
      .bind(scope,last-29*86400,last).all();
    for (const row of rows.results) if (!changes.has(row.day)) changes.set(row.day,JSON.parse(row.totals));
    const days = Array.from({length:30},(_,i)=>{
      const day = last-(29-i)*86400;
      const {registered,settled,refunded,revenue} = changes.get(day) ?? emptyTotals();
      return {day,registered,settled,refunded,revenue};
    });
    state.published = {through:time,totals:state.totals,days};
  }
  writes.push(db.prepare('UPDATE activity SET state=?,revision=revision+1 WHERE scope=? AND revision=?')
    .bind(JSON.stringify(state),scope,revision));
  await db.batch(writes);
}
