import * as engine from './vimmer_engine.js';
import { consumeEvent, dispatch } from './event-journal.mjs';
import { runCycle } from './collection-cycle.mjs';
import { initSync, interval_ms } from './vimmer_engine.js';
import wasm from './vimmer_engine_bg.wasm';
import { engineBindings, provider } from './engine-bindings.mjs';
import { drawingKey, drawingRequest, smallJson } from './drawing-store.mjs';
import { drawingId, render } from './drawing-renderer.mjs';
import { mintRequest } from './mint-request.mjs';

const config = VIMMER_TON_CONFIG;
const scope = config.network + ':' + config.vimmersAddress;
const unavailable = () =>
  new Response(null, { status: 503, headers: { 'Cache-Control': 'no-store', 'Retry-After': '5' } });

let initialized;
export class CollectionSync {
  constructor(ctx, env) {
    if (!initialized) initialized = initSync({ module: wasm });
    this.ctx = ctx;
    this.env = env;
    this.fetcher = provider(config, env.TONCENTER_API_KEY);
    this.hints = new Map();
    this.running = new Set();
  }
  async fetch(request) {
    const body = await smallJson(request);
    // Deployment arms the first alarm. Repeated wake-ups cannot move an
    // existing alarm, and no read endpoint needs a reference to this object.
    if ((await this.ctx.storage.getAlarm()) === null) await this.ctx.storage.setAlarm(Date.now() + 1);
    if (body?.operation === 'wake') return new Response(null, { status: 204 });
    if (body?.operation === 'hint' && drawingKey(body.id)) {
      // Hints only accelerate the next read. An eviction cannot lose a mint:
      // successful registrations are recovered from the permanent collection.
      if (this.hints.size < 100 && !this.hints.has(body.id)) this.hints.set(body.id, Date.now() + 60000);
      return Response.json(null);
    }
    return new Response(null, { status: 400 });
  }
  // Independent lanes share the same provider budget. The persistent cursors
  // and outbox, not these in-memory guards, recover work after eviction.
  schedule(name, run) {
    if (this.running.has(name)) return;
    this.running.add(name);
    this.ctx.waitUntil(
      run()
        .catch(error => console.error('[' + name + ']', String(error)))
        .finally(() => this.running.delete(name)),
    );
  }
  async alarm() {
    const start = Date.now();
    // Recovery alarm if the isolate terminates before the regular reschedule.
    await this.ctx.storage.setAlarm(start + 60000);
    for (const [id, expiry] of this.hints) if (expiry <= start) this.hints.delete(id);
    const hints = [...this.hints.keys()].slice(0, 24);
    const io = engineBindings(config, this.env, this.fetcher, engine, drawingId, render);
    this.schedule('maintenance', io.maintenance);
    this.schedule('receipts', async () => {
      for (let i = 0; i < 6; i++) if ((await io.deliveries()) < 100) break;
    });
    let more = false;
    try {
      more = await runCycle(config, this.env.DB, io, engine, hints, start);
      for (const id of hints) {
        const expiry = this.hints.get(id);
        this.hints.delete(id);
        this.hints.set(id, expiry);
      }
    } catch (error) {
      console.error('[collection]', String(error));
    } finally {
      this.schedule('activity', io.activity);
      for (const lane of ['publication', 'payments']) this.schedule(lane, () => dispatch(this.env, lane));
      await this.ctx.storage.setAlarm(Date.now() + (more ? 250 : interval_ms()));
    }
  }
}

export default {
  async queue(batch, env) {
    for (const message of batch.messages) {
      try {
        await consumeEvent(env, config, message.body, drawingId, render);
        message.ack();
      } catch (error) {
        console.error('[queue]', String(error));
        message.retry({ delaySeconds: 15 });
      }
    }
  },
  async fetch(request, env, _context) {
    const { pathname } = new URL(request.url);
    const writer = () => env.COLLECTION_SYNC.get(env.COLLECTION_SYNC.idFromName(scope));
    try {
      if (!initialized) initialized = initSync({ module: wasm });
      if (pathname === '/api/mint') {
        if (request.method !== 'POST') return new Response(null, { status: 405 });
        if (!request.headers.get('Content-Type')?.startsWith('application/json'))
          return new Response(null, { status: 400 });
        const key = request.headers.get('CF-Connecting-IP') || 'unknown';
        if (!(await env.DRAWING_LIMIT.limit({ key })).success) return new Response(null, { status: 429 });
        const body = await smallJson(request);
        if (body?.operation === 'wake' || body?.operation === 'hint')
          return await writer().fetch(request.url, {
            method: 'POST',
            headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify(body),
          });
        return await mintRequest(config, env.DB, body);
      }
      if (pathname.startsWith('/api/')) return await drawingRequest(request, env, scope, engine);
      return env.ASSETS.fetch(request);
    } catch (error) {
      console.error('[engine]', String(error));
      return unavailable();
    }
  },
};
