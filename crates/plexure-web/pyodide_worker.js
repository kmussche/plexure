// The web worker computing pyodide nodes: `plexure._browser` inside Pyodide, which
// the server serves below `pyodide/`. The first message is `{ sources, version }`
// (see `plexure-core/src/browser.rs`), all later ones requests of the worker
// protocol. It posts the events of that protocol.

// Where the sources are written to.
const DIRECTORY = "/plexure";

let handle;
// Messages are dealt with in order, also those arriving while loading.
let chain = Promise.resolve();

function fail(error) {
  postMessage(JSON.stringify({ event: "load_error", error: String(error) }));
}

async function load({ sources, version }) {
  const base = new URL("./pyodide/", self.location.href);
  const get = async (name) => {
    const response = await fetch(new URL(name, base));
    if (!response.ok) {
      throw new Error(`cannot load pyodide/${name}: ${response.status}`);
    }
    return response;
  };
  const manifest = await (await get("plexure.json")).json();
  if (manifest.version !== version) {
    throw new Error(
      `plexure-pyodide ${manifest.version} does not match plexure ${version}`,
    );
  }
  const { loadPyodide } = await import(new URL("pyodide.mjs", base).href);
  const pyodide = await loadPyodide({ indexURL: base.href });
  const wheel = await (await get(manifest.wheel)).arrayBuffer();
  pyodide.unpackArchive(wheel, "wheel");

  for (const [path, source] of Object.entries(sources.files)) {
    const file = `${DIRECTORY}/${path}`;
    pyodide.FS.mkdirTree(file.slice(0, file.lastIndexOf("/")));
    pyodide.FS.writeFile(file, source);
  }
  // The packages of the distribution which the sources import.
  for (const source of Object.values(sources.files)) {
    await pyodide.loadPackagesFromImports(source, {
      errorCallback: (message) => console.warn(message),
    });
  }
  const start = pyodide.pyimport("plexure._browser").start;
  handle = start(
    (line) => postMessage(line),
    `${DIRECTORY}/${sources.script}`,
  );
}

onmessage = ({ data }) => {
  chain = chain
    // Without a handle, loading failed, which has been said.
    .then(() => (typeof data === "string" ? handle?.(data) : load(data)))
    .catch(fail);
};
