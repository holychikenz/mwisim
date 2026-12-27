// =============================================================================
// characterStore — the two-level character → loadouts model.
//
// These exercise ui/src/utils/characterStore.js, which is framework-free on
// purpose (no React, no Mantine, localStorage touched only inside function
// bodies) precisely so that this existing node:test harness can import it. The
// UI has no test runner of its own and is not getting one for this.
// =============================================================================
import test from 'node:test';
import assert from 'node:assert/strict';

// An in-memory localStorage, for the two persistence tests only. Installed
// before the module is imported, since the module reads the global lazily.
const __store = new Map();
globalThis.localStorage = {
  getItem: (k) => (__store.has(k) ? __store.get(k) : null),
  setItem: (k, v) => __store.set(k, String(v)),
  removeItem: (k) => __store.delete(k),
  clear: () => __store.clear()
};

const {
  LOADOUT_KEYS,
  createLoadout,
  sanitizeLoadout,
  sanitizeCharacter,
  resolvePlayer,
  splitPlayer,
  upsertCharacter,
  setLoadout,
  loadCharacters,
  saveCharacters,
  loadVersioned,
  emptyStore,
  resolveRef,
  createCharacter,
  mainCharacter,
  mainSlotRef,
  withAbilities,
  dropLegacyEmptyTriggers,
  TRIGGER_MEMORY_MARKER_KEY,
  talismansForSlot,
  withTalisman
} = await import('../../ui/src/utils/characterStore.js');
const {
  deleteLoadoutEverywhere,
  deleteCharacterEverywhere,
  renameLoadoutEverywhere
} = await import('../../ui/src/utils/refRepair.js');
const { ownsShrines } = await import('../../ui/src/utils/guildBuffs.js');
const { toPlayerDTO } = await import('../../ui/src/utils/playerDTO.js');
const { exportFormatToPlayer, playerToExportFormat } = await import('../../ui/src/utils/importSet.js');

const TRIGGER = { dependencyHrid: '/combat_trigger_dependencies/self' };
const SWORD = { itemHrid: '/items/cheese_sword', enhancementLevel: 4 };

function character(extra = {}) {
  return {
    id: 'c',
    name: 'c',
    staminaLevel: 1,
    intelligenceLevel: 1,
    attackLevel: 90,
    meleeLevel: 1,
    defenseLevel: 1,
    rangedLevel: 1,
    magicLevel: 1,
    houseRooms: { H: 8 },
    achievements: { A: true },
    personalBuffs: ['/items/tarnished_seal'],
    debuffOnLevelGap: 0,
    abilityLevels: { '/abilities/smack': 12 },
    guildShrines: {},
    ...extra
  };
}

function loadout(extra = {}) {
  return {
    equipment: { '/equipment_types/main_hand': SWORD },
    food: [{ itemHrid: '/items/donut', triggers: [] }, null, null],
    drinks: [null, null, null],
    abilities: [{ hrid: '/abilities/smack', triggers: [TRIGGER] }, null, null, null, null],
    triggerMemory: { '/abilities/smack': [TRIGGER] },
    talismans: [],
    ...extra
  };
}

function storeWith(c, loadouts) {
  return { schemaVersion: 2, characters: { c: { ...c, loadouts } } };
}

test('a loadout physically carries only loadout keys', () => {
  const out = sanitizeLoadout({
    equipment: {},
    food: [],
    drinks: [],
    abilities: [],
    triggerMemory: {},
    attackLevel: 99,
    houseRooms: { a: 1 },
    guildShrines: {},
    name: 'x'
  });
  assert.deepEqual(Object.keys(out).sort(), [...LOADOUT_KEYS].sort());
  assert.ok(!('attackLevel' in out));
  assert.ok(!('guildShrines' in out));
});

test('sanitizeCharacter sanitizes nested loadouts', () => {
  const clean = sanitizeCharacter({
    ...character(),
    loadouts: { tank: { ...loadout(), attackLevel: 5, houseRooms: { X: 1 } } }
  });
  assert.ok(!('attackLevel' in clean.loadouts.tank));
  assert.ok(!('houseRooms' in clean.loadouts.tank));
  assert.equal(clean.attackLevel, 90);
  assert.deepEqual(clean.houseRooms, { H: 8 });
});

test('resolvePlayer merges character and loadout into a flat player', () => {
  const flat = resolvePlayer(character(), loadout());
  assert.equal(flat.attackLevel, 90);
  assert.equal(flat.houseRooms.H, 8);
  assert.equal(flat.equipment['/equipment_types/main_hand'].itemHrid, '/items/cheese_sword');
  assert.equal(flat.abilities[0].level, 12);
  assert.deepEqual(flat.abilities[0].triggers, [TRIGGER]);
  // `hrid` stays synthetic and is stamped at DTO assembly, not here.
  assert.ok(!('hrid' in flat));
});

