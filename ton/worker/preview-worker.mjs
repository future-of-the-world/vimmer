import { createReader } from '../chain/vimmers-reader.mjs';
import { preview } from './preview.mjs';
import { drawingId, render } from './art-engine.mjs';
import { reads } from './drawing-store.mjs';
import { initSync, read_collection } from './vimmer_engine.js';
import module from './vimmer_engine_bg.wasm';
// biome-ignore lint/correctness/noUnusedVariables: The ??= guard reads the cached initialization state.
let engine;

export default {
  fetch(request, env, context) {
    const config = VIMMER_TON_CONFIG;
    const namespace = config.network + ':' + config.vimmersAddress;
    const read = config.controllerCodeHash
      ? async value => {
          const id = value.toString(16).padStart(64, '0');
          engine ??= initSync({ module });
          const data = JSON.parse(await read_collection(reads(env), namespace, 'artwork', JSON.stringify([id])));
          return data[id] ? Uint8Array.from(Buffer.from(data[id], 'base64')) : null;
        }
      : createReader(config, { drawingId }).previewBytes;
    return preview(request, context, {
      cache: caches.default,
      namespace,
      read,
      render,
      matchesId: (bytes, id) => Buffer.from(drawingId(bytes)).toString('hex') === id,
    });
  },
};
