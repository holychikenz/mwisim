// Every entity the UI can show has its game icon on disk.
import { test } from 'node:test';
import assert from 'node:assert';
import fs from 'node:fs';
import { iconPath, NO_ICON } from '../src/utils/icons.js';

const PUBLIC = new URL('../public/', import.meta.url);
const data = (name) => JSON.parse(fs.readFileSync(new URL(`../../src/combatsimulator/data/${name}.json`, import.meta.url)));
const onDisk = (p) => fs.existsSync(new URL(p, PUBLIC));

test('every item, ability, monster, room, trial and selectable zone has an icon (else: csim-gen refresh-icons)', () => {
  const zones = Object.values(data('actionDetailMap')).filter((a) => a.combatZoneInfo
    && (a.combatZoneInfo.isDungeon || a.combatZoneInfo.fightInfo?.randomSpawnInfo?.maxSpawnCount > 1));
  const hrids = [
    ...['itemDetailMap', 'abilityDetailMap', 'combatMonsterDetailMap', 'houseRoomDetailMap'].flatMap((n) => Object.keys(data(n))),
    ...Object.values(data('guildTrialDetailMap')).filter((t) => t.kind === 'combat').map((t) => t.hrid),
    ...zones.map((z) => z.hrid),
    ...['stamina', 'intelligence', 'attack', 'melee', 'defense', 'ranged', 'magic'].map((s) => `/skills/${s}`),
  ];
  assert.ok(zones.length > 10);
  assert.deepStrictEqual(hrids.filter((h) => !NO_ICON.has(h) && !onDisk(iconPath(h))), []);
});

test('NO_ICON lists only ids the game still has no art for', () => {
  for (const h of NO_ICON) {
    assert.strictEqual(iconPath(h), null);
    assert.ok(!onDisk(`icons${h}.svg`), `${h} has art now: drop it from NO_ICON`);
  }
});

test('ids without an icon map to null', () => {
  for (const h of ['player1', 'autoAttack', '', null, undefined, 'my loadout']) assert.strictEqual(iconPath(h), null);
});