test('one character, two loadouts, one set of levels — no copy step', () => {
  let store = storeWith(character(), {
    tank: loadout(),
    mage: loadout({ equipment: {}, abilities: [null, null, null, null, null] })
  });
  const read = (name) =>
    resolvePlayer(store.characters.c, store.characters.c.loadouts[name]);
  assert.equal(read('tank').attackLevel, 90);
  assert.equal(read('mage').attackLevel, 90);

  // A SINGLE WRITE, touching no loadout at all.
  store = upsertCharacter(store, { ...store.characters.c, attackLevel: 99 });
  assert.equal(read('tank').attackLevel, 99);
  assert.equal(read('mage').attackLevel, 99);
  assert.ok(!('attackLevel' in store.characters.c.loadouts.tank));
});

test('a level cannot be written into a loadout', () => {
  let store = storeWith(character(), { tank: loadout() });
  store = setLoadout(store, 'c', 'tank', { ...loadout(), attackLevel: 5, guildShrines: { X: 9 } });
  const stored = store.characters.c.loadouts.tank;
  assert.ok(!('attackLevel' in stored));
  assert.ok(!('guildShrines' in stored));
  assert.equal(resolvePlayer(store.characters.c, stored).attackLevel, 90);
});

test('the character→loadouts structure round-trips through persistence', () => {
  localStorage.clear();
  const store = storeWith(character(), { tank: loadout(), mage: createLoadout() });
  saveCharacters(store);
  const { status, ...reloaded } = loadCharacters();
  assert.equal(status, 'ok');
  assert.deepEqual(reloaded, store);
  assert.equal(reloaded.schemaVersion, 2);
  assert.deepEqual(Object.keys(reloaded.characters.c.loadouts), ['tank', 'mage']);
});

test('audit3-11: a corrupt or future-version character store reports itself, and is set aside', () => {
  localStorage.clear();
  const future = JSON.stringify({ schemaVersion: 99, characters: { c: {} } });
  localStorage.setItem('csim_characters', future);
  const loaded = loadCharacters();
  assert.equal(loaded.status, 'incompatible');
  assert.deepEqual(loaded.characters, {});
  assert.equal(localStorage.getItem('csim_characters.v1'), future);
  localStorage.setItem('csim_characters', '{not json');
  assert.equal(loadCharacters().status, 'incompatible');
});

test('splitPlayer is the inverse of resolvePlayer', () => {
  const c = character();
  const l = loadout();
  const { character: back, loadout: backLoadout } = splitPlayer(resolvePlayer(c, l));
  assert.deepEqual(backLoadout, l);
  const { id, name, ...own } = c;
  assert.deepEqual(back, own);
});

test('the guildShrines tri-state survives the merge', () => {
  const absent = character();
  delete absent.guildShrines;
  const flatAbsent = resolvePlayer(absent, loadout());
  assert.equal('guildShrines' in flatAbsent, false);
  assert.equal(ownsShrines(flatAbsent), false);

  const flatEmpty = resolvePlayer(character({ guildShrines: {} }), loadout());
  assert.deepEqual(flatEmpty.guildShrines, {});
  assert.equal(ownsShrines(flatEmpty), true);

  const levels = { '/buff_types/guild_force': 5 };
  const flatOwned = resolvePlayer(character({ guildShrines: levels }), loadout());
  assert.deepEqual(flatOwned.guildShrines, levels);
  assert.equal(ownsShrines(flatOwned), true);
});

test('ability levels are character-owned, triggers are loadout-owned', () => {
  const otherTrigger = { dependencyHrid: '/combat_trigger_dependencies/target' };
  let store = storeWith(character(), {
    tank: loadout(),
    mage: loadout({
      abilities: [{ hrid: '/abilities/smack', triggers: [otherTrigger] }, null, null, null, null],
      triggerMemory: { '/abilities/smack': [otherTrigger] }
    })
  });
  const read = (n) => resolvePlayer(store.characters.c, store.characters.c.loadouts[n]);
  assert.equal(read('tank').abilities[0].level, 12);
  assert.equal(read('mage').abilities[0].level, 12);
  assert.deepEqual(read('tank').abilities[0].triggers, [TRIGGER]);
  assert.deepEqual(read('mage').abilities[0].triggers, [otherTrigger]);

  // One write to the CHARACTER moves both.
  store = upsertCharacter(store, {
    ...store.characters.c,
    abilityLevels: { '/abilities/smack': 20 }
  });
  assert.equal(read('tank').abilities[0].level, 20);
  assert.equal(read('mage').abilities[0].level, 20);

  // One write to a LOADOUT moves only that loadout.
  const third = { dependencyHrid: '/combat_trigger_dependencies/party' };
  store = setLoadout(store, 'c', 'tank', {
    ...store.characters.c.loadouts.tank,
    abilities: [{ hrid: '/abilities/smack', triggers: [third] }, null, null, null, null]
  });
  assert.deepEqual(read('tank').abilities[0].triggers, [third]);
  assert.deepEqual(read('mage').abilities[0].triggers, [otherTrigger]);
});

