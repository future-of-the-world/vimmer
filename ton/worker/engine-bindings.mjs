import { Address } from '@ton/core';
import { monitor } from '../chain/collection-monitor.mjs';
import { aggregate } from '../chain/activity.mjs';
import { tonNetwork } from '../protocol/network.mjs';

const encode=data=>JSON.stringify(data,(_,v)=>typeof v==='bigint'?String(v):v);

// Only the Durable Object has a provider. The same quota covers history,
// mint review, receipts and the pinned operational snapshot.
export function provider(config,apiKey,transport=fetch) {
  const {origin}=tonNetwork(config.network);
  let next=0;
  return async (url,options={})=>{
    const headers=new Headers(options.headers);
    if (apiKey && new URL(url).origin===origin) headers.set('X-API-Key',apiKey);
    for (let attempt=0;;attempt++) {
      const now=Date.now(),start=Math.max(next,now);
      if (start-now>12000) throw Error('Provider busy');
      next=start+(apiKey?110:1100);
      if (start>now) await new Promise(resolve=>setTimeout(resolve,start-now));
      const response=await transport(url,{...options,headers,redirect:'manual',signal:options.signal??AbortSignal.timeout(12000)});
      if (response.status!==429 || attempt>=2) return response;
      await response.body?.cancel();
      next=Math.max(next,Date.now()+1500*(attempt+1));
    }
  };
}

export function engineBindings(config,{DB,MONITOR},fetcher) {
  const {origin}=tonNetwork(config.network);
  const statement=([sql,args])=>args.length?DB.prepare(sql).bind(...args):DB.prepare(sql);
  async function index(path,params) {
    const response=await fetcher(origin+'/api/v3/'+path+'?'+params);
    if (!response.ok) throw Error(path+' HTTP '+response.status);
    const text=await response.text();
    if (text.length>32*1024*1024) throw Error('Oversized index response');
    return text;
  }
  let sample;
  return {async invoke(op,raw) {
    const args=JSON.parse(raw);
    switch(op) {
      case 'accounts': {
        const params=new URLSearchParams({include_boc:'true'});
        for (const address of args) params.append('address',address);
        return index('accountStates',params);
      }
      case 'history':return index('transactions',new URLSearchParams({account:args[0],start_lt:args[1],sort:'asc',limit:'100'}));
      case 'query':return encode((await statement(args).all()).results);
      case 'commit':await DB.batch(args.map(statement));return '';
      case 'latest': {
        const last=await MONITOR.prepare('SELECT scheduled FROM snapshots WHERE scope=? ORDER BY scheduled DESC LIMIT 1').bind(args).first();
        return String(last?.scheduled??0);
      }
      case 'sample': {
        const snapshot=await monitor(config.network,{fetcher,wait:async()=>{}});
        const report=await snapshot.collectionStatus(Address.parse(config.vimmersAddress));
        sample={snapshot,report};
        return encode(report);
      }
      case 'capacity': {
        const {snapshot,report}=sample;
        return encode(await snapshot.capacity(Address.parse(report.validator),report.health.validator));
      }
      case 'publish': {
        await MONITOR.prepare('INSERT OR IGNORE INTO snapshots(scope,scheduled,observed,seqno,data) VALUES(?,?,?,?,?)').bind(...args).run();
        await aggregate(MONITOR,{scope:args[0],...sample});
        return '';
      }
      default:throw Error('Unknown engine operation');
    }
  }};
}
