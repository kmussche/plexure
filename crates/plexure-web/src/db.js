// The IndexedDB database in which the web UI keeps its state: entries of text by
// key. Its version is Plexure's schema version; any other version is discarded.

const NAME = "plexure";
const STORE = "entries";
let db;

function done(request) {
  return new Promise((resolve, reject) => {
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
  });
}

function open(version) {
  const request = indexedDB.open(NAME, version);
  request.onupgradeneeded = () => {
    const upgraded = request.result;
    for (const name of [...upgraded.objectStoreNames]) {
      upgraded.deleteObjectStore(name);
    }
    upgraded.createObjectStore(STORE);
  };
  return done(request);
}

export async function load(version) {
  try {
    db = await open(version);
  } catch (error) {
    // A newer version cannot be opened, only deleted.
    if (error.name !== "VersionError") throw error;
    await done(indexedDB.deleteDatabase(NAME));
    db = await open(version);
  }
  // Another tab, of another Plexure, wants to replace it.
  db.onversionchange = () => db.close();
  const store = db.transaction(STORE).objectStore(STORE);
  const [keys, values] = await Promise.all([done(store.getAllKeys()), done(store.getAll())]);
  return JSON.stringify(Object.fromEntries(keys.map((key, i) => [key, values[i]])));
}

export function save(keys, values) {
  const store = db.transaction(STORE, "readwrite").objectStore(STORE);
  keys.forEach((key, i) => store.put(values[i], key));
}