test('a resolved player produces a clean DTO', () => {
  const dto = toPlayerDTO(resolvePlayer(character({ game: { id: 7, name: 'c' } }), loadout()), { hrid: 'player3' });
  assert.equal(dto.hrid, 'player3');
  assert.ok(!('game' in dto));
  assert.ok(!('abilityMemory' in dto));
  assert.ok(!('loadouts' in dto));
  assert.ok(!('name' in dto));
  assert.ok(!('id' in dto));
  assert.equal(dto.abilities[0].level, 12);
  assert.equal(dto.equipment['/equipment_types/main_hand'].hrid, '/items/cheese_sword');
});

test('a saved or imported enhancement level reaches the engine as a whole number in 0..20', () => {
  const dtoLevel = (enhancementLevel) => toPlayerDTO({
    equipment: { '/equipment_types/main_hand': { itemHrid: '/items/cheese_sword', enhancementLevel } }
  }).equipment['/equipment_types/main_hand'].enhancementLevel;
  assert.equal(dtoLevel(5.5), 6);
  assert.equal(dtoLevel(25), 20);
  assert.equal(dtoLevel(-1), 0);
  assert.equal(dtoLevel(undefined), 0);
  assert.equal(dtoLevel('x'), 0);
  const imported = exportFormatToPlayer({ player: { equipment: [
    { itemLocationHrid: '/item_locations/main_hand', itemHrid: '/items/cheese_sword', enhancementLevel: 5.5 }
  ] } }, 1);
  assert.equal(imported.equipment['/equipment_types/main_hand'].enhancementLevel, 6);
});

test('imported talismans keep only well-formed lines and their belt slots', () => {
  const { talismans } = exportFormatToPlayer({ talismans: [
    null, { modifiers: [{ hrid: '/talisman_modifiers/smite', grade: '2' }, { hrid: '/talisman_modifiers/echo', grade: 3, x: 1 }] }, {}
  ] }, 1);
  assert.deepEqual(talismans, [{ modifiers: [] }, { modifiers: [{ hrid: '/talisman_modifiers/echo', grade: 3 }] }, { modifiers: [] }]);
});

test('the version gate backs up rather than mangles', () => {
  localStorage.clear();
  const FALLBACK = { schemaVersion: 2, party: {}, selectedPlayers: [1] };
  const legacy = JSON.stringify({ players: { 1: { attackLevel: 7 } }, selectedPlayers: [1] });
  localStorage.setItem('csim_player_data', legacy);

  const first = loadVersioned('csim_player_data', 2, FALLBACK);
  assert.deepEqual(first.data, FALLBACK);
  assert.equal(first.status, 'incompatible');
  assert.equal(localStorage.getItem('csim_player_data.v1'), legacy);

  // Now a v2 blob: read straight through, backup untouched.
  const fresh = JSON.stringify({ schemaVersion: 2, party: { 1: null } });
  localStorage.setItem('csim_player_data', fresh);
  const second = loadVersioned('csim_player_data', 2, FALLBACK);
  assert.equal(second.status, 'ok');
  assert.deepEqual(second.data, JSON.parse(fresh));
  assert.equal(localStorage.getItem('csim_player_data.v1'), legacy);
  assert.deepEqual(emptyStore(), { schemaVersion: 2, characters: {} });
});

// =============================================================================
// REFERENCE REPAIR (utils/refRepair.js) — the two holders, mended together.
//
// A `{characterId, loadoutName}` reference is held in exactly two places: the
// five party slots and the guild-trial roster (with `selectedEntryId` riding
// along). Before refRepair.js each mutation site mended one of them and forgot
// the other, in opposite directions. These pin the one rule.
// =============================================================================

/** Every live reference in a world, both holders at once. */
const allRefs = (world) =>
  Object.values(world.party || {}).filter(Boolean).concat(world.roster || []);

