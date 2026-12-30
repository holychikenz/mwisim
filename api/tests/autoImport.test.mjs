// The auto-import: the store follows the game snapshots, except where it was edited here.
import test from 'node:test';
import assert from 'node:assert/strict';

const { autoImport, gameChanges, gameCharacter, gameVersion, pieceLabel, takeGame } = await import('../../ui/src/utils/autoImport.js');
const { emptyStore, mergeImportedCharacter, ownMainRef, resolvePlayer, sanitizeCharacter, setLoadout, splitPlayer, upsertCharacter, withAbilities } = await import('../../ui/src/utils/characterStore.js');
const { GUILD_COMBAT_BUFFS } = await import('../../ui/src/utils/guildBuffs.js');
const { mergeBridged } = await import('../../ui/src/utils/mwixBridge.js');

const SKILLS = ['stamina', 'intelligence', 'attack', 'melee', 'defense', 'ranged', 'magic'];
const loadout = (id, name, sword) => ({ id, name, actionTypeHrid: '/action_types/combat',
  wearableMap: { '/item_locations/main_hand': `1::/item_locations/main_hand::/items/cheese_sword::${sword}` }, abilityMap: { 2: '/abilities/smack' } });
/** A made-up snapshot; `level` is every skill's, `sword` the enhancement both loadouts wear. */
const snap = (savedAt, { id = 1, name = 'Test Cow', level = 50, sword = 1, barn = 3 } = {}) => ({
  savedAt, character: { id, name },
  characterSkills: SKILLS.map((s) => ({ skillHrid: `/skills/${s}`, level })),
  characterAbilities: [{ abilityHrid: '/abilities/smack', level }],
  characterHouseRoomMap: { '/house_rooms/dairy_barn': { level: barn } },
  characterLoadoutMap: { a: loadout('a', 'Tank', sword), b: loadout('b', 'Mage', sword) }
});
const sword = (c, name) => c.loadouts[name].equipment['/equipment_types/main_hand'].enhancementLevel;
const only = (store) => Object.values(store.characters)[0];
/** What a sheet edit writes (App.jsx applyPlayerEdit). */
const edit = (store, name, change) => {
  const c = only(store);
  const { character, loadout: worn } = splitPlayer(change(resolvePlayer(c, c.loadouts[name])));
  return setLoadout(upsertCharacter(store, { ...c, ...character }), c.id, name, worn);
};

test('a new character is created, an unchanged snapshot is not imported again, a changed one is followed', () => {
  const first = autoImport(emptyStore(), { 1: snap(10) }, null);
  assert.equal(only(first).attackLevel, 50);
  assert.deepEqual(only(first).guildShrines, {});
  const edited = edit(first, 'Tank', (p) => ({ ...p, attackLevel: 99 }));
  assert.equal(autoImport(edited, { 1: snap(10) }, null), edited, 'the same store object');
  assert.equal(autoImport(edited, { 1: snap(9) }, null), edited, 'nor an older one');
  const next = only(autoImport(first, { 1: snap(20, { level: 51, sword: 2, barn: 4 }) }, null));
  assert.deepEqual([next.attackLevel, next.abilityLevels['/abilities/smack'], next.houseRooms['/house_rooms/dairy_barn'], sword(next, 'Tank'), next.imported.kept],
    [51, 51, 4, 2, []]);
});

test('what was edited or deleted here is kept, the rest still follows, and an undone edit follows again', () => {
  let store = autoImport(emptyStore(), { 1: snap(10) }, null);
  store = edit(store, 'Tank', (p) => ({ ...p, attackLevel: 99, debuffOnLevelGap: 1, houseRooms: { '/house_rooms/dairy_barn': 8 } }));
  store = edit(store, 'Tank', (p) => ({ ...p, equipment: { '/equipment_types/main_hand': { itemHrid: '/items/cheese_sword', enhancementLevel: 20 } } }));
  store = setLoadout(store, only(store).id, 'Mine', {});
  store = autoImport(store, { 1: snap(20, { level: 51, sword: 2, barn: 4 }) }, null);
  let c = only(store);
  assert.deepEqual([c.attackLevel, c.magicLevel, c.debuffOnLevelGap, c.houseRooms['/house_rooms/dairy_barn'], sword(c, 'Tank'), sword(c, 'Mage')], [99, 51, 1, 8, 20, 2]);
  assert.ok(c.loadouts.Mine);
  assert.deepEqual(c.imported.kept.map(pieceLabel), ['attack level', 'dairy barn', 'Tank']);

  const { Mage: _MAGE, ...loadouts } = c.loadouts;
  store = upsertCharacter(store, { ...c, loadouts, attackLevel: 50 });
  c = only(autoImport(store, { 1: snap(30, { level: 52 }) }, null));
  assert.equal(c.attackLevel, 52);
  assert.ok(!c.loadouts.Mage, 'a deleted loadout stays deleted');

  // The Load button takes the game's values, and they follow it from then on.
  store = mergeImportedCharacter(store, gameCharacter(snap(30, { level: 52, sword: 3 }), null, 'Test Cow').character).store;
  c = only(autoImport(store, { 1: snap(40, { level: 53, sword: 4 }) }, null));
  assert.deepEqual([c.attackLevel, sword(c, 'Tank'), sword(c, 'Mage'), c.imported.kept], [53, 4, 4, []]);
});

