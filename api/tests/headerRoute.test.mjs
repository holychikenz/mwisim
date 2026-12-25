// The header shows App's (simMode, optTarget) as a target over a row of tools.
// React has no test harness here, so the mapping is pure and tested on its own.
import test from 'node:test';
import assert from 'node:assert/strict';

const { OPT_TARGETS, TARGETS, TOOLS, isTool, supports, toRoute, fromRoute } =
  await import('../../ui/src/utils/optimizerTarget.js');

const route = (target, tool, costs = false) => ({ target, tool, costs });

test('toRoute: simulation modes are targets, optimisers carry optTarget, Costs selects nothing', () => {
  assert.deepEqual(toRoute('zone', 'labyrinth'), route('zone', 'simulate'));
  assert.deepEqual(toRoute('labyrinth', 'zone'), route('labyrinth', 'simulate'));
  assert.deepEqual(toRoute('guildTrial', 'labyrinth'), route('guildTrial', 'simulate'));
  assert.deepEqual(toRoute('equipOpt', 'labyrinth'), route('labyrinth', 'equipOpt'));
  assert.deepEqual(toRoute('triggerOpt', 'zone'), route('zone', 'triggerOpt'));
  assert.deepEqual(toRoute('itemCosts', 'labyrinth'), route(null, null, true));
});

test('toRoute: garbage never throws and reads as Zone · Simulate', () => {
  for (const mode of [undefined, null, '', 'bogus', 'simulate', 42, {}, [], 'constructor']) {
    assert.deepEqual(toRoute(mode, 'labyrinth'), route('zone', 'simulate'), String(mode));
  }
  assert.deepEqual(toRoute('triggerOpt', 'guildTrial'), route('zone', 'triggerOpt'));
  assert.deepEqual(toRoute('equipOpt', undefined), route('zone', 'equipOpt'));
});

test('fromRoute: a target keeps an optimiser that suits it, otherwise falls back to Simulate', () => {
  // Zone · Gear, pick Lab: still Gear, re-aimed.
  assert.deepEqual(fromRoute('labyrinth', 'equipOpt', 'zone'), { simMode: 'equipOpt', optTarget: 'labyrinth' });
  // Lab · Triggers, pick Trial: no optimiser fights a trial.
  assert.deepEqual(fromRoute('guildTrial', 'triggerOpt', 'labyrinth'), { simMode: 'guildTrial', optTarget: 'labyrinth' });
  // From Costs no tool is selected, so a target lands on Simulate.
  assert.deepEqual(fromRoute('labyrinth', null, 'zone'), { simMode: 'labyrinth', optTarget: 'zone' });
});

test('fromRoute: a tool takes the current target; Simulate leaves optTarget alone', () => {
  assert.deepEqual(fromRoute('labyrinth', 'triggerOpt', 'zone'), { simMode: 'triggerOpt', optTarget: 'labyrinth' });
  assert.deepEqual(fromRoute('zone', 'equipOpt', 'labyrinth'), { simMode: 'equipOpt', optTarget: 'zone' });
  assert.deepEqual(fromRoute('zone', 'simulate', 'labyrinth'), { simMode: 'zone', optTarget: 'labyrinth' });
});

test('fromRoute: garbage never throws and lands on Zone · Simulate', () => {
  for (const [t, tool, o] of [
    [undefined, undefined, undefined],
    [null, null, null],
    [42, {}, 'bogus'],
    ['zone', 'itemCosts', 'guildTrial']
  ]) {
    assert.deepEqual(fromRoute(t, tool, o), { simMode: 'zone', optTarget: 'zone' }, `${t} ${tool} ${o}`);
  }
  // An unknown target reads as Zone, which a real tool can still fight.
  assert.deepEqual(fromRoute('bogus', 'equipOpt', 'labyrinth'), { simMode: 'equipOpt', optTarget: 'zone' });
});

test('every reachable state survives the round trip through the header', () => {
  const modes = [...TARGETS.map(t => t.value), ...TOOLS.map(t => t.value)];
  for (const simMode of modes) {
    // A lab-only tool is only ever entered from Lab, which sets optTarget with it.
    for (const optTarget of TOOLS.find(t => t.value === simMode)?.targets ?? OPT_TARGETS) {
      const r = toRoute(simMode, optTarget);
      assert.deepEqual(fromRoute(r.target, r.tool, optTarget), { simMode, optTarget }, `${simMode} ${optTarget}`);
    }
  }
});

test('tabs: Trial offers Simulate only; Costs offers nothing; tools aim only where optTarget can', () => {
  assert.equal(supports('simulate', 'guildTrial'), true);
  for (const { value, everyRoom } of TOOLS) {
    assert.equal(supports(value, 'guildTrial'), false, value);
    assert.equal(supports(value, 'zone'), !everyRoom, value);
    assert.equal(supports(value, 'labyrinth'), true, value);
  }
  for (const tool of ['simulate', ...TOOLS.map(t => t.value)]) {
    assert.equal(supports(tool, null), false, tool);
  }
  assert.equal(supports('bogus', 'zone'), false);
  // A tool aimed at a trial would need optTarget (and toTargetPayload) to grow first.
  assert.ok(TOOLS.every(t => t.targets.every(x => OPT_TARGETS.includes(x))));
});

import { readFileSync } from 'fs';
const { sealsApply } = await import('../../ui/src/utils/playerBuffs.js');

test('a tool added to TOOLS is a tool everywhere the mode is read', (t) => {
  TOOLS.push({ value: 'fakeOpt', label: 'Fake', targets: OPT_TARGETS });
  t.after(() => TOOLS.splice(TOOLS.findIndex((x) => x.value === 'fakeOpt'), 1));
  assert.equal(isTool('fakeOpt'), true);
  assert.equal(supports('fakeOpt', 'labyrinth'), true);
  assert.equal(supports('fakeOpt', 'guildTrial'), false);
  assert.deepEqual(toRoute('fakeOpt', 'labyrinth'), route('labyrinth', 'fakeOpt'));
  assert.deepEqual(fromRoute('zone', 'fakeOpt', 'labyrinth'), { simMode: 'fakeOpt', optTarget: 'zone' });
  assert.equal(sealsApply({ simMode: 'fakeOpt', optTarget: 'labyrinth' }), false);
  assert.equal(sealsApply({ simMode: 'fakeOpt', optTarget: 'zone' }), true);
  for (const mode of ['zone', 'labyrinth', 'guildTrial', 'itemCosts', 'constructor', undefined]) assert.equal(isTool(mode), false, String(mode));
});

test('the mode sites ask isTool and never name a tool', () => {
  const names = TOOLS.map((x) => x.value).join('|');
  const comparison = new RegExp(`[!=]==\\s*['"](${names})['"]|['"](${names})['"]\\s*[!=]==`);
  for (const file of ['ui/src/App.jsx', 'ui/src/components/HeaderControls.jsx', 'ui/src/utils/playerBuffs.js']) {
    const source = readFileSync(new URL(`../../${file}`, import.meta.url), 'utf8');
    assert.doesNotMatch(source, comparison, file);
    assert.match(source, /\bisTool\b/, file);
  }
});
