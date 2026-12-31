// How fixtures/golden writes a value, for goldenWasm.test.mjs.
/** A value as JSON text can carry it: the twin's sentinels, and -0. Sets and Maps become arrays. */
export function encode(v) {
  if (v === undefined) return '@undefined';
  if (typeof v === 'number') return Object.is(v, -0) ? '@-0' : Number.isFinite(v) ? v : `@${v}`;
  if (typeof v === 'string' && /^@(undefined|NaN|-?Infinity|-0)$/.test(v)) throw new Error(`a string that reads as a sentinel: ${v}`);
  if (v instanceof Set || v instanceof Map || ArrayBuffer.isView(v)) return encode([...v]);
  if (Array.isArray(v)) return Array.from(v, encode); // Array.from: a hole is undefined
  if (v && typeof v === 'object') return Object.fromEntries(Object.entries(v).filter(([, x]) => typeof x !== 'function').map(([k, x]) => [k, encode(x)]));
  return v;
}
