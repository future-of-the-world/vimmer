import { createReader } from '../chain/vimmers-reader.mjs';
import { preview } from './preview.mjs';
import { initSync, webp } from './vimmer_webp.js';
import wasm from './vimmer_webp_bg.wasm';

// One module per isolate: compiling the renderer on every request dominated
// the Worker's CPU time.
let renderer;
function render(bytes) {
  renderer ??= initSync({ module: wasm });
  return webp(bytes);
}
const key = value => Buffer.from(value.toString(16).padStart(64,'0'),'hex');

export default {
  fetch(request, env, context) {
    const { DB } = env;
    return preview(request, context, {
      cache: caches.default,
      namespace: VIMMER_TON_CONFIG.network + ':' + VIMMER_TON_CONFIG.vimmersAddress,
      // Stored bytes entered through a verified chain read; the preview checks their hash again.
      load: async value => {
        const row = await DB.prepare('SELECT bytes FROM drawing_bytes WHERE id=?').bind(key(value)).first();
        return row ? new Uint8Array(row.bytes) : null;
      },
      save: (value, bytes) => DB.prepare('INSERT OR IGNORE INTO drawing_bytes VALUES(?,?)').bind(key(value),Buffer.from(bytes)).run(),
      read: value => createReader(VIMMER_TON_CONFIG).previewBytes(value),
      render,
    });
  },
};
