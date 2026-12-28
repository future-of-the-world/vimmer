import { Address } from '@ton/core';
import { monitor } from './collection-monitor.mjs';
import { collectionAddress, tonNetwork } from '../protocol/network.mjs';

// Both crons use the same RPC quota. Prefer the tail of each minute, leaving
// a public-tier request interval on either side of discovery's catch-up budget.
export function monitoringWindow(time,syncBudget) {
  const minute = time-time%60000;
  const start = minute+syncBudget+1100;
  if (time<start) return start;
  return time>minute+58900 ? start+60000 : time;
}

export async function capture(config,{MONITOR,TONCENTER_API_KEY},scheduledTime,options) {
  const collection = collectionAddress(config.vimmersAddress,tonNetwork(config.network));
  const scope = config.network+':'+collection.toRawString();
  const scheduled = Math.floor(scheduledTime/1000);
  const snapshot = await monitor(config.network,{...options,apiKey:TONCENTER_API_KEY});
  const {time,seqno,rate} = snapshot.block;
  const report = await snapshot.collectionStatus(collection);
  const {controller,pricing,validator,route,revision,mintFeeNano,paused,draining,health} = report;
  // Store only infrastructure facts, not wallet identities or raw account data.
  const data = {rate,controller,pricing,validator,route,revision,mintFeeNano,paused,draining,health};
  if (health.validator?.status==='active') {
    const {workers,maxJobs,cellBudget,retired} = await snapshot.capacity(Address.parse(validator),health.validator);
    Object.assign(data,{workers,maxJobs,cellBudget,retired});
  }

  // Never publish a partial read. Duplicate deliveries of a cron event keep
  // the first complete result. Preserve exact nanounits beyond JS safe integers.
  const json = JSON.stringify(data,(_,v)=>typeof v==='bigint' ? String(v) : v);
  await MONITOR.prepare(`INSERT INTO snapshots(scope,scheduled,observed,seqno,data)
    VALUES(?,?,?,?,?) ON CONFLICT(scope,scheduled) DO NOTHING`)
    .bind(scope,scheduled,time,seqno,json).run();
  return {scope,snapshot,report};
}