test('an edit is listed at once, and one loadout or everything can be given back to the game', () => {
  const game = gameVersion(snap(10), null);
  let store = autoImport(emptyStore(), { 1: snap(10) }, null);
  assert.deepEqual(gameChanges(only(store), game), []);
  const heavy = (p) => ({ ...p, equipment: { '/equipment_types/main_hand': { itemHrid: '/items/cheese_sword', enhancementLevel: 20 } } });
  store = edit(edit(store, 'Tank', (p) => ({ ...heavy(p), attackLevel: 99 })), 'Mage', heavy);
  store = setLoadout(store, only(store).id, 'Mine', {});
  assert.deepEqual(gameChanges(only(store), game), ['attackLevel', 'loadouts:Tank', 'loadouts:Mage'], 'not the one made here');

  store = takeGame(store, only(store).id, game, ['loadouts:Tank']);
  assert.deepEqual([sword(only(store), 'Tank'), sword(only(store), 'Mage'), only(store).attackLevel], [1, 20, 99]);
  store = autoImport(store, { 1: snap(20, { level: 51, sword: 2 }) }, null);
  assert.deepEqual([sword(only(store), 'Tank'), sword(only(store), 'Mage')], [2, 20], 'the one given back follows the game again');

  const newer = gameVersion(snap(20, { level: 51, sword: 2 }), null);
  store = takeGame(store, only(store).id, newer, gameChanges(only(store), newer));
  assert.deepEqual([gameChanges(only(store), newer), only(store).imported.kept, only(store).attackLevel, sword(only(store), 'Mage')], [[], [], 51, 2]);
  assert.ok(only(store).loadouts.Mine);
  assert.deepEqual([gameVersion(null, null), gameVersion({ savedAt: 1 }, null), gameChanges(undefined, game)], [null, null, []]);
});

test('a character stored before the auto-import: what equals the game follows it, what differs is kept', () => {
  const { imported: _IMPORTED, ...old } = only(autoImport(emptyStore(), { 1: snap(10) }, null));
  let store = upsertCharacter(emptyStore(), { ...old, attackLevel: 70 });
  store = autoImport(store, { 1: snap(10) }, null);
  assert.deepEqual(only(store).imported.kept, ['attackLevel']);
  store = autoImport(store, { 1: snap(20, { level: 51 }) }, null);
  assert.deepEqual([only(store).attackLevel, only(store).magicLevel], [70, 51]);
});

test('a malformed snapshot is skipped, not the others; a deleted character does not come back', (t) => {
  const warn = t.mock.method(console, 'warn', () => {});
  const snapshots = { 1: null, 2: { savedAt: 1, character: { id: 2, name: 'No skills' } }, 3: { ...snap(1, { id: 3 }), characterLoadoutMap: { a: { id: 'a', actionTypeHrid: '/action_types/combat', foodItemHrids: 5 } } }, 4: snap(1, { id: 4 }) };
  const store = autoImport(emptyStore(), snapshots, null);
  assert.deepEqual(Object.values(store.characters).map((c) => c.game.id), [4]);
  assert.equal(warn.mock.callCount(), 3);
  const empty = emptyStore();
  assert.equal(autoImport(empty, { 4: snap(2, { id: 4 }) }, null, ['4']), empty);
});

