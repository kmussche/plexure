// A web worker computing browser nodes: `plexure._browser` inside Pyodide, which
// the server serves below `pyodide/`. It posts the events of the worker protocol,
// as strings, and after dealing with a message the size of its WebAssembly memory in
// bytes, as a number.
//
// It is first given `{ step, sources, version }` (see `plexure-core/src/browser.rs`)
// with the step "start", to import the sources, after which it takes requests of
// that protocol. A spare gets the step "prepare" before, with the sources of the
// worker in use, to start Python and import the libraries they need ahead of time.

// Where the sources are written to.
const DIRECTORY = "/plexure";

// Promise of the interpreter, once there is one.
let booted;
// The interpreter itself.
let interpreter;
let handle;
// Messages are dealt with in order, also those arriving while loading.
let chain = Promise.resolve();

function fail(error) {
  postMessage(JSON.stringify({ event: "load_error", error: String(error) }));
}

function reportMemory() {
  if (interpreter) {
    postMessage(interpreter._module.HEAPU8.length);
  }
}

/** Pyodide with Plexure installed. */
async function boot(version) {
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
      `plexure ${manifest.version} for Pyodide does not match Plexure ${version}`,
    );
  }
  const { loadPyodide } = await import(new URL("pyodide.mjs", base).href);
  const pyodide = await loadPyodide({ indexURL: base.href });
  const wheel = await (await get(manifest.wheel)).arrayBuffer();
  pyodide.unpackArchive(wheel, "wheel");
  return pyodide;
}

/** Loads the packages of the distribution which the sources import. */
async function loadPackages(pyodide, { files }) {
  for (const source of Object.values(files)) {
    await pyodide.loadPackagesFromImports(source, {
      errorCallback: (message) => console.warn(message),
    });
  }
}

async function load({ step, sources, version }) {
  booted ??= boot(version);
  const pyodide = await booted;
  interpreter = pyodide;
  await loadPackages(pyodide, sources);
  const browser = pyodide.pyimport("plexure._browser");
  if (step === "prepare") {
    browser.prepare(JSON.stringify(sources.files));
    return;
  }
  for (const [path, source] of Object.entries(sources.files)) {
    const file = `${DIRECTORY}/${path}`;
    pyodide.FS.mkdirTree(file.slice(0, file.lastIndexOf("/")));
    pyodide.FS.writeFile(file, source);
  }
  handle = browser.start(
    // Bytes, such as the pixels of a frame, are handed over instead of copied.
    (line, bytes) =>
      bytes ? postMessage([line, bytes], [bytes.buffer]) : postMessage(line),
    `${DIRECTORY}/${sources.script}`,
  );
}

onmessage = ({ data }) => {
  chain = chain
    // Without a handle, loading failed, which has been said.
    .then(() => (typeof data === "string" ? handle?.(data) : load(data)))
    .catch(fail)
    .then(reportMemory);
};
