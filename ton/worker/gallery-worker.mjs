import { drawingId } from './art-engine.mjs';
import { Cell } from '@ton/core';
import { aggregate } from '../chain/activity.mjs';
import { status } from '../chain/status.mjs';
import { discovery, search, store, syncBudget } from '../chain/discovery.mjs';
import { capture, monitoringWindow } from '../chain/monitoring.mjs';
import { createReader } from '../chain/vimmers-reader.mjs';

const index = discovery(VIMMER_TON_CONFIG,Cell.fromBase64(VIMMER_INITIALIZER));
const reader = createReader(VIMMER_TON_CONFIG,{drawingId});

export default {
  fetch(request,env,context) {
    const {pathname} = new URL(request.url);
    if (pathname==='/api/status') return status(request,env,context,index.scope,caches.default);
    if (pathname.startsWith('/api/drawings/')) return store(request,env,reader,index.scope);
    return search(request,env,context,index.scope,caches.default);
  },
  scheduled(event,env,context) {
    if (event.cron==='*/15 * * * *') {
      context.waitUntil(capture(VIMMER_TON_CONFIG,env,event.scheduledTime,{
        nextWindow:time=>monitoringWindow(time,syncBudget),
      }).then(sample=>aggregate(env.MONITOR,sample)));
    } else {
      context.waitUntil(index.sync(env));
    }
  },
};
