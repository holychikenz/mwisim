// =============================================================================
// Calls into csim's Rust (rust/src/api.rs) from JS, in Node and in the browser:
// await initWasm() once, then call() is synchronous. Simulations go through
// twinEngine.js instead, on an instance of their own that a trap may replace.
// =============================================================================

import init, { initSync, call as rawCall } from '../rust/pkg/csim_twin.js';
import { ERROR_KINDS, reviveTwinResult } from './twinEngine.js';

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

// JSON has no undefined, NaN, infinities or -0; api.rs spells them the same way.
const spell = (_key, v) => (v === undefined ? '@undefined' : typeof v === 'number' && (!Number.isFinite(v) || Object.is(v, -0)) ? `@${Object.is(v, -0) ? '-0' : v}` : v);

function send(request) {
  const reply = JSON.parse(rawCall(request));
  if (reply.ok) return reviveTwinResult(reply.value);
  const error = new (ERROR_KINDS[reply.errorKind] ?? Error)(reply.error);
  if (reply.status !== undefined) Object.assign(error, { status: reply.status, extra: reviveTwinResult(reply.extra) });
  throw error;
}

/** Call one function of rust/src/api.rs; what it throws in Rust is thrown here. */
export const call = (fn, args = {}) => send(JSON.stringify({ fn, args }, spell));

const sent = new Set();
/** Hand over game-data maps, `{ itemDetailMap, … }`, each once per realm. */
export function ensureCatalog(maps) {
  const missing = Object.entries(maps).filter(([name]) => !sent.has(name));
  if (!missing.length) return;
  send(JSON.stringify({ fn: 'catalog.load', args: { maps: Object.fromEntries(missing) } })); // plain JSON, and megabytes of it: no spell()
  for (const [name] of missing) sent.add(name);
}