function refWorld() {
  const store = storeWith(character(), { tank: loadout(), mage: loadout({ equipment: {} }) });
  return {
    characters: store,
    party: {
      1: { characterId: 'c', loadoutName: 'tank' },
      2: { characterId: 'c', loadoutName: 'tank' },
      3: { characterId: 'c', loadoutName: 'mage' },
      4: null,
      5: null
    },
    roster: [
      { id: 'r1', characterId: 'c', loadoutName: 'tank', count: 20 },
      { id: 'r2', characterId: 'c', loadoutName: 'mage', count: 1 }
    ],
    selectedEntryId: 'r1'
  };
}

test('after renameLoadout no live reference anywhere still names the old key', () => {
  const world = refWorld();
  const next = renameLoadoutEverywhere(world, 'c', 'tank', 'bruiser');

  assert.equal(next.name, 'bruiser');
  const loadouts = next.characters.characters.c.loadouts;
  assert.ok(!('tank' in loadouts));
  assert.ok('bruiser' in loadouts);
  // Renaming must not reshuffle the picker.
  assert.deepEqual(Object.keys(loadouts), ['bruiser', 'mage']);

  // THE PARTY — the holder the app's only rename entry point never touched.
  assert.equal(next.party[1].loadoutName, 'bruiser');
  assert.equal(next.party[2].loadoutName, 'bruiser');
  assert.equal(next.party[3].loadoutName, 'mage');
  assert.equal(next.party[4], null);

  assert.equal(next.roster.find(r => r.id === 'r1').loadoutName, 'bruiser');
  assert.deepEqual(next.roster.find(r => r.id === 'r2'), world.roster[1]);
  assert.equal(next.selectedEntryId, 'r1');

  assert.ok(allRefs(next).every(r => r.loadoutName !== 'tank'));
  assert.ok(allRefs(next).every(r => resolveRef(next.characters, r) !== null));
});

test('after deleteLoadout every reference to it is dropped from BOTH holders', () => {
  const world = refWorld();
  const next = deleteLoadoutEverywhere(world, 'c', 'tank');

  assert.deepEqual(Object.keys(next.characters.characters.c.loadouts), ['mage']);
  // DROPPED, never repointed: a slot that wore it goes empty rather than being
  // silently re-geared into a loadout the user never chose for it.
  assert.equal(next.party[1], null);
  assert.equal(next.party[2], null);
  assert.deepEqual(next.party[3], { characterId: 'c', loadoutName: 'mage' });
  assert.deepEqual(next.roster.map(r => r.id), ['r2']);
  assert.equal(next.selectedEntryId, 'r2');
  assert.ok(allRefs(next).every(r => resolveRef(next.characters, r) !== null));
});

test('deleting the last loadout leaves a wearable character and no dangling refs', () => {
  const store = storeWith({ ...character(), id: 'd', name: 'd' }, { solo: loadout() });
  const world = {
    characters: { schemaVersion: 2, characters: { d: store.characters.c } },
    party: { 1: { characterId: 'd', loadoutName: 'solo' }, 2: null, 3: null, 4: null, 5: null },
    roster: [{ id: 'r', characterId: 'd', loadoutName: 'solo', count: 1 }],
    selectedEntryId: 'r'
  };
  const next = deleteLoadoutEverywhere(world, 'd', 'solo');

  // deleteLoadout recreates `default` so the character stays wearable — but
  // that is NOT a place to repoint the old references at. The user re-binds.
  assert.deepEqual(Object.keys(next.characters.characters.d.loadouts), ['default']);
  assert.equal(next.party[1], null);
  assert.deepEqual(next.roster, []);
  assert.equal(next.selectedEntryId, null);
});

test('after deleteCharacter no reference to it survives', () => {
  const c = { ...character(), loadouts: { tank: loadout() } };
  const d = { ...character(), id: 'd', name: 'd', loadouts: { default: loadout() } };
  const world = {
    characters: { schemaVersion: 2, characters: { c, d } },
    party: {
      1: { characterId: 'c', loadoutName: 'tank' },
      2: { characterId: 'd', loadoutName: 'default' },
      3: null,
      4: null,
      5: null
    },
    roster: [
      { id: 'r1', characterId: 'c', loadoutName: 'tank', count: 20 },
      { id: 'r2', characterId: 'd', loadoutName: 'default', count: 1 }
    ],
    selectedEntryId: 'r1'
  };
  const next = deleteCharacterEverywhere(world, 'c');

  assert.ok(!('c' in next.characters.characters));
  assert.ok('d' in next.characters.characters);
  assert.equal(next.party[1], null);
  assert.deepEqual(next.party[2], { characterId: 'd', loadoutName: 'default' });
  assert.deepEqual(next.roster.map(r => r.id), ['r2']);
  assert.equal(next.selectedEntryId, 'r2');
  assert.ok(allRefs(next).every(r => resolveRef(next.characters, r) !== null));
});

