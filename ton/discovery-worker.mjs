import { Cell } from '@ton/core';
import { discovery, search, syncBudget } from './discovery.mjs';
import { capture, monitoringWindow } from './monitoring.mjs';

const index = discovery(VIMMER_TON_CONFIG,Cell.fromBase64(VIMMER_INITIALIZER));

export default {
  fetch(request,env,context) {
    return search(request,env,context,index.scope,caches.default);
  },
  scheduled(event,env,context) {
    if (event.cron==='*/15 * * * *') {
      context.waitUntil(capture(VIMMER_TON_CONFIG,env,event.scheduledTime,{
        nextWindow:time=>monitoringWindow(time,syncBudget),
      }));
    } else {
      context.waitUntil(index.sync(env));
    }
  },
};
