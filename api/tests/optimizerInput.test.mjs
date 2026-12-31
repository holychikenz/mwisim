// =============================================================================
// audit-7 — the optimiser tools refuse or correct bad input instead of
// running on it: an unknown zone, an out-of-range tier, an unknown objective,
// a selection naming one trigger twice.
// =============================================================================

import test from 'node:test';
import assert from 'node:assert/strict';
import { dirname, join } from 'path';
import { fileURLToPath } from 'url';

import { loadEngine } from '../eval/engine.mjs';
import { BUILDS, toCsimPlayer } from '../bench/builds.mjs';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..', '..');
const engine = await loadEngine(ROOT);
const { itemDetailMap: items, abilityDetailMap: abilityData } = engine.gameData;
const triggers = (await import('../lib/tools/triggers.js')).default;
const equipment = (await import('../lib/tools/equipment.js')).default;
const { previewTool } = await import('../lib/optimizerTool.js');

async function post(tool, body) {
  const { status, json } = previewTool(tool, body, 1);
  return { statusCode: status, body: json };
}

const players = [toCsimPlayer(BUILDS.magic, { level: 100, index: 1, items, abilityData })];
const fly = { zoneHrid: '/actions/combat/fly', difficultyTier: 0 };

test('audit-7c: both routes answer 400 to an unknown objective and accept a known one', async () => {
  for (const [tool, path] of [[triggers, 'optimize-triggers'], [equipment, 'optimize-equipment']]) {
    const bad = await post(tool, { players, zone: fly, objective: 'profitPerHour' });
    assert.equal(bad.statusCode, 400, path);
    assert.match(bad.body.error, /objective/);
    const good = await post(tool, { players, zone: fly, objective: 'experiencePerHour' });
    assert.equal(good.statusCode, 200, path);
    assert.equal(good.body.objective, 'experiencePerHour');
  }
});

test('audit2-7: a metric of which less is better is refused as an objective', async () => {
  assert.equal((await post(triggers, { players, zone: fly, objective: 'deathsPerHour' })).statusCode, 400);
});

test('audit-7d: a trigger named twice in the selection is swept once', async () => {
  const all = await post(triggers, { players, zone: fly });
  const row = all.body.selection[0];
  assert.ok(row, 'the build must offer at least one searchable trigger');
  const once = await post(triggers, { players, zone: fly, selection: [row] });
  const twice = await post(triggers, { players, zone: fly, selection: [row, { ...row }] });
  assert.equal(twice.body.selection.length, 1);
  assert.equal(twice.body.params.length, once.body.params.length);
});

test('a null stages body is the default stages, not a 500', async () => {
  const res = await post(triggers, { players, zone: fly, stages: null });
  assert.equal(res.statusCode, 200, JSON.stringify(res.body));
  assert.equal(res.body.success, true);
});
