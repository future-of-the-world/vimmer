import { createReader } from '../chain/vimmers-reader.mjs';
import { preview } from './preview.mjs';
import { drawingId, render } from './art-engine.mjs';
import { artwork } from './drawing-store.mjs';

export default {
  fetch(request,env,context) {
    const config=VIMMER_TON_CONFIG;
    const namespace=config.network+':'+config.vimmersAddress;
    const read=config.controllerCodeHash ? async value=>{
      const id=value.toString(16).padStart(64,'0');
      const data=await artwork(env.DB,namespace,[id]);
      return data[id] ? Uint8Array.from(Buffer.from(data[id],'base64')) : null;
    } : createReader(config,{drawingId}).previewBytes;
    return preview(request,context,{
      cache:caches.default,namespace,read,render,
      matchesId:(bytes,id)=>Buffer.from(drawingId(bytes)).toString('hex')===id,
    });
  },
};
