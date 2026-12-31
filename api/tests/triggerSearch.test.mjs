// Seeded randomness in JavaScript (api/lib/triggerSearch/rng.js, api/lib/determinism.mjs). The trigger search is Rust, and tested
// there: rust/src/optimizer/search.rs.

import test from 'node:test';
import assert from 'node:assert/strict';

import { mulberry32, withSeed } from '../lib/determinism.mjs';

test('mulberry32 is deterministic per seed and differs across seeds', () => {
  const draw = (seed) => {
    const rng = mulberry32(seed);
    return [rng(), rng(), rng(), rng()];
  };
  assert.deepEqual(draw(42), draw(42));
  assert.notDeepEqual(draw(42), draw(43));
  assert.ok(draw(42).every((value) => value >= 0 && value < 1));
});

test('withSeed restores Math.random even when the body throws', async () => {
  const original = Math.random;
  await assert.rejects(
    withSeed(1, () => {
      assert.notEqual(Math.random, original, 'pinned inside');
      throw new Error('boom');
    }),
    /boom/
  );
  assert.equal(Math.random, original, 'restored after');
});
