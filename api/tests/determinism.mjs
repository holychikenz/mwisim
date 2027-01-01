// =============================================================================
// determinism — the seeded-replay kit of the JavaScript tests: a run on the engine
// is a pure function of (inputs, seed). The gates have theirs in Rust:
// rust/crates/csim-tools/src/digest.rs.
//
// Any field carrying wall-clock time, a UUID, a process identity, an absolute
// path or a memory address must be redacted before hashing, or the hash stops
// being a statement about behaviour. The current engine emits none.
// =============================================================================

import { createHash } from 'crypto';

import { mulberry32 } from '../lib/triggerSearch/rng.js';

// ---- deterministic randomness ----------------------------------------------

export { mulberry32 };

// Install over the global Math.random for the duration of `fn`. Every engine
// call site uses the global, so this captures all 26 of them without the
// engine knowing anything about seeding.
//
// It reaches only THIS realm: what runs in worker_threads is unseeded.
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