test('MWIX values are the game\'s, a shared link\'s are not', () => {
  const store = autoImport(emptyStore(), { 1: snap(10) }, null);
  const player = { ...resolvePlayer(only(store), only(store).loadouts.Tank), attackLevel: 60 };
  const after = (source, savedAt = Date.now() + 60_000) => only(autoImport(mergeBridged(store, { gameId: 1, name: 'Test Cow', legacyName: 'x', loadoutName: 'Tank',
    player: { ...player, houseRooms: {} }, source }).store, { 1: snap(savedAt, { level: 61 }) }, null));
  assert.equal(after('mwix-sim-launch').attackLevel, 61);
  assert.equal(after('mwix-sim-launch').houseRooms['/house_rooms/dairy_barn'], 3, 'left out by MWIX is not deleted here');
  assert.equal(after('mwix-sim-launch', Date.now()).attackLevel, 60, 'the snapshot of the last game load is older');
  assert.equal(after('mwix-party-sim-launch').attackLevel, 61);
  const cow = after('cow-server simulate_zone', 20);
  assert.deepEqual([cow.attackLevel, cow.houseRooms['/house_rooms/dairy_barn'], cow.imported.kept], [61, 3, []], 'maybe old, but no edit: a newer snapshot replaces it');
  assert.equal(after('cow-server simulate_zone', 10).attackLevel, 60, 'the snapshot already taken does not');
  for (const source of ['csim share link', undefined]) {
    const c = after(source, 20);
    assert.deepEqual([c.attackLevel, c.magicLevel, c.imported.savedAt], [60, 61, 20], `${source}: a newer snapshot is taken`);
    assert.deepEqual(c.imported.kept, ['attackLevel', 'houseRooms:/house_rooms/dairy_barn'], 'and what differs is named');
  }
});

test('"Open in csim" for a character with no import yet: an older snapshot only fills in the rest', () => {
  const sent = only(autoImport(emptyStore(), { 1: snap(10, { level: 60, barn: 5 }) }, null));
  const player = resolvePlayer(sent, sent.loadouts.Tank);
  const bridged = mergeBridged(emptyStore(), { gameId: 1, name: 'New Name', legacyName: 'x', loadoutName: 'Tank', player, source: 'mwix-sim-launch' }).store;
  const filled = autoImport(bridged, { 1: snap(Date.now(), { level: 50, sword: 7 }) }, null);
  const c = only(filled);
  assert.deepEqual([c.name, c.attackLevel, c.abilityLevels['/abilities/smack'], c.houseRooms['/house_rooms/dairy_barn'], sword(c, 'Tank'), sword(c, 'Mage')],
    ['New Name', 60, 60, 5, 1, 7]);
  assert.deepEqual(c.imported.kept, [], 'nothing was edited here');
  assert.equal(autoImport(filled, { 1: snap(Date.now(), { level: 50 }) }, null), filled, 'once');
  // A party's other members are sent from captures of any age, and csim cannot tell which one is logged in.
  const party = mergeBridged(emptyStore(), { gameId: 1, name: 'Test Cow', legacyName: 'x', loadoutName: 'Tank', player, source: 'mwix-party-sim-launch' }).store;
  assert.equal(only(autoImport(party, { 1: snap(10, { level: 65 }) }, null)).attackLevel, 65);
  const next = only(autoImport(filled, { 1: snap(Date.now() + 60_000, { level: 61, sword: 8 }) }, null));
  assert.deepEqual([next.name, next.attackLevel, sword(next, 'Tank'), next.imported.kept], ['Test Cow', 61, 8, []]);
});

const slot = (hrid, triggers = [], level = 1) => (p) => withAbilities(p, p.abilities.map((a, i) => (i === 1 ? { hrid, triggers, level } : a)));
const TRIGGER = [{ conditionHrid: '/combat_trigger_conditions/current_hp', value: 5 }];

