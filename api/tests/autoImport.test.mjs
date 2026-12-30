// The auto-import: the store follows the game snapshots, except where it was edited here.
import test from 'node:test';
import assert from 'node:assert/strict';

const { autoImport, gameCharacter, pieceLabel } = await import('../../ui/src/utils/autoImport.js');
const { emptyStore, mergeImportedCharacter, resolvePlayer, sanitizeCharacter, setLoadout, splitPlayer, upsertCharacter } = await import('../../ui/src/utils/characterStore.js');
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
  assert.equal(after('mwix').attackLevel, 61);
  assert.equal(after('mwix').houseRooms['/house_rooms/dairy_barn'], 3, 'left out by MWIX is not deleted here');
  assert.equal(after('mwix', Date.now()).attackLevel, 60, 'the snapshot of the last game load is older');
  assert.equal(after('csim share link').attackLevel, 60);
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
