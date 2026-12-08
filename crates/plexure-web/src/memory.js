// How much memory the page uses, where the browser can tell: Chromium, for pages
// that are cross-origin isolated (which Plexure's server sees to) in a secure context
// (such as localhost).

let bytes;
let pending = false;

// The latest measurement, or undefined; starts another one, which may take a while.
export function pageMemory() {
  if (!pending && globalThis.crossOriginIsolated && performance.measureUserAgentSpecificMemory) {
    pending = true;
    performance
      .measureUserAgentSpecificMemory()
      .then(
        (result) => (bytes = result.bytes),
        () => {},
      )
      .finally(() => (pending = false));
  }
  return bytes;
}
