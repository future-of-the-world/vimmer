import { createReader } from '../chain/vimmers-reader.mjs';
import { preview } from './preview.mjs';
import { drawingId, render } from './drawing-renderer.mjs';

export default {
  fetch(request, _env, context) {
    const config = VIMMER_TON_CONFIG;
    const namespace = config.network + ':' + config.vimmersAddress;
    const read = createReader(config, { drawingId }).previewBytes;
    return preview(request, context, {
      cache: caches.default,
      namespace,
      read,
      render,
      matchesId: (bytes, id) => Buffer.from(drawingId(bytes)).toString('hex') === id,
    });
  },
};