test('renaming a character needs no repair — references key off id, not name', () => {
  const world = refWorld();
  // The exact App.jsx handleRenameCharacter idiom.
  const next = upsertCharacter(world.characters, {
    ...world.characters.characters.c,
    name: 'Renamed'
  });

  assert.equal(next.characters.c.id, 'c');
  assert.equal(next.characters.c.name, 'Renamed');
  assert.ok(!('renamed' in next.characters));
  assert.deepEqual(Object.keys(next.characters), ['c']);
  // Every reference still resolves, so there is nothing for a
  // `renameCharacterEverywhere` to do — and none is written.
  assert.ok(allRefs(world).every(r => resolveRef(next, r) !== null));
  assert.equal(resolveRef(next, world.party[1]).attackLevel, 90);
  assert.ok(createCharacter({ ownsShrines: false }).guildShrines === undefined);
});

test('both former half-repairs, one rule', () => {
  const base = {
    characters: {
      schemaVersion: 2,
      characters: { e: { ...character(), id: 'e', name: 'e', loadouts: { a: loadout(), b: loadout() } } }
    },
    party: { 1: { characterId: 'e', loadoutName: 'a' }, 2: null, 3: null, 4: null, 5: null },
    roster: [{ id: 'x', characterId: 'e', loadoutName: 'b', count: 1 }],
    selectedEntryId: 'x'
  };

  // (a) referenced ONLY by a party slot — the holder App's handler forgot.
  const a = deleteLoadoutEverywhere(base, 'e', 'a');
  assert.equal(a.party[1], null);
  assert.deepEqual(a.roster, base.roster);

  // (b) referenced ONLY by a roster row — the holder LoadoutManager forgot.
  const b = deleteLoadoutEverywhere(base, 'e', 'b');
  assert.deepEqual(b.roster, []);
  assert.deepEqual(b.party[1], { characterId: 'e', loadoutName: 'a' });
  assert.equal(b.selectedEntryId, null);
});

// REGRESSION (P1-A). `deleteLoadout` keeps a character wearable by re-creating
// a blank `default` when its last loadout goes. A sweep that drops references
// by RESOLVABILITY therefore drops nothing here — the name springs back before
// the sweep runs — and every reference stays bound to empty gear. That is the
// ordinary state of a freshly imported character, and it simulates silently
// wrong rather than failing: no crash, no empty slot, just naked numbers.
test('deleting a sole `default` loadout drops its references despite the blank re-creation', () => {
  const store = upsertCharacter(
    { schemaVersion: 2, characters: {} },
    { ...createCharacter({ name: 'hero', id: 'hero' }), attackLevel: 90 }
  );
  assert.deepEqual(Object.keys(store.characters.hero.loadouts), ['default']);

  const world = {
    characters: store,
    party: {
      1: { characterId: 'hero', loadoutName: 'default' },
      2: { characterId: 'hero', loadoutName: 'default' },
      3: null, 4: null, 5: null
    },
    roster: [{ id: 'r1', characterId: 'hero', loadoutName: 'default', count: 20 }],
    selectedEntryId: 'r1'
  };

  const next = deleteLoadoutEverywhere(world, 'hero', 'default');

  // The blank re-creation still happens — the character stays wearable, and
  // this test pins that interaction rather than wishing it away.
  assert.deepEqual(Object.keys(next.characters.characters.hero.loadouts), ['default']);
  assert.ok(next.characters.characters.hero.loadouts.default);

  // But NOTHING may still be bound to it, in EITHER holder.
  assert.equal(next.party[1], null);
  assert.equal(next.party[2], null);
  assert.deepEqual(next.roster, []);
  assert.equal(next.selectedEntryId, null);
  assert.equal(allRefs(next).length, 0);

  // The character itself survives, levels intact — a delete of one loadout is
  // not a delete of the character.
  assert.equal(next.characters.characters.hero.attackLevel, 90);
});

// =============================================================================
// THE MAIN CHARACTER (header chip) — resolved from a remembered { id, gameId }.
// =============================================================================

function twoStore() {
  let s = upsertCharacter(emptyStore(), { id: 'bob', name: 'bob', loadouts: { default: createLoadout() } });
  s = upsertCharacter(s, { id: 'alicia', name: 'alicia', game: { id: 1, name: 'alicia' }, loadouts: { default: createLoadout() } });
  return s;
}

