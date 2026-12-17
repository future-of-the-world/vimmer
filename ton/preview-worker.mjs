import { createReader } from './vimmers-reader.mjs';
import { preview } from './preview.mjs';
import { initSync, webp } from './vimmer_webp.js';
import wasm from './vimmer_webp_bg.wasm';

export default {
  fetch(request, env, context) {
    if (!new URL(request.url).pathname.startsWith('/preview/')) return env.ASSETS.fetch(request);
    return preview(request, context, {
      cache: caches.default,
      namespace: VIMMER_TON_CONFIG.network + ':' + VIMMER_TON_CONFIG.vimmersAddress,
      read: id => createReader(VIMMER_TON_CONFIG).previewBytes(id),
      render(bytes) {
        initSync({ module: wasm });
        return webp(bytes);
      },
    });
  },
};
