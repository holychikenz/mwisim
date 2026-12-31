// =============================================================================
// consumableCost tests
//
// Run from api/:  npm test
//
// The UI's pricing layer on top of rust/src/costs.rs, which tests the cost
// conventions and the effective-rate divisor itself.
//
// WHY UI CODE IS TESTED FROM api/tests. ui/ has no test runner, and the override
// resolution is the part most worth pinning: it is where a deliberate zero has to
// survive being mistaken for a missing value. api/'s runner can reach it because
// register-loader.js resolves the JSON import that ui/src/utils/prices.js makes,
// and the module itself is plain ESM with no DOM dependency. If a real UI test
// setup ever lands, this file moves there unchanged.
// =============================================================================

import test from 'node:test';
import assert from 'node:assert/strict';

import {
  buildConsumableCosts,
  describeConsumableCosts,
  resolveItemCost,
  effectiveRateFor,
  effectiveRatePerHour,
  summariseConsumableCost,
  summariseConsumableCosts,
} from '../../ui/src/utils/consumableCosts.js';

// -----------------------------------------------------------------------------
// the UI's pricing layer: fetched times, and the overrides that displace them
// -----------------------------------------------------------------------------

/** A seconds-denominated price map of the shape buildIronPrices produces. */
function ironPricing(overrides = {}) {
  return {
    unit: 'seconds',
    expenseMode: 'ask',
    prices: {
      '/items/peach_gummy': { ask: 240, bid: 240, vendor: 0 },
      '/items/marsberry_donut': { ask: 30, bid: 30, vendor: 0 },
      '/items/mystery_snack': { ask: -1, bid: -1, vendor: 0 },
    },
    itemCostOverrides: overrides,
  };
}

const PARTY = [
  {
    food: [{ hrid: '/items/peach_gummy' }, { hrid: '/items/marsberry_donut' }],
    drinks: [{ hrid: '/items/mystery_snack' }],
  },
];

test('a fetched time is used when there is no override', () => {
  const row = resolveItemCost('/items/peach_gummy', ironPricing());
  assert.deepEqual(row, {
    hrid: '/items/peach_gummy',
    fetched: 240,
    override: null,
    effective: 240,
  });
});

test('an override of zero displaces the fetched time', () => {
  // The motivating case: peach gummy arrives free, so its four minutes of
  // production time is not a cost the player actually pays.
  const row = resolveItemCost('/items/peach_gummy', ironPricing({ '/items/peach_gummy': 0 }));
  assert.equal(row.fetched, 240, 'the displaced figure is kept for display');
  assert.equal(row.override, 0);
  assert.equal(row.effective, 0, '?? must not treat a zero override as absent');
});

test('an override prices an item the source knows nothing about', () => {
  const row = resolveItemCost('/items/mystery_snack', ironPricing({ '/items/mystery_snack': 90 }));
  assert.equal(row.fetched, null);
  assert.equal(row.effective, 90);
});

test('a negative or unparseable override is ignored', () => {
  for (const bad of [-1, 'free', null, undefined, NaN]) {
    const row = resolveItemCost('/items/peach_gummy', ironPricing({ '/items/peach_gummy': bad }));
    assert.equal(row.override, null, `${String(bad)} must not become an override`);
    assert.equal(row.effective, 240, 'and the fetched time must stand');
  }
});

test('coins are not commensurable with combat time', () => {
  const coins = { unit: 'coins', expenseMode: 'ask', prices: ironPricing().prices };
  assert.equal(resolveItemCost('/items/peach_gummy', coins).fetched, null);
  assert.equal(buildConsumableCosts(PARTY, coins), null, 'and no table is built at all');
});

test('describeConsumableCosts lists the slotted items once each', () => {
  const rows = describeConsumableCosts(
    [...PARTY, { food: [{ hrid: '/items/peach_gummy' }] }],
    ironPricing({ '/items/peach_gummy': 0 })
  );
  assert.deepEqual(
    rows.map((row) => row.hrid),
    ['/items/peach_gummy', '/items/marsberry_donut', '/items/mystery_snack'],
    'deduplicated across players, in slot order'
  );
  assert.equal(rows[0].effective, 0);
  assert.equal(rows[2].effective, null, 'an unknown item stays unknown');
});

test('the posted cost table keeps a zero and drops an unknown', () => {
  const costs = buildConsumableCosts(PARTY, ironPricing({ '/items/peach_gummy': 0 }));
  assert.deepEqual(costs, { '/items/peach_gummy': 0, '/items/marsberry_donut': 30 });
});

test('a table of nothing but zeroes is still a table', () => {
  // If this returned null the server would fall back to raw throughput and the UI
  // would warn that the food bill is uncounted — when in fact the user has told us
  // precisely what it is.
  const costs = buildConsumableCosts(
    PARTY,
    ironPricing({ '/items/peach_gummy': 0, '/items/marsberry_donut': 0 })
  );
  assert.deepEqual(costs, { '/items/peach_gummy': 0, '/items/marsberry_donut': 0 });
});

// -----------------------------------------------------------------------------
// the zone results' after-the-fact summary
// -----------------------------------------------------------------------------

/** Two hours of combat: 10 gummies and 20 donuts an hour. */
const USED = { player1: { '/items/peach_gummy': 20, '/items/marsberry_donut': 40 } };

test('summariseConsumableCost prices what was consumed, not what was slotted', () => {
  const summary = summariseConsumableCost({ consumablesUsed: USED, hours: 2, pricing: ironPricing() });
  // (20 * 240 + 40 * 30) / 2 hours = 3000 seconds per hour.
  assert.equal(summary.secondsPerHour, 3000);
  assert.equal(summary.known, true);
  assert.equal(summary.unitsPerHour, 30);
  assert.ok(Math.abs(summary.timeShare - 3000 / 6600) < 1e-9);
  assert.deepEqual(summary.unpriced, []);
  assert.deepEqual(summary.overrides, []);
});