test('mainCharacter: by game id first, then store id, else the only character', () => {
  const s = twoStore();
  assert.equal(mainCharacter(s, { id: 'bob' }).id, 'bob');
  // alice was re-imported as alicia (same game id): the choice follows her.
  assert.equal(mainCharacter(s, { id: 'alice', gameId: 1 }).id, 'alicia');
  assert.equal(mainCharacter(s, { id: 'gone' }), null, 'stale ref with two characters: no guess');
  assert.equal(mainCharacter(s, null), null);
  assert.equal(mainCharacter(s, { id: '__proto__' }), null);
  const onlyBob = upsertCharacter(emptyStore(), { id: 'bob', name: 'bob' });
  assert.equal(mainCharacter(onlyBob, { id: 'gone' }).id, 'bob');
  assert.equal(mainCharacter(emptyStore(), { id: 'bob' }), null);
  assert.equal(mainCharacter(undefined, undefined), null);
});

test('mainSlotRef: main in its first loadout, else null', () => {
  const s = upsertCharacter(emptyStore(), {
    id: 'a', name: 'a', loadouts: { tank: createLoadout(), mage: createLoadout() }
  });
  assert.deepEqual(mainSlotRef(s, { id: 'a' }), { characterId: 'a', loadoutName: 'tank' });
  assert.equal(mainSlotRef(emptyStore(), { id: 'a' }), null);
});

test('game identity is optional: absent stays absent, a non-object is dropped', () => {
  assert.ok(!('game' in sanitizeCharacter(character())));
  assert.ok(!('game' in sanitizeCharacter(character({ game: 42 }))));
  assert.deepEqual(sanitizeCharacter(character({ game: { id: 7, name: 'c' } })).game, { id: 7, name: 'c' });
});

test('withAbilities: a swapped-in ability lands in the slot and the memory, and splitPlayer stores its triggers and level', () => {
  const c = character({ abilityLevels: { a: 3 } });
  const player = resolvePlayer(c, loadout({ abilities: [null, null, null, null, null], triggerMemory: {} }));
  const next = withAbilities(player, [null, { hrid: '/abilities/cleave', level: 7, triggers: [TRIGGER] }, null, null, null]);
  assert.equal(next.abilities[1].hrid, '/abilities/cleave');
  const { character: split, loadout: out } = splitPlayer(next);
  assert.equal(split.abilityLevels['/abilities/cleave'], 7);
  assert.deepEqual(out.triggerMemory['/abilities/cleave'], [TRIGGER]);
  assert.equal(split.abilityLevels.a, 3);
});

test('trigger memory: an ability never set up in this loadout stays unset through an edit; a deliberate [] survives', () => {
  const c = character({ abilityLevels: { '/abilities/smack': 12, '/abilities/cleave': 8, '/abilities/maim': 3 } });
  const l = loadout({ triggerMemory: { '/abilities/smack': [TRIGGER], '/abilities/maim': [] } });
  const player = resolvePlayer(c, l);
  assert.equal(player.abilityMemory['/abilities/cleave'].triggers, undefined);
  const { loadout: out } = splitPlayer(player);
  assert.equal(Object.hasOwn(out.triggerMemory, '/abilities/cleave'), false); // was []
  assert.deepEqual(out.triggerMemory['/abilities/maim'], []);
  assert.deepEqual(out.triggerMemory['/abilities/smack'], [TRIGGER]);
});

test('legacy trigger memory: a stored [] for an ability not slotted in that loadout is dropped once; slotted ones are untouched', () => {
  const legacy = loadout({
    abilities: [{ hrid: '/abilities/smack', triggers: [] }, null, null, null, null],
    triggerMemory: { '/abilities/smack': [], '/abilities/cleave': [], '/abilities/maim': [TRIGGER] }
  });
  const store = storeWith(character(), { a: legacy });
  const out = dropLegacyEmptyTriggers(store);
  assert.deepEqual(out.characters.c.loadouts.a.triggerMemory, { '/abilities/smack': [], '/abilities/maim': [TRIGGER] });
  assert.deepEqual(store.characters.c.loadouts.a.triggerMemory['/abilities/cleave'], []); // not mutated

  __store.clear();
  __store.set('csim_characters', JSON.stringify(store));
  assert.equal(Object.hasOwn(loadCharacters().characters.c.loadouts.a.triggerMemory, '/abilities/cleave'), false);
  assert.equal(Object.hasOwn(JSON.parse(__store.get('csim_characters')).characters.c.loadouts.a.triggerMemory, '/abilities/cleave'), false);
  assert.ok(__store.get(TRIGGER_MEMORY_MARKER_KEY));
  // Once only: a [] written after the cleanup is deliberate and is kept.
  __store.set('csim_characters', JSON.stringify(store));
  assert.deepEqual(loadCharacters().characters.c.loadouts.a.triggerMemory['/abilities/cleave'], []);
  // A first load with nothing stored marks it done without writing a store.
  __store.clear();
  loadCharacters();
  assert.ok(__store.get(TRIGGER_MEMORY_MARKER_KEY));
  assert.equal(__store.has('csim_characters'), false);
  __store.clear();
});

