// Drawing data stays in a one-shot channel between the opening tab and its new tab.
// The build replaces the origin tokens with the sibling sites of its environment.
const channel = 'vimmer-drawing/1';
const timeoutMs = 15000;
const maxVmaBytes = 256 * 1024; // Matches the browser drawing limit in vimmer-script.
const maxScriptLength = 1024 * 1024;
const local = ['127.0.0.1', 'localhost'].includes(location.hostname);

export const canvasSite = local ? location.origin : '__VIMMER_SITE_ORIGIN__';
export const galleryPage = new URL(local ? '/vimmers' : '/', local ? location.origin : '__VIMMER_GALLERY_ORIGIN__');

function valid(drawing) {
  switch (drawing?.kind) {
    case 'vms': return typeof drawing.data === 'string' && drawing.data.length > 0 && drawing.data.length <= maxScriptLength;
    case 'vma': return drawing.data instanceof ArrayBuffer && drawing.data.byteLength > 0 && drawing.data.byteLength <= maxVmaBytes;
    default: return false;
  }
}

// Call directly from the user gesture, before loading or converting a drawing.
export async function sendDrawing(url, prepare) {
  const target = window.open(url.href, '_blank');
  if (!target) throw new Error('Allow pop-ups to open this drawing.');
  try {
    await new Promise((resolve, reject) => {
      let preparing = false, sent = false, stopped = false;
      const finish = error => {
        stopped = true;
        clearTimeout(timer);
        window.removeEventListener('message', onMessage);
        if (error) reject(error);
        else resolve();
      };
      const timer = setTimeout(() => finish(new Error('The drawing handoff timed out. Try opening it again.')), timeoutMs);
      async function onMessage({ source, origin, data }) {
        if (source !== target || origin !== url.origin || data?.channel !== channel) return;
        if (data.type === 'received' && sent) return finish();
        if (data.type !== 'ready' || preparing) return;
        preparing = true;
        try {
          const drawing = await prepare();
          if (stopped) return;
          if (!valid(drawing)) throw new Error('The drawing is empty or too large to open.');
          // Transfer a copy; the sender still owns its export or gallery item.
          const payload = drawing.kind === 'vma' ? drawing.data.slice(0) : drawing.data;
          target.postMessage({ channel, type: 'drawing', drawing: { kind: drawing.kind, data: payload } },
            origin, drawing.kind === 'vma' ? [payload] : []);
          sent = true;
        } catch (error) {
          finish(error);
        }
      }
      window.addEventListener('message', onMessage);
    });
  } catch (error) {
    target.close();
    throw error;
  }
}

export function receiveDrawing(origin, kinds) {
  const parent = window.opener;
  if (!parent) return Promise.resolve(null);
  return new Promise(resolve => {
    const finish = value => {
      clearTimeout(timer);
      window.removeEventListener('message', onMessage);
      window.opener = null;
      resolve(value);
    };
    const timer = setTimeout(() => finish(null), timeoutMs);
    function onMessage(event) {
      const { source, data } = event;
      if (source !== parent || event.origin !== origin || data?.channel !== channel || data.type !== 'drawing') return;
      if (!valid(data.drawing) || !kinds.includes(data.drawing.kind)) return;
      parent.postMessage({ channel, type: 'received' }, origin);
      finish(data.drawing);
    }
    window.addEventListener('message', onMessage);
    parent.postMessage({ channel, type: 'ready' }, origin);
  });
}
