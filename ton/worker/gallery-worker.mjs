import { initSync,interval_ms,synchronize_collection,monitor_collection } from './vimmer_engine.js';
import wasm from './vimmer_engine_bg.wasm';
import { engineBindings,provider } from './engine-bindings.mjs';
import { drawingKey,drawingRequest,smallJson } from './drawing-store.mjs';
import { mintRequest } from './mint-request.mjs';
import { status } from '../chain/status.mjs';

const config=VIMMER_TON_CONFIG;
const scope=config.network+':'+config.vimmersAddress;
const monitoring='engine:'+scope;
const unavailable=()=>new Response(null,{status:503,headers:{'Cache-Control':'no-store','Retry-After':'5'}});

let initialized;
export class CollectionSync {
  constructor(ctx,env) {
    if (!initialized) initialized=initSync({module:wasm});
    this.ctx=ctx;
    this.env=env;
    this.fetcher=provider(config,env.TONCENTER_API_KEY);
    this.hints=new Map();
    this.after='';
    this.nextMonitor=0;
  }
  async fetch(request) {
    if (await this.ctx.storage.getAlarm()===null) await this.ctx.storage.setAlarm(Date.now()+1);
    if (request.method==='GET') return new Response(null,{status:204});
    const body=await smallJson(request);
    if (body?.operation==='hint' && drawingKey(body.id)) {
      // Hints only accelerate the next read. An eviction cannot lose a mint:
      // successful registrations are recovered from the permanent collection.
      if (this.hints.size<100 && !this.hints.has(body.id)) this.hints.set(body.id,Date.now()+60000);
      return Response.json(null);
    }
    return mintRequest(config,this.env,this.fetcher,body);
  }
  async alarm() {
    const start=Date.now();
    const now=Math.floor(start/1000);
    // Arm before network work so provider errors cannot terminate the loop.
    await this.ctx.storage.setAlarm(start+interval_ms());
    for (const [id,expiry] of this.hints) if (expiry<=start) this.hints.delete(id);
    const hints=[...this.hints.keys()].slice(0,24);
    const io=engineBindings(config,this.env,this.fetcher);
    try {
      this.after=await synchronize_collection(io,JSON.stringify(config),now,this.after,JSON.stringify(hints));
      for (const id of hints) {
        const expiry=this.hints.get(id);
        this.hints.delete(id);
        this.hints.set(id,expiry);
      }
    } catch (error) {console.error('[collection]',String(error));}
    if (now>=this.nextMonitor) {
      this.nextMonitor=now+900-now%900;
      this.ctx.waitUntil(monitor_collection(engineBindings(config,this.env,this.fetcher),monitoring,now)
        .catch(error=>{this.nextMonitor=now+60;console.error('[monitor]',String(error));}));
    }
  }
}

export default {
  async fetch(request,env,context) {
    const {pathname}=new URL(request.url);
    const writer=()=>env.COLLECTION_SYNC.get(env.COLLECTION_SYNC.idFromName(scope));
    try {
      if (pathname==='/api/status') {
        // Bootstrap on deployment verification and repair a missing alarm.
        // Status itself always reads D1, never the upstream provider.
        const response=await status(request,env,context,monitoring,caches.default);
        if (response.status===503 || (response.ok && (await response.clone().json()).observed<Date.now()/1000-1800))
          context.waitUntil(writer().fetch('https://engine/wake'));
        return response;
      }
      if (pathname==='/api/mint') {
        if (request.method!=='POST') return new Response(null,{status:405});
        if (!request.headers.get('Content-Type')?.startsWith('application/json')) return new Response(null,{status:400});
        const key=request.headers.get('CF-Connecting-IP')||'unknown';
        if (!(await env.DRAWING_LIMIT.limit({key})).success) return new Response(null,{status:429});
        return await writer().fetch(request);
      }
      if (pathname.startsWith('/api/')) return await drawingRequest(request,env,scope);
      return env.ASSETS.fetch(request);
    } catch (error) {
      console.error('[engine]',String(error));
      return unavailable();
    }
  },
};