test('inventory is optional: absent stays absent, a non-array is dropped, a list is kept; never in a player', () => {
  assert.ok(!('inventory' in sanitizeCharacter(character())));
  assert.ok(!('inventory' in sanitizeCharacter(character({ inventory: { a: 1 } }))));
  const inventory = [{ itemHrid: '/items/donut', enhancementLevel: 0, count: 3 }];
  assert.deepEqual(sanitizeCharacter(character({ inventory })).inventory, inventory);
  assert.ok(!('inventory' in resolvePlayer(character({ inventory }), loadout())));
});

test('legacy trigger memory: a set exported before the [] rule loses its unslotted []; a set stamped since keeps them; levels stay', () => {
  const abilityMemory = {
    '/abilities/smack': { level: 12, triggers: [] },
    '/abilities/cleave': { level: 8, triggers: [] },
    '/abilities/maim': { level: 3, triggers: [TRIGGER] }
  };
  const set = { player: {}, abilities: [{ abilityHrid: '/abilities/smack', level: 12 }], abilityMemory };
  const old = splitPlayer(exportFormatToPlayer(set, 1));
  assert.deepEqual(old.loadout.triggerMemory, { '/abilities/smack': [], '/abilities/maim': [TRIGGER] });
  assert.equal(old.character.abilityLevels['/abilities/cleave'], 8);
  const stamped = splitPlayer(exportFormatToPlayer({ ...set, abilityMemoryVersion: 2 }, 1));
  assert.deepEqual(stamped.loadout.triggerMemory['/abilities/cleave'], []);
  assert.equal(playerToExportFormat(resolvePlayer(character(), loadout()), 'z', 0, 24).abilityMemoryVersion, 2);
});

test('finding 11: re-saving what another tab saved writes the same text, so two tabs cannot ping-pong', async () => {
  const { loadSession, saveSession, SESSION_KEY } = await import('../../ui/src/utils/session.js');
  const { loadGuildTrialState, saveGuildTrialState, GUILD_TRIAL_KEY } = await import('../../ui/src/utils/roster.js');
  localStorage.clear();
  // One round: an un-normalised blob (no ids, no counts, a partial config) settles after the first re-save.
  const settles = (key, raw, resave) => {
    localStorage.setItem(key, raw);
    resave();
    const once = localStorage.getItem(key);
    resave();
    assert.equal(localStorage.getItem(key), once);
  };
  saveCharacters(storeWith(character(), { tank: loadout(), mage: createLoadout() }));
  settles('csim_characters', localStorage.getItem('csim_characters'), () => {
    const { status, ...store } = loadCharacters();
    assert.equal(status, 'ok');
    saveCharacters(store);
  });
  const session = { party: { 1: { characterId: 'c', loadoutName: 'tank' }, 2: null, 3: null, 4: null, 5: null },
    selectedPlayers: [1], zone: '/actions/combat/swamp_planet', difficultyTier: 2, duration: 42,
    zoneWorkers: '', dungeonRuns: 10, maxRunHours: 3 };
  saveSession(session);
  const savedSession = localStorage.getItem(SESSION_KEY);
  settles(SESSION_KEY, savedSession, () => saveSession(loadSession().data));
  assert.equal(localStorage.getItem(SESSION_KEY), savedSession);
  settles(GUILD_TRIAL_KEY,
    JSON.stringify({ schemaVersion: 2, roster: [{ characterId: 'c', loadoutName: 'tank' }, { characterId: 'c', loadoutName: 'tank' }],
      trialConfig: { iterations: 5 } }),
    () => saveGuildTrialState(loadGuildTrialState().data));
});

