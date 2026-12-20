import { Cell } from '@ton/core';
import { aggregate } from './activity.mjs';
import { status } from './status.mjs';
import { discovery, search, syncBudget } from './discovery.mjs';
import { capture, monitoringWindow } from './monitoring.mjs';

const index = discovery(VIMMER_TON_CONFIG,Cell.fromBase64(VIMMER_INITIALIZER));

export default {
  fetch(request,env,context) {
    if (new URL(request.url).pathname==='/api/status') return status(request,env,context,index.scope,caches.default);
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
