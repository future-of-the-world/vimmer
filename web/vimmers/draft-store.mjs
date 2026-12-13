// Store binary drafts on this origin only, independently of wallet connections.
function run(mode, operation) {
  return new Promise((resolve, reject) => {
    const request = indexedDB.open('vimmers-drafts', 1);
    request.onupgradeneeded = () => request.result.createObjectStore('drawings', { keyPath: 'id' });
    request.onerror = () => reject(request.error);
    request.onsuccess = () => {
      const db = request.result;
      try {
        const tx = db.transaction('drawings', mode);
        const result = operation(tx.objectStore('drawings'));
        tx.oncomplete = () => { db.close(); resolve(result.result); };
        tx.onabort = () => { db.close(); reject(tx.error); };
      } catch (error) {
        db.close();
        reject(error);
      }
    };
  });
}

export const loadDrafts = () => run('readonly', store => store.getAll());
export const saveDraft = drawing => run('readwrite', store => store.put(drawing));
const updateDraft = (id, fields) => run('readwrite', store => {
  const request = store.get(id);
  request.onsuccess = () => {
    // A name edit in another tab must not recreate a discarded drawing.
    if (request.result) store.put({ ...request.result, ...fields });
  };
  return request;
});
export const renameDraft = (id, handle) => updateDraft(id, { handle });
export const saveMint = (id, mint) => updateDraft(id, { mint });
// Two tabs can review the same pending card. Only one may replace that attempt.
export async function reserveRetry(id, previous, next) {
  let reserved = false;
  await run('readwrite', store => {
    const request = store.get(id);
    request.onsuccess = () => {
      const current = request.result?.mint;
      if (!current || current.collection !== previous.collection || current.attempt !== previous.attempt ||
          current.address || current.submitted || current.validUntil > Date.now() / 1000) return;
      store.put({ ...request.result, mint: next });
      reserved = true;
    };
    return request;
  });
  return reserved;
}

export const deleteDraft = id => run('readwrite', store => store.delete(id));