test('a future-version session or trial blob reports incompatible, so another tab\'s copy is not taken', async () => {
  const { loadSession, SESSION_KEY } = await import('../../ui/src/utils/session.js');
  const { loadGuildTrialState, GUILD_TRIAL_KEY } = await import('../../ui/src/utils/roster.js');
  localStorage.clear();
  localStorage.setItem(SESSION_KEY, JSON.stringify({ schemaVersion: 99, party: {} }));
  localStorage.setItem(GUILD_TRIAL_KEY, JSON.stringify({ schemaVersion: 99, roster: [] }));
  assert.equal(loadSession().status, 'incompatible');
  assert.equal(loadGuildTrialState().status, 'incompatible');
});

test('an older build never writes over a newer build\'s saved data; older and corrupt blobs are still overwritten', async () => {
  const { saveSession, SESSION_KEY, SESSION_VERSION } = await import('../../ui/src/utils/session.js');
  const { saveGuildTrialState, GUILD_TRIAL_KEY, TRIAL_SCHEMA_VERSION } = await import('../../ui/src/utils/roster.js');
  const { CHARACTERS_KEY, SCHEMA_VERSION } = await import('../../ui/src/utils/characterStore.js');
  const saves = [
    [SESSION_KEY, SESSION_VERSION, () => saveSession({ party: {} })],
    [GUILD_TRIAL_KEY, TRIAL_SCHEMA_VERSION, () => saveGuildTrialState({ roster: [] })],
    [CHARACTERS_KEY, SCHEMA_VERSION, () => saveCharacters(emptyStore())]
  ];
  for (const [key, version, save] of saves) {
    localStorage.clear();
    const newer = JSON.stringify({ schemaVersion: version + 1, keep: 'me' });
    localStorage.setItem(key, newer);
    save();
    assert.equal(localStorage.getItem(key), newer, `${key}: newer survives`);
    for (const stale of [JSON.stringify({ schemaVersion: version - 1 }), '{not json']) {
      localStorage.setItem(key, stale);
      save();
      assert.equal(JSON.parse(localStorage.getItem(key)).schemaVersion, version, `${key}: ${stale} overwritten`);
    }
  }
  localStorage.clear();
});

test('two incompatible reads leave the first set-aside copy intact', () => {
  localStorage.clear();
  const legacy = JSON.stringify({ players: {} });
  localStorage.setItem('csim_player_data', legacy);
  loadVersioned('csim_player_data', 2, {});
  localStorage.setItem('csim_player_data', JSON.stringify({ schemaVersion: 3 }));
  assert.equal(loadVersioned('csim_player_data', 2, {}).status, 'incompatible');
  assert.equal(localStorage.getItem('csim_player_data.v1'), legacy);
  localStorage.clear();
});

test('talismans survive a store write and the resolve/split round trip; none means no DTO key', () => {
  const talismans = [{ modifiers: [] }, { modifiers: [{ hrid: '/talisman_modifiers/smite', grade: 3 }] }];
  const lo = sanitizeLoadout({ ...createLoadout(), talismans });
  assert.deepEqual(lo.talismans, talismans);
  const p = resolvePlayer(createCharacter(), lo);
  assert.deepEqual(p.talismans, talismans);
  assert.deepEqual(splitPlayer(p).loadout.talismans, talismans);
  assert.ok(!('talismans' in resolvePlayer(createCharacter(), createLoadout())));
});

test('withTalisman keeps belt slots in place and drops trailing empty talismans', () => {
  const smite = [{ hrid: '/talisman_modifiers/smite', grade: 3 }];
  const third = withTalisman({}, 2, smite);
  assert.deepEqual(third.talismans, [{ modifiers: [] }, { modifiers: [] }, { modifiers: smite }]);
  const both = withTalisman(third, 0, smite);
  assert.deepEqual(withTalisman(both, 2, []).talismans, [{ modifiers: smite }]);
  assert.deepEqual(withTalisman(third, 2, []).talismans, []);
  assert.deepEqual(third.talismans[0], { modifiers: [] }, 'the input is not mutated');
});

test('talismansForSlot: distinct owned talismans, less the copies worn in other slots', () => {
  const t = (name) => ({ modifiers: [{ hrid: `/talisman_modifiers/${name}`, grade: 1 }] });
  const owned = [t('smite'), t('smite'), t('echo')];
  const names = (worn, i) => talismansForSlot(owned, worn, i).map(m => m[0].hrid.split('/').pop());
  assert.deepEqual(names([], 0), ['smite', 'echo']);
  assert.deepEqual(names([t('smite'), t('echo')], 0), ['smite'], 'a second copy stays on offer');
  assert.deepEqual(names([t('smite'), t('smite')], 2), ['echo']);
  assert.deepEqual(talismansForSlot(undefined, undefined, 0), []);
});
