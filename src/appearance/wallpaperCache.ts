// The local appearance record chooses the wallpaper. IndexedDB holds only
// re-encoded JPEG pixels too large to keep inline, never source files or paths.
const storeName = "jpeg";
const maxBytes = 56 * 1024 * 1024;

async function access<T>(mode: IDBTransactionMode, run: (store: IDBObjectStore) => IDBRequest<T>) {
  const db = await new Promise<IDBDatabase>((resolve, reject) => {
    const request = indexedDB.open("zc-wallpaper-cache", 1);
    request.onupgradeneeded = () => request.result.createObjectStore(storeName);
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
  });
  try {
    return await new Promise<T>((resolve, reject) => {
      const transaction = db.transaction(storeName, mode);
      const request = run(transaction.objectStore(storeName));
      transaction.oncomplete = () => resolve(request.result);
      transaction.onabort = () => reject(transaction.error);
    });
  } finally {
    db.close();
  }
}

export async function cacheWallpaper(blob: Blob) {
  if (blob.type !== "image/jpeg" || blob.size > maxBytes) throw Error("Wallpaper too large");
  const key = crypto.randomUUID();
  await access("readwrite", store => store.put(blob, key));
  return key;
}

export async function cachedWallpaper(key: string) {
  const blob: unknown = await access("readonly", store => store.get(key));
  if (!(blob instanceof Blob) || blob.type !== "image/jpeg" || blob.size > maxBytes) throw Error("Missing wallpaper");
  const header = new Uint8Array(await blob.slice(0, 2).arrayBuffer());
  if (header[0] !== 255 || header[1] !== 216) throw Error("Invalid JPEG");
  return blob;
}

export async function discardWallpaper(key: string) {
  await access("readwrite", store => store.delete(key));
}
