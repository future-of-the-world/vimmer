// Store binary drafts on this origin only, independently of wallet connections.
function run(mode, operation, database = 'vimmers-drafts') {
  return new Promise((resolve, reject) => {
    const request = indexedDB.open(database, 1);
    request.onupgradeneeded = () => request.result.createObjectStore('drawings', { keyPath: 'id' });
    request.onerror = () => reject(request.error);
    request.onsuccess = () => {
      const db = request.result;
      try {
        const tx = db.transaction('drawings', mode);
        const result = operation(tx.objectStore('drawings'));
        tx.oncomplete = () => {
          db.close();
          resolve(result.result);
        };
        tx.onabort = () => {
          db.close();
          reject(tx.error);
        };
      } catch (error) {
        db.close();
        reject(error);
      }
    };
  });
}

// A separate disposable database keeps cached drawings out of draft recovery.
export const drawingCache = {
  get: key => run('readonly', store => store.get(key), 'vimmers-drawings').then(row => row?.bytes),
  put: (id, bytes) => run('readwrite', store => store.put({ id, bytes }), 'vimmers-drawings'),
};

export const loadDrafts = () => run('readonly', store => store.getAll());
export const saveDraft = drawing => run('readwrite', store => store.put(drawing));
const updateDraft = (id, fields, allowed = () => true) =>
  run('readwrite', store => {
    const request = store.get(id);
    request.onsuccess = () => {
      // A name edit in another tab must not recreate a discarded drawing.
      if (request.result && allowed(request.result.mint)) store.put({ ...request.result, ...fields });
    };
    return request;
  });
export const renameDraft = (id, handle) => updateDraft(id, { handle });
// Delayed callbacks from a different tab cannot unlock a later payment.
export const saveMint = (id, mint, previous) =>
  updateDraft(
    id,
    { mint },
    current =>
      (current?.attempt === previous?.attempt || (mint?.attempt && current?.attempt === mint.attempt)) &&
      !(current?.submitted && mint?.state && !mint.submitted),
  );
// Reserve the first request as well as retries before opening TON Connect.
export async function reserveRetry(id, previous, next) {
  let reserved = false;
  await run('readwrite', store => {
    const request = store.get(id);
    request.onsuccess = () => {
      const current = request.result?.mint;
      if (!request.result) return;
      if (
        previous
          ? !current ||
            current.collection !== previous.collection ||
            current.attempt !== previous.attempt ||
            current.address ||
            current.submitted ||
            current.validUntil > Date.now() / 1000
          : !!current
      )
        return;
      store.put({ ...request.result, mint: next });
      reserved = true;
    };
    return request;
  });
  return reserved;
}

export const deleteDraft = id => run('readwrite', store => store.delete(id));
