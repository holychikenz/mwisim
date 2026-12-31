// =============================================================================
// determinism — the seeded-replay kit: one copy, shared by every harness that
// needs a simulation run to be a pure function of (inputs, seed).
//
// rust/crates/csim-tools/src/digest.rs is the same kit for the gates that are Rust.
// This one goes with the last JavaScript gate (twin-parity.mjs); until then both
// must hash the fixtures' trees alike, which sim:check and twin:check each prove.
//
// Any field carrying wall-clock time, a UUID, a process identity, an absolute
// path or a memory address must be redacted before hashing, or the hash stops
// being a statement about behaviour. The current engine emits none.
// =============================================================================

import { createHash } from 'crypto';

// ---- deterministic randomness ----------------------------------------------

// mulberry32 lives in triggerSearch/rng.js, which SCLIRoster imports
// without this file's node:crypto.
export { mulberry32 } from './triggerSearch/rng.js';
import { mulberry32 } from './triggerSearch/rng.js';

// Install over the global Math.random for the duration of `fn`. Every engine
// call site uses the global, so this captures all 26 of them without the
// engine knowing anything about seeding.
//
// It reaches only THIS realm. A harness that delegates to worker_threads gets
// an unseeded run and a fixture that never reproduces — which is why
// api/eval takes the main-thread path deliberately.
export async function withSeed(seed, fn) {
  const real = Math.random;
  Math.random = mulberry32(seed);
  try {
    return await fn();
  } finally {
    Math.random = real;
  }
}

// ---- canonical serialisation -----------------------------------------------

// Fields older engines emitted and the current one does not (audit2-5,
// audit2-17). They are dropped before hashing, as when the recorded digests
// were made (wipeEvents also carried a wall-clock timestamp).
const DROPPED_KEYS = new Set(['wipeEvents', 'timeSeriesData']);

// Key-sorted, with the JSON-hostile values the engine can produce spelled out
// rather than silently coerced (JSON.stringify turns NaN/Infinity into null,
// which would hide exactly the kind of drift we are looking for).
export function canonical(value, seen = new Set()) {
  if (value === null) return null;
  const t = typeof value;
  if (t === 'number') {
    if (Number.isNaN(value)) return '@NaN';
    if (value === Infinity) return '@Infinity';
    if (value === -Infinity) return '@-Infinity';
    return value;
  }
  if (t === 'bigint') return '@bigint:' + value.toString();
  if (t === 'undefined') return '@undefined';
  if (t === 'function') return '@function';
  if (t !== 'object') return value;
  if (seen.has(value)) return '@circular';
  seen.add(value);
  try {
    if (Array.isArray(value)) return value.map((v) => canonical(v, seen));
    if (value instanceof Map) {
      return { '@map': [...value.entries()].map(([k, v]) => [canonical(k, seen), canonical(v, seen)]).sort() };
    }
    if (value instanceof Set) {
      return { '@set': [...value].map((v) => canonical(v, seen)).sort() };
    }
    const out = {};
    for (const key of Object.keys(value).sort()) {
      if (!DROPPED_KEYS.has(key)) out[key] = canonical(value[key], seen);
    }
    return out;
  } finally {
    seen.delete(value);
  }
}

export function digest(obj) {
  return createHash('sha256').update(JSON.stringify(obj)).digest('hex');
}

// A handful of headline numbers, so a failing fixture reads as something a
// human can reason about before diffing the full tree.
export function headline(result) {
  return {
    encounters: result?.encounters ?? null,
    simulatedTime: result?.simulatedTime ?? null,
    dungeonsCompleted: result?.dungeonsCompleted ?? null,
    // `deaths` also counts monster kills; the headline is player deaths.
    deathCount: result?.deaths
      ? Object.entries(result.deaths).reduce((a, [hrid, n]) => a + (hrid.startsWith('player') ? n : 0), 0)
      : null,
    experienceKeys: result?.experienceGained ? Object.keys(result.experienceGained).length : null,
  };
}