test('an override moves the effective rate on the zone tab', () => {
  const summary = summariseConsumableCost({
    consumablesUsed: USED,
    hours: 2,
    pricing: ironPricing({ '/items/peach_gummy': 0 }),
  });
  assert.equal(summary.secondsPerHour, 600, 'only the donuts are still owed');
  assert.deepEqual(summary.overrides, ['/items/peach_gummy']);

  // 250 encounters/hour of combat, restated on the real clock both ways.
  assert.ok(effectiveRatePerHour(250, 600) > effectiveRatePerHour(250, 3000));
});

test('an unpriceable run reports itself unknown rather than free', () => {
  // The caller omits the card entirely on this, rather than printing a number
  // equal to the raw rate — which would read as "your food costs nothing".
  const summary = summariseConsumableCost({
    consumablesUsed: { player1: { '/items/mystery_snack': 12 } },
    hours: 2,
    pricing: ironPricing(),
  });
  assert.equal(summary.known, false);
  assert.equal(summary.secondsPerHour, 0);
  assert.deepEqual(summary.unpriced, ['/items/mystery_snack']);
});

test('a run that consumed nothing is free, not unknown', () => {
  // ATE NOTHING IS NOT THE SAME AS CANNOT PRICE IT. A build that never had to
  // eat owes no production time, so its effective rate IS its raw rate — a
  // fact, not a guess. This test asserted the opposite until f0aeebc
  // ("fix(results): 'ate nothing' is not 'cannot price it'"), which changed
  // summariseConsumableCost and the two call sites but not this file; it has
  // been failing ever since. The measured consequence recorded in that commit:
  // every zone a build survived without eating showed "—" in the effective
  // columns and sank below zones that eat constantly in the effective sort,
  // handing the best-value highlight to a costlier zone.
  //
  // `nothingConsumed` is the flag callers phrase the difference with —
  // SimulationResults.jsx and AllZonesResults.jsx both branch on it INSIDE a
  // `consumableCost.known` test, so a `known: false` here would make that
  // wording unreachable.
  const summary = summariseConsumableCost({ consumablesUsed: {}, hours: 2, pricing: ironPricing() });
  assert.equal(summary.known, true);
  assert.equal(summary.nothingConsumed, true);
  assert.equal(summary.secondsPerHour, 0);
  assert.equal(summary.unitsPerHour, 0);

  // The genuine unknown — things WERE consumed and none could be priced —
  // is the case above, and still reads false. The two must not collapse.
  const genuinelyUnknown = summariseConsumableCost({
    consumablesUsed: { player1: { '/items/mystery_snack': 12 } },
    hours: 2,
    pricing: ironPricing(),
  });
  assert.equal(genuinelyUnknown.known, false);
  assert.equal(genuinelyUnknown.nothingConsumed, false);
});

// -----------------------------------------------------------------------------
// audit-11 — one per-player rule for every effective rate
// -----------------------------------------------------------------------------

/** One hour: player1 owes 20 × 240 = 4800 s, player2 owes 40 × 30 = 1200 s. */
const PARTY_USED = {
  player1: { '/items/peach_gummy': 20 },
  player2: { '/items/marsberry_donut': 40 },
};

test('audit-11: the zone results and the optimiser cost a party on one rule (costs.rs tests the rule)', async () => {
  const costs = { '/items/peach_gummy': 240, '/items/marsberry_donut': 30 };
  // Per-player clocks over one hour: 1/(1+4/3) and 1/(1+1/3), and 1 for a member who ate nothing; their mean, as seconds.
  const meanOf = (...bills) => 3600 * (bills.length / bills.reduce((sum, s) => sum + 1 / (1 + s / 3600), 0) - 1);
  const expected = meanOf(4800, 1200);
  const trio = meanOf(4800, 1200, 0);

  // The zone results (SimulationResults, All Zones) and the optimiser agree.
  const summary = summariseConsumableCost({ consumablesUsed: PARTY_USED, hours: 1, pricing: ironPricing() });
  assert.ok(Math.abs(summary.secondsPerHour - expected) < 1e-9);
  const { scoreSimResult } = await import('../lib/triggerSearch/score.js');
  const metrics = scoreSimResult(
    { simulatedTime: 3600e9, encounters: 100, manaUsed: { player1: {}, player2: {}, player3: {} }, deaths: {}, consumablesUsed: PARTY_USED },
    { consumableCosts: costs }
  );
  // player3 ate nothing and is absent from the tally; the roster still counts them.
  assert.ok(Math.abs(metrics.consumableSecondsPerHour - trio) < 1e-9);
});

test('All Zones: one call for many runs gives each run its own summary, and effectiveRateFor of its rates', () => {
  const pricing = { ...ironPricing({ '/items/marsberry_donut': 0 }), dropCredit: true };
  const runs = [{ consumablesUsed: USED, hours: 2, players: ['player1'] }, { consumablesUsed: PARTY_USED, hours: 1 }, { consumablesUsed: {}, hours: 3 },
    { consumablesUsed: USED, hours: 2, players: ['player1'], drops: { deaths: { '/monsters/gobo_chieftain': 40 }, numberOfPlayers: 1 } }];
  const batch = summariseConsumableCosts(runs.map((run) => ({ ...run, rates: [250, null] })), pricing);
  for (const [i, run] of runs.entries()) {
    const { effective, ...summary } = batch[i];
    assert.deepEqual(summary, summariseConsumableCost({ ...run, pricing }));
    assert.deepEqual(effective, [effectiveRateFor(250, summary), 0]);
  }
});
