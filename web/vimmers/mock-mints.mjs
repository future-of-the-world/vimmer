// Store binary mock mints on this origin only, independently of wallet connections.
function run(mode, operation) {
  return new Promise((resolve, reject) => {
    const request = indexedDB.open('vimmers-mock-mints', 1);
    request.onupgradeneeded = () => request.result.createObjectStore('drawings', { autoIncrement: true });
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

export const loadMockMints = () => run('readonly', store => store.getAll());
export const saveMockMint = drawing => run('readwrite', store => store.add(drawing));
