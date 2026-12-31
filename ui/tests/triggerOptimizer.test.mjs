// What the Triggers page says of a search before it runs. The search: rust/src/optimizer/search.rs.

import test from 'node:test';
import assert from 'node:assert/strict';

import { call } from '../../shared/wasm.js';
import { DEFAULT_TRIGGER_OPT_CONFIG, estimateSeconds, replicateHours, toStages } from '../src/utils/triggerOptimizer.js';

const estimateWorkload = (params) => call('search.estimateWorkload', { params });

test('the time estimate counts each verification replicate at its own length', () => {
  const stages = toStages(DEFAULT_TRIGGER_OPT_CONFIG);
  const { verify, verifyReplicates } = estimateWorkload([{ kind: 'percentage', maxValue: 100, initialValue: 50 }]);
  // 6 finalists × 6 replicates of 12h = 6 × 72 simulated hours; 3 h/s on one worker.
  assert.equal(estimateSeconds({ verify, verifyReplicates }, stages, 1) * 3, 6 * 72);
  // No parameters: one baseline verification at the full length.
  const empty = estimateWorkload([]);
  assert.equal(estimateSeconds({ verify: empty.verify, verifyReplicates: empty.verifyReplicates }, stages, 1) * 3, 72);
});

test('per-replicate verification hours never round to 0h', () => {
  assert.equal(replicateHours(0.25, 6), 0.042);
  assert.equal(replicateHours(1, 6), 0.17);
  assert.equal(replicateHours(100, 6), 16.7);
  assert.equal(replicateHours(72, 6), 12);
});
