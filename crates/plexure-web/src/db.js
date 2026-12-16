// The IndexedDB database in which the web UI keeps its state: entries of text by
// key. Its version is Plexure's schema version; of any other version only the
// entry of the settings, whose key `load` is given, is kept.

const NAME = "plexure";
const STORE = "entries";
let db;

function done(request) {
  return new Promise((resolve, reject) => {
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error);
  });
}

// `carried` are the settings of a database which had to be deleted.
function open(version, settings, carried) {
  const request = indexedDB.open(NAME, version);
  request.onupgradeneeded = () => {
    const upgraded = request.result;
    const start = (kept) => {
      for (const name of [...upgraded.objectStoreNames]) {
        upgraded.deleteObjectStore(name);
      }
      const store = upgraded.createObjectStore(STORE);
      if (kept !== undefined) store.put(kept, settings);
    };
    if (upgraded.objectStoreNames.contains(STORE)) {
      const read = request.transaction.objectStore(STORE).get(settings);
      read.onsuccess = () => start(read.result);
    } else {
      start(carried);
    }
  };
  return done(request);
}

// The settings of the database as it is, whatever its version.
async function settingsOfAny(settings) {
  const any = await done(indexedDB.open(NAME));
  try {
    if (!any.objectStoreNames.contains(STORE)) return undefined;
    return await done(any.transaction(STORE).objectStore(STORE).get(settings));
  } finally {
    any.close();
  }
}

export async function load(version, settings) {
  try {
    db = await open(version, settings);
  } catch (error) {
    // A newer version cannot be opened, only deleted.
    if (error.name !== "VersionError") throw error;
    const carried = await settingsOfAny(settings);
    await done(indexedDB.deleteDatabase(NAME));
    db = await open(version, settings, carried);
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
