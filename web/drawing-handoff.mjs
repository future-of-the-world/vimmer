// Drawing data stays in a one-shot channel between the opening tab and its new tab.
const channel = 'vimmer-drawing/1';
const timeoutMs = 15000;
const maxVmaBytes = 256 * 1024; // Matches the browser drawing limit in vimmer-script.
const maxScriptLength = 1024 * 1024;
const local = ['127.0.0.1', 'localhost'].includes(location.hostname);

export const canvasSite = local ? location.origin : 'https://vimmer.dev';
export const galleryPage = new URL(local ? '/vimmers' : '/', local ? location.origin : 'https://vimmers.dev');

function valid(drawing) {
  switch (drawing?.kind) {
    case 'vms': return typeof drawing.data === 'string' && drawing.data.length > 0 && drawing.data.length <= maxScriptLength;
    case 'vma': return drawing.data instanceof ArrayBuffer && drawing.data.byteLength > 0 && drawing.data.byteLength <= maxVmaBytes;
    default: return false;
  }
}

// The edit port can only return to the page that offered it, never a later navigation.
function offerEdit(port, onEdit) {
  const close = () => {
    port.close();
    window.removeEventListener('pagehide', close);
  };
  window.addEventListener('pagehide', close, { once: true });
  port.onmessage = ({ data }) => {
    if (data === 'edit') {
      onEdit();
      port.postMessage('editing');
      close();
    } else if (data === 'done') {
      close();
    }
  };
  return close;
}

function acceptEdit(port, parent) {
  let cancel;
  const close = () => {
    cancel?.();
    port.postMessage('done');
    port.close();
    window.removeEventListener('pagehide', close);
  };
  window.addEventListener('pagehide', close, { once: true });
  const resume = async () => {
    if (parent.closed) return false;
    const editing = await new Promise(resolve => {
      const finish = ready => {
        clearTimeout(timer);
        port.onmessage = null;
        cancel = undefined;
        resolve(ready);
      };
      cancel = () => finish(false);
      const timer = setTimeout(cancel, 3000);
      port.onmessage = ({ data }) => { if (data === 'editing') finish(true); };
      port.postMessage('edit');
    });
    if (!editing || parent.closed) return false;
    parent.focus();
    return true;
  };
  return { resume, close };
}

// Call directly from the user gesture, before loading or converting a drawing.
export async function sendDrawing(url, prepare, { onEdit } = {}) {
  const target = window.open(url.href, '_blank');
  if (!target) throw new Error('Allow pop-ups to open this drawing.');
  let closeEditor;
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
          const transfer = drawing.kind === 'vma' ? [payload] : [];
          if (onEdit) {
            const editor = new MessageChannel();
            closeEditor = offerEdit(editor.port1, onEdit);
            transfer.push(editor.port2);
          }
          target.postMessage({ channel, type: 'drawing', drawing: { kind: drawing.kind, data: payload } },
            origin, transfer);
          sent = true;
        } catch (error) {
          finish(error);
        }
      }
      window.addEventListener('message', onMessage);
    });
  } catch (error) {
    closeEditor?.();
    target.close();
    throw error;
  }
}

export function receiveDrawing(origin, kinds, { allowEdit = false } = {}) {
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
      const [port] = event.ports;
      const editor = allowEdit && port ? acceptEdit(port, parent) : null;
      if (!editor) port?.close();
      parent.postMessage({ channel, type: 'received' }, origin);
      finish({ ...data.drawing, editor });
    }
    window.addEventListener('message', onMessage);
    parent.postMessage({ channel, type: 'ready' }, origin);
  });
}