test('swapping an ability out and back is no edit; its triggers are remembered, and a trigger edit is one', () => {
  const gameData = { abilities: { '/abilities/smack': {}, '/abilities/poke': { defaultCombatTriggers: TRIGGER } } };
  const first = autoImport(emptyStore(), { 1: snap(10) }, gameData);
  const back = (triggers) => edit(edit(first, 'Tank', slot('/abilities/poke', triggers)), 'Tank', slot('/abilities/smack', [], 50));
  const poke = snap(20, { sword: 2 });
  poke.characterLoadoutMap.a.abilityMap = { 2: '/abilities/poke' };

  let c = only(autoImport(back(TRIGGER), { 1: snap(20, { sword: 2 }) }, gameData));
  assert.deepEqual([sword(c, 'Tank'), c.imported.kept], [2, []]);
  assert.deepEqual(c.loadouts.Tank.triggerMemory['/abilities/poke'], TRIGGER, 'still remembered');
  c = only(autoImport(back(TRIGGER), { 1: poke }, gameData));
  assert.deepEqual([c.loadouts.Tank.abilities[1].hrid, c.imported.kept], ['/abilities/poke', []], 'defaults left behind are no edit either');

  c = only(autoImport(edit(first, 'Tank', slot('/abilities/smack', TRIGGER, 50)), { 1: snap(20, { sword: 2 }) }, gameData));
  assert.deepEqual([sword(c, 'Tank'), c.imported.kept], [1, ['loadouts:Tank']]);
  const mine = [{ ...TRIGGER[0], value: 9 }];
  c = only(autoImport(back(mine), { 1: poke }, gameData));
  assert.deepEqual([c.loadouts.Tank.triggerMemory['/abilities/poke'], c.imported.kept], [mine, ['loadouts:Tank']], 'an edit on the ability the game now slots');
});

test('an ability tried before it was learned follows the game once learned; a typed level is kept', () => {
  const learned = (savedAt, level) => { const s = snap(savedAt); s.characterAbilities.push({ abilityHrid: '/abilities/poke', level }); return { 1: s }; };
  const first = autoImport(emptyStore(), { 1: snap(10) }, null);
  const level = (store, savedAt = 20) => { const c = only(autoImport(store, learned(savedAt, 5), null)); return [c.abilityLevels['/abilities/poke'], c.imported.kept.filter((p) => p.startsWith('ability'))]; };
  assert.deepEqual(level(edit(first, 'Tank', slot('/abilities/poke'))), [5, []]);
  assert.deepEqual(level(edit(first, 'Tank', slot('/abilities/poke', [], 20))), [20, ['abilityLevels:/abilities/poke']]);
  const taken = autoImport(first, learned(15, 4), null);
  assert.deepEqual(level(edit(taken, 'Tank', slot('/abilities/poke', [], 1))), [1, ['abilityLevels:/abilities/poke']], 'typed over the game\'s level');
});

test('the only character is saved as main only when a game snapshot says it is the user\'s', () => {
  const store = autoImport(emptyStore(), { 1: snap(10) }, null);
  const id = only(store).id;
  assert.deepEqual(ownMainRef(store, { 1: snap(10) }), { id, gameId: 1 });
  assert.deepEqual(ownMainRef(store, {}), { id, gameId: 1 }, 'the record of an import says so too');
  const { imported: _IMPORTED, ...linked } = only(store);
  assert.equal(ownMainRef(upsertCharacter(emptyStore(), linked), { 2: snap(10, { id: 2 }) }), null, 'from someone else\'s link');
  assert.equal(ownMainRef(upsertCharacter(emptyStore(), { id: 'typed', name: 'Typed' }), { 1: snap(10) }), null, 'no game id');
  assert.equal(ownMainRef(autoImport(store, { 2: snap(10, { id: 2, name: 'Alt' }) }, null), { 1: snap(10), 2: snap(10, { id: 2 }) }), null, 'two: no guess');
});

test('a shrine the game no longer lists is gone, unless it was set here', () => {
  const [force, tempo] = GUILD_COMBAT_BUFFS.map((b) => b.hrid);
  const shrines = (savedAt, map) => ({ 1: { ...snap(savedAt), characterGuildBuffMap: map } });
  let store = autoImport(emptyStore(), shrines(10, { [force]: { level: 4 } }), null);
  store = edit(store, 'Tank', (p) => ({ ...p, guildShrines: { ...p.guildShrines, [tempo]: 7 } }));
  assert.deepEqual(only(autoImport(store, { 1: snap(20) }, null)).guildShrines, { [force]: 4, [tempo]: 7 }, 'no map says nothing');
  store = autoImport(store, shrines(20, {}), null);
  assert.deepEqual(only(store).guildShrines, { [tempo]: 7 });
  assert.equal(only(autoImport(store, shrines(30, { [force]: { level: 5 } }), null)).guildShrines[force], 5);
});

test('the import record survives the store and never reaches a player', () => {
  const c = only(autoImport(emptyStore(), { 1: snap(10) }, null));
  assert.deepEqual(sanitizeCharacter(JSON.parse(JSON.stringify(c))).imported, c.imported);
  assert.ok(!('imported' in resolvePlayer(c, c.loadouts.Tank)));
});
