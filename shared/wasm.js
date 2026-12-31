// =============================================================================
// Calls into csim's Rust (rust/src/api.rs) from JS, in Node and in the browser:
// await initWasm() once, then call() is synchronous. Simulations go through
// twinEngine.js instead, on an instance of their own that a trap may replace.
// =============================================================================

import init, { initSync, call as rawCall, load_data } from '../rust/pkg/csim_twin.js';
import { bindCalls } from './twinEngine.js';

const node = globalThis.process?.getBuiltinModule;
if (node) {
  const { existsSync, readFileSync } = node('node:fs');
  const here = import.meta.url; // not inline: Vite would emit the file a second time
  const file = new URL('../rust/pkg/csim_twin_bg.wasm', here);
  if (!existsSync(file)) throw new Error('csim wasm engine not built: run ./build.sh wasm');
  initSync({ module: readFileSync(file) });
}

/** In Node the module is ready once imported. */
export const initWasm = async () => { if (!node) await init(); };

/** Hand the engine its game data (TWIN_DATA_NAMES), for the few calls that build a player or a monster: rust/src/api.rs `engine`. */
export const loadData = (maps) => load_data(JSON.stringify(maps));

/** Call one function of rust/src/api.rs, and hand over game data (each map once per realm): see bindCalls. */
export const { call, ensureCatalog } = bindCalls((json) => {
  try {
    return rawCall(json);
  } catch (e) {
    // shortcut: a trap leaves this instance dead, and every later call fails here too; load a fresh one, as twinWasm.js does, if real input ever traps.
    if (e instanceof WebAssembly.RuntimeError) e.message = `csim's engine stopped (${e.message}): reload the page, or restart the program`;
    throw e;
  }
});
