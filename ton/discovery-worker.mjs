import { Cell } from '@ton/core';
import { discovery, search } from './discovery.mjs';

const index = discovery(VIMMER_TON_CONFIG,Cell.fromBase64(VIMMER_INITIALIZER));

export default {
  fetch(request,env,context) {
    return search(request,env,context,index.scope,caches.default);
  },
  scheduled(_event,env,context) {
    context.waitUntil(index.sync(env));
  },
};
