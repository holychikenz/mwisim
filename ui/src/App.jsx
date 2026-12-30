import { useState, useCallback, useEffect, useMemo, useRef, Suspense } from 'react';
import {
  AppShell,
  Group,
  Stack,
  Title,
  Text,
  Badge,
  Tabs,
  Checkbox,
  ScrollArea,
  Alert,
  Center,
  Divider,
  Paper,
  CloseButton,
  Collapse,
  UnstyledButton,
  Burger,
  Loader,
  Modal,
  Button,
  NumberInput,
  Switch
} from '@mantine/core';
import { Select } from './components/SearchSelect';
import { useDisclosure, useMediaQuery } from '@mantine/hooks';
import { useGameData } from './hooks/useGameData';
import { TEST_BUILD, DATA_VERSION } from './utils/server.js';
import { useSimulation } from './hooks/useSimulation';
import { useAllZones } from './hooks/useAllZones';
import { useZoneFinder } from './hooks/useZoneFinder';
import { finderVariants } from './utils/zoneProgress';
import { useTriggerOptimizer } from './hooks/useTriggerOptimizer';
import { useEquipmentOptimizer } from './hooks/useEquipmentOptimizer';
import { useLoadoutOptimizer } from './hooks/useLoadoutOptimizer';
import { useAbilityOptimizer } from './hooks/useAbilityOptimizer';
import { useProgressOptimizer } from './hooks/useProgressOptimizer';
import { useSwapOptimizer } from './hooks/useSwapOptimizer';
import { useLabBuild, useLabRun } from './hooks/useLabTools';
import { useSnapshots } from './hooks/useSnapshots';
import { SNAPSHOTS_KEY } from './utils/characterSnapshots';
import { autoImport, gameChanges, gameVersion, pieceLabel, takeGame } from './utils/autoImport';
import { usePrices } from './hooks/usePrices';
import { usePersistentState, isBool } from './hooks/usePersistentState';
import { exportFormatToPlayer } from './utils/importSet';
import { readMwixBridgePayload, clearMwixBridgeHash, partyFromBridgePayload, mergeBridged } from './utils/mwixBridge';
import {
  readRosterLinkValue,
  decodeRosterLinkValue,
  validateRosterPayload,
  clearRosterLinkHash
} from './utils/rosterBridge';
import { HeaderControls, GlobalBuffsCard } from './components/HeaderControls';
import { PartyRail } from './components/PartyRail';
import { MainCharacterChip } from './components/MainCharacterChip';
import { PlayerConfig } from './components/PlayerConfig';
import { SimulationResults } from './components/SimulationResults';
import { ImportExport } from './components/ImportExport';
import { ProgressBar } from './components/ProgressBar';
import { LoadoutManager } from './components/LoadoutManager';
import { CharacterImport } from './components/CharacterImport';
import { ChunkBoundary } from './components/ChunkBoundary';
import { retryableLazy } from './utils/retryableLazy';
import { ROBOBURBLE_ENABLED } from './assistant/enabled';
import { TextInput } from '@mantine/core';
import { toPlayerDTO } from './utils/playerDTO';
import { withLevelGapDebuff } from './utils/combatLevel';
import { resolvePlayerExtraBuffs, sealsApply } from './utils/playerBuffs';
import { resolveGuildBuildingBuffs, GUILD_COMBAT_BUFFS } from './utils/guildBuffs';
import { shrineLevelsFrom } from './utils/characterToStore';
import {
  makeId,
  loadGuildTrialState,
  saveGuildTrialState,
  normalizeRoster,
  refKey,
  rosterSize,
  clampCount,
  DEFAULT_TRIAL_CONFIG,
  GUILD_TRIAL_KEY,
  trialIterations,
  trialParticipants
} from './utils/roster';
import {
  CHARACTERS_KEY,
  createCharacter,
  dropLegacyEmptyMemory,
  emptyStore,
  loadCharacters,
  mainCharacter,
  mainSlotRef,
  ownMainRef,
  mergeImportedCharacter,
  resolveRef,
  saveCharacters,
  setLoadout,
  splitPlayer,
  uniqueLoadoutName,
  upsertCharacter,
  withAbilities
} from './utils/characterStore';
import {
  DEFAULT_ABILITY_OPT_CONFIG,
  DEFAULT_LOADOUT_OPT_CONFIG,
  DEFAULT_PROGRESS_OPT_CONFIG,
  DEFAULT_SWAP_OPT_CONFIG,
  applyAbilityChanges,
  applySwapChanges,
  isAbilityOptConfig,
  isLoadoutOptConfig,
  isProgressOptConfig,
  isSwapOptConfig,
  loadoutCandidates,
  pickSubjectSlot,
  progressColumns,
  samePayload,
  nextPartyStep,
  prunedAfterTurn,
  headlineRow
} from './utils/candidateOptimizer';
// The ONE atomic repair: party AND roster (AND the trial selection) rewritten
// together, so neither holder can be mended at the other's expense.
import {
  deleteCharacterEverywhere,
  deleteLoadoutEverywhere,
  renameLoadoutEverywhere
} from './utils/refRepair';
import { migrateLegacyLoadouts } from './utils/orphanMigration';
import { buildConsumableCosts, buildDropCreditCosts, describeConsumableCosts } from './utils/consumableCosts';
import {
  loadTriggerOptState,
  saveTriggerOptState,
  toAddress,
  toStages,
  triggerKey
} from './utils/triggerOptimizer';
import {
  loadEquipmentOptState,
  saveEquipmentOptState,
  toScan
} from './utils/equipmentOptimizer';
import { isTool, toTargetPayload } from './utils/optimizerTarget';
import {
  DEFAULT_LAB_PLAN, buildLoadout, buildName, gameLabConfig, isLabGear, isLabPicks, isLabPlan, labPayload, monsterKits
} from './utils/labPlan';
import { LAB_MONSTERS } from '../../shared/labyrinth.js';
import { loadSession, SESSION_KEY } from './utils/session';
import {
  DEFAULT_ZONE_HRID,
  simulableZones,
  zoneTiers,
  maxTierFor,
  resolveZoneHrid,
  clampTier,
  findZone
} from './utils/zones';
import { clampDuration, clampRunCount, clampRunHours, clampZoneWorkers } from '../../shared/dungeonRuns.js';
import {
  comboKey,
  parseComboKey,
  loadAllZonesState,
  saveAllZonesState,
  defaultWorkerCount,
  DEFAULT_SWEEP_HOURS
} from './utils/allZones';

// Mode-specific views load on demand: each becomes its own chunk, fetched the
// first time its mode (or the All Zones picker) is opened. The element types
// are module-level constants, so a re-run never remounts them.
const lazyNamed = (load, name) => retryableLazy(() => load().then(m => ({ default: m[name] })));
const AllZonesModal = lazyNamed(() => import('./components/AllZonesModal'), 'AllZonesModal');
const AllZonesResults = lazyNamed(() => import('./components/AllZonesResults'), 'AllZonesResults');
const GuildTrialResults = lazyNamed(() => import('./components/GuildTrialResults'), 'GuildTrialResults');
const GuildTrialPanel = lazyNamed(() => import('./components/GuildTrialPanel'), 'GuildTrialPanel');
const TriggerOptimizerPanel = lazyNamed(() => import('./components/TriggerOptimizerPanel'), 'TriggerOptimizerPanel');
const TriggerOptimizerResults = lazyNamed(() => import('./components/TriggerOptimizerResults'), 'TriggerOptimizerResults');
// Lazy so that, with the flag off, none of the assistant ships in the main chunk.
const Roboburble = lazyNamed(() => import('./assistant/Roboburble'), 'Roboburble');
const EquipmentOptimizerPanel = lazyNamed(() => import('./components/EquipmentOptimizerPanel'), 'EquipmentOptimizerPanel');
const EquipmentOptimizerResults = lazyNamed(() => import('./components/EquipmentOptimizerResults'), 'EquipmentOptimizerResults');
const CandidateOptimizerPanel = lazyNamed(() => import('./components/CandidateOptimizerPanel'), 'CandidateOptimizerPanel');
const AbilitySearchOptions = lazyNamed(() => import('./components/CandidateOptimizerPanel'), 'AbilitySearchOptions');
const ProgressOptions = lazyNamed(() => import('./components/CandidateOptimizerPanel'), 'ProgressOptions');
const LabPanel = lazyNamed(() => import('./components/LabPanel'), 'LabPanel');
const LabRunResults = lazyNamed(() => import('./components/LabResults'), 'LabRunResults');
const LabBuildResults = lazyNamed(() => import('./components/LabResults'), 'LabBuildResults');
const SwapOptions = lazyNamed(() => import('./components/CandidateOptimizerPanel'), 'SwapOptions');
const CandidateResults = lazyNamed(() => import('./components/CandidateResults'), 'CandidateResults');
const ZoneFinderResults = lazyNamed(() => import('./components/ZoneFinderResults'), 'ZoneFinderResults');
const ItemCostsView = lazyNamed(() => import('./components/ItemCostsView'), 'ItemCostsView');
const TrialMonsterCards = lazyNamed(() => import('./components/TrialMonsterCards'), 'TrialMonsterCards');

const Pending = (
  <Center mih={80}>
    <Loader size="sm" />
  </Center>
);

const ONE_HOUR = 60 * 60 * 1e9;

// -- Resizable left column (AppShell navbar) ---------------------------------
// Width is user-draggable within [NAV_MIN, NAV_MAX] and persisted so the choice
// survives reloads. Double-clicking the handle restores NAV_DEFAULT.
// The column is now the party RAIL (member cards), far narrower than the old
// editor column, so it has its own key: an old stored editor width would be
// far too wide for a rail.
const NAV_MIN = 200;
const NAV_MAX = 420;
const NAV_DEFAULT = 250;
const NAV_WIDTH_KEY = 'csim_rail_width';

function loadNavbarWidth() {
  try {
    const v = Number(localStorage.getItem(NAV_WIDTH_KEY));
    if (Number.isFinite(v) && v >= NAV_MIN && v <= NAV_MAX) return v;
  } catch {
    /* ignore — fall through to default */
  }
  return NAV_DEFAULT;
}

function saveNavbarWidth(w) {
  try {
    localStorage.setItem(NAV_WIDTH_KEY, String(w));
  } catch {
    /* ignore — persistence is best-effort */
  }
}

const PARTY_SLOTS = [1, 2, 3, 4, 5];

/** Five empty slots. A slot holds a `{characterId, loadoutName}` REFERENCE. */
const createInitialParty = () => ({ 1: null, 2: null, 3: null, 4: null, 5: null });

/** Coerce a restored party blob into exactly the five slots. */
function normalizeParty(saved) {
  const party = createInitialParty();
  if (!saved || typeof saved !== 'object') return party;
  for (const id of PARTY_SLOTS) {
    const ref = saved[id];
    if (ref?.characterId && ref?.loadoutName) {
      party[id] = { characterId: ref.characterId, loadoutName: ref.loadoutName };
    }
  }
  return party;
}

/** A remembered main character: null, or { id, gameId }. */
const isMainRef = (v) => v === null || (typeof v === 'object' && typeof v.id === 'string');

const VERSION_NOTICE =
  'Saved data from an older version was set aside (csim_player_data.v1, ' +
  'csim_guild_trial.v1) and your old flat loadouts are untouched in csim_loadouts. ' +
  'Starting fresh — import a character to begin.';

const CHARACTERS_NOTICE =
  'Your saved characters could not be read (corrupt, or saved by a newer version) ' +
  'and were set aside in csim_characters.v1. They are left in place until you change something here.';

function App() {
  const { data: gameData } = useGameData();
  const {
    loading: simLoading,
    progress: simProgress,
    results,
    stale: simStale,
    error: simError,
    runSimulation,
    runGuildTrial,
    cancelRun,
    clearResults: clearSimResults
  } = useSimulation();

  // The optimisers run the csim API's own tools in the browser, over a pool of
  // engine workers (hooks/useOptimizerRun.js, workers/optimizerHost.js).
  const triggerOpt = useTriggerOptimizer();
  const [triggerOptConfig, setTriggerOptConfig] = useState(() => loadTriggerOptState().config);
  const [triggerOptSelection, setTriggerOptSelection] = useState([]);

  const equipOpt = useEquipmentOptimizer();
  const [equipOptConfig, setEquipOptConfig] = useState(() => loadEquipmentOptState().config);
  // Row ids ("0:/equipment_types/head"), not objects: an equipment address is a
  // stable (player, slot) pair rather than a positional index, so a plain string
  // survives edits that would invalidate a trigger address.
  const [equipOptSelection, setEquipOptSelection] = useState([]);

  // The subject tools (Loadout, Abilities, Progress, Swaps) vary ONE party member; all read the same pick (null = follow the main character).
  const loadoutOpt = useLoadoutOptimizer();
  const [loadoutOptConfig, setLoadoutOptConfig] = usePersistentState('csim_ui_loadout_opt', DEFAULT_LOADOUT_OPT_CONFIG, isLoadoutOptConfig);
  const abilityOpt = useAbilityOptimizer();
  const [abilityOptConfig, setAbilityOptConfig] = usePersistentState('csim_ui_ability_opt', DEFAULT_ABILITY_OPT_CONFIG, isAbilityOptConfig);
  const progressOpt = useProgressOptimizer();
  const [progressOptConfig, setProgressOptConfig] = usePersistentState('csim_ui_progress_opt', DEFAULT_PROGRESS_OPT_CONFIG, isProgressOptConfig);
  const swapOpt = useSwapOptimizer();
  const [swapOptConfig, setSwapOptConfig] = usePersistentState('csim_ui_swap_opt', DEFAULT_SWAP_OPT_CONFIG, isSwapOptConfig);
  // The ticked items belong to one loadout; any other starts from the server's defaults. Derived, so no reset effect.
  const [swapPick, setSwapPick] = useState(null); // { key, allowed }
  const [subjectPick, setSubjectPick] = useState(null);
  // The labyrinth tools share one plan and one set of room loadouts, kept per character.
  const labRun = useLabRun();
  const labBuild = useLabBuild();
  const [labPlan, setLabPlan] = usePersistentState('csim_ui_lab_plan', DEFAULT_LAB_PLAN, isLabPlan);
  const [labPicks, setLabPicks] = usePersistentState('csim_ui_lab_rooms', {}, isLabPicks);
  const [labGear, setLabGear] = usePersistentState('csim_ui_lab_gear', {}, isLabGear);
  const [labTicked, setLabTicked] = useState(LAB_MONSTERS);
  const snapshots = useSnapshots();

  // Zone or labyrinth for BOTH optimisers, set from the header's target whenever
  // an optimiser tab is picked — see utils/optimizerTarget.js. Not persisted.
  const [optTarget, setOptTarget] = useState('zone');

  // The auto-saved session, read ONCE at initialisation — see utils/session.js
  // for why this is not an effect (it was, and the save above it erased the
  // session on every mount before the restore could read it).
  const session = useMemo(() => loadSession(), []);
  const savedSession = session.data;

  // THE ONE STORE. A character owns its levels, houses, achievements, shrines,
  // seals and ability training levels; each of its named loadouts owns only
  // gear, ability slots and consumables. See utils/characterStore.js.
  // Recover a pre-v2 `csim_loadouts` library, at most once ever, before the
  // store is first handed to React. See utils/orphanMigration.js — the original
  // blob is never written, cleared or deleted.
  const loadedCharacters = useMemo(() => loadCharacters(), []);
  const restored = useMemo(() => {
    const { status, ...store } = loadedCharacters;
    // The migration saves what it builds; over an unreadable store that would
    // overwrite the original unasked, so it waits for a readable one.
    return status === 'incompatible'
      ? { store, recovered: 0, created: 0, names: [], skipped: 0 }
      : migrateLegacyLoadouts(store);
  }, [loadedCharacters]);
  const [characters, setCharacters] = useState(() => restored.store);
  // The main character (header chip): a remembered { id, gameId }, resolved by mainCharacter.
  const [mainRef, setMainRef] = usePersistentState('csim_ui_main_character', null, isMainRef);
  const main = useMemo(() => mainCharacter(characters, mainRef), [characters, mainRef]);
  // Five slots, each a {characterId, loadoutName} REFERENCE — so two slots can
  // be the same character in different gear with no copy of anything.
  // With no stored session, P1 — the slot Triggers, Gear and Costs read by
  // default — starts on the main character.
  const [party, setParty] = useState(() => {
    const restoredParty = normalizeParty(savedSession.party);
    const seed = session.status !== 'ok' && mainSlotRef(restored.store, mainRef);
    return seed ? { ...restoredParty, 1: seed } : restoredParty;
  });
  const [navbarWidth, setNavbarWidth] = useState(loadNavbarWidth);
  // Below Mantine's `sm` the rail is hidden; the header burger brings it back
  // as an overlay, and picking a member closes it again to reveal the sheet.
  // Ignored on wider screens, where the rail is always shown.
  const [navOpened, { toggle: toggleNav, close: closeNav }] = useDisclosure(false);
  // The member editor sheet (AppShell aside, breakpoint 90em). From 90em up it
  // sits beside the results, starts open and is remembered across reloads.
  // Below that Mantine draws it over the results, so it always starts closed
  // and opens when a member card is clicked; that state is never stored, so a
  // narrow visit cannot leave a wide screen's sheet shut (or vice versa).
  // The width is tracked live, so crossing 90em switches which state is used
  // and a narrow screen never writes the remembered (wide) one.
  const sheetWide = useMediaQuery('(min-width: 90em)', undefined, { getInitialValueInEffect: false });
  const [storedSheetOpen, setStoredSheetOpen] = usePersistentState('csim_ui_sheet_open', true, isBool);
  const [narrowSheetOpen, setNarrowSheetOpen] = useState(false);
  const sheetOpen = sheetWide ? storedSheetOpen : narrowSheetOpen;
  const setSheetOpen = sheetWide ? setStoredSheetOpen : setNarrowSheetOpen;
  // Below 90em the sheet overlays everything, rail included: opening the rail
  // from the burger closes the sheet so the rail is not drawn under it.
  const handleToggleNav = useCallback(() => {
    if (!navOpened && !sheetWide) setSheetOpen(false);
    toggleNav();
  }, [navOpened, sheetWide, toggleNav, setSheetOpen]);
  const [modeSettingsOpen, setModeSettingsOpen] = usePersistentState('csim_ui_mode_settings_open', true, isBool);
  const [activeTab, setActiveTab] = useState(1);
  const [selectedPlayers, setSelectedPlayers] = useState(
    () => (Array.isArray(savedSession?.selectedPlayers) && savedSession.selectedPlayers.length
      ? savedSession.selectedPlayers
      : [1])
  );
  const [simMode, setSimMode] = useState('zone');

  // Guild-trial state. Read ONCE (it used to be read four times over) — rows
  // are REFERENCES into the same character store the zone slots use, so a trial
  // seat and a party slot can be the same character and cannot disagree.
  // roster: [ { id, characterId, loadoutName, count } ] — ONE counted row per pair.
  const trialState = useMemo(() => loadGuildTrialState(), []);
  const [roster, setRoster] = useState(() => trialState.data.roster);
  const [selectedEntryId, setSelectedEntryId] = useState(() => trialState.data.selectedEntryId);
  const [trialConfig, setTrialConfig] = useState(() => trialState.data.trialConfig);
  // A planet, not a solo monster: '/actions/combat/fly' is a spawn inside Smelly
  // Planet rather than a destination, and solo actions are no longer selectable
  // (utils/zones.js). A restored or imported solo hrid — and any tier past the
  // zone's ceiling — is repaired by the effect below.
  const [zone, setZone] = useState(() => savedSession?.zone || DEFAULT_ZONE_HRID);
  const [difficultyTier, setDifficultyTier] = useState(
    () => (typeof savedSession?.difficultyTier === 'number' ? savedSession.difficultyTier : 0)
  );
  const [labConfig, setLabConfig] = useState({
    monsterHrid: '/monsters/cyclops',
    roomLevel: 100,
    // Expert on all three, because nobody carries anything else — one crate of
    // each type is consumed on entry regardless of tier, so bringing a basic
    // crate is simply a worse run for the same cost. Defaulting them to empty
    // modelled a player who had brought no supplies at all, which is not a
    // situation anyone is in, and it understated the clear rate accordingly.
    // Still clearable in the Supplies popover for the rare run without them.
    crates: {
      tea: '/items/expert_tea_crate',
      coffee: '/items/expert_coffee_crate',
      food: '/items/expert_food_crate'
    },
    upgrades: { combatDamage: 0, attackSpeed: 0, castSpeed: 0, criticalRate: 0 }
  });
  const [duration, setDuration] = useState(
    () => (typeof savedSession?.duration === 'number' ? clampDuration(savedSession.duration) : 100)
  );
  // A dungeon is simulated as a number of runs rather than hours, each failed
  // if it is still going after maxRunHours (see shared/dungeonRuns.js).
  // Clamped on load as well: a session saved under older bounds (a 0.5 h
  // limit) comes back inside the current ones; anything else, the default.
  const [dungeonRuns, setDungeonRuns] = useState(() => clampRunCount(savedSession?.dungeonRuns));
  // Planet zones: run the duration this many times in parallel and average
  // (one result over workers × duration hours). 1 = a single run, as before.
  const [zoneWorkers, setZoneWorkers] = useState(() => clampZoneWorkers(savedSession?.zoneWorkers));
  const [maxRunHours, setMaxRunHours] = useState(() => clampRunHours(savedSession?.maxRunHours));

  // Another tab saved: take its copy, so our next save does not write our stale one back over it.
  // Each field is read as its initialiser above reads it, so re-saving what we take writes the same text
  // and fires no event back (setItem with an unchanged value is silent).
  useEffect(() => {
    const onStorage = (e) => {
      if (e.storageArea !== localStorage) return;
      // Storage events carry the raw key; the /test/ build's keys are `test::`-prefixed (utils/serverStorage.js).
      if (e.key !== null && e.key.startsWith('test::') !== TEST_BUILD) return;
      const key = e.key === null ? null : e.key.replace(/^test::/, ''); // null: clear(), reload all
      if (key === null || key === CHARACTERS_KEY) {
        const { status, ...store } = loadCharacters();
        if (status !== 'incompatible') setCharacters(store);
      }
      // An 'incompatible' blob (corrupt, or from a newer build) is skipped: taking its fallback would reset this tab.
      // Skipping does not stop this tab's next autosave; the saves themselves refuse to overwrite a newer build's blob (storedIsNewer).
      const session = key === null || key === SESSION_KEY ? loadSession() : null;
      if (session && session.status !== 'incompatible') {
        const s = session.data;
        setParty(normalizeParty(s.party));
        setSelectedPlayers(Array.isArray(s?.selectedPlayers) && s.selectedPlayers.length ? s.selectedPlayers : [1]);
        setZone(s?.zone || DEFAULT_ZONE_HRID);
        setDifficultyTier(typeof s?.difficultyTier === 'number' ? s.difficultyTier : 0);
        setDuration(typeof s?.duration === 'number' ? clampDuration(s.duration) : 100);
        // Not clamped, unlike the initialisers: these hold the raw input while the other tab's user is
        // typing (clamped on blur), and clamping it here would write back over their half-typed value.
        setDungeonRuns(s?.dungeonRuns ?? clampRunCount());
        setZoneWorkers(s?.zoneWorkers ?? clampZoneWorkers());
        setMaxRunHours(s?.maxRunHours ?? clampRunHours());
      }
      const trial = key === null || key === GUILD_TRIAL_KEY ? loadGuildTrialState() : null;
      if (trial && trial.status !== 'incompatible') {
        const t = trial.data;
        setRoster(t.roster);
        setSelectedEntryId(t.selectedEntryId);
        setTrialConfig(t.trialConfig);
      }
    };
    window.addEventListener('storage', onStorage);
    return () => window.removeEventListener('storage', onStorage);
  }, []);
  // Genuinely account- or server-wide only. Seals used to live here and are now
  // a per-character field on each player (see createDefaultPlayer), because a
  // seal is an item ONE character equips.
  const [extraOptions, setExtraOptions] = useState({
    comExp: 0,
    comDrop: 0,
    mooPass: false
  });
  // What-if switch: every seal (scroll) on every player, over their own ticks.
  const [allSeals, setAllSeals] = useState(false);
  // Set when an MWIX bridge payload carries labyrinth context (maze on) —
  // zone sims then still apply the lab-shop upgrades, like the old UI.
  const [mazeContext, setMazeContext] = useState(false);
  // One honest notice when a pre-v2 blob was set aside rather than guessed at.
  // It rides the EXISTING alert; no new UI plumbing for a once-per-user message.
  // Both notices can fire on the same load, so they compose rather than
  // competing for the one alert.
  const [bridgeMessage, setBridgeMessage] = useState(
    () => [
      session.status === 'incompatible' || trialState.status === 'incompatible'
        ? VERSION_NOTICE
        : null,
      loadedCharacters.status === 'incompatible' ? CHARACTERS_NOTICE : null,
      restored.recovered
        ? `Recovered ${restored.recovered} saved loadout${restored.recovered === 1 ? '' : 's'} ` +
          `from the previous version into ${restored.created} character` +
          `${restored.created === 1 ? '' : 's'} (${restored.names.join(', ')}). ` +
          'Their stats differed where they were split apart — nothing was merged. ' +
          'Rename or delete them freely; they are ordinary characters. ' +
          'Your original data is untouched in csim_loadouts.'
        : null
    ].filter(Boolean).join(' ') || null
  );

  // -- All Zones sweep -------------------------------------------------------
  // Its own engine (a worker pool, hooks/useAllZones.js) rather than a sim mode:
  // the sweep answers "which zone", using exactly the party, buffs and shrines
  // the single-zone Run would use. Only the hours are its own — see
  // DEFAULT_SWEEP_HOURS for why they are not the header's.
  const allZones = useAllZones();
  // Progress's "Find top 10 zones": two sweeps on a pool of its own (hooks/useZoneFinder.js).
  const zoneFinder = useZoneFinder();
  const [allZonesOpen, setAllZonesOpenState] = useState(false);
  // The picker's chunk loads on first open; it then stays mounted.
  const [allZonesMounted, setAllZonesMounted] = useState(false);
  const setAllZonesOpen = useCallback((open) => {
    if (open) setAllZonesMounted(true);
    setAllZonesOpenState(open);
  }, []);
  const [allZonesView, setAllZonesView] = useState(false);
  const storedSweep = useMemo(() => loadAllZonesState(), []);
  const [allZonesSelection, setAllZonesSelection] = useState(
    () => new Set(storedSweep?.selection || [])
  );
  const [allZonesHours, setAllZonesHours] = useState(
    () => storedSweep?.hours || DEFAULT_SWEEP_HOURS
  );
  const [allZonesWorkers, setAllZonesWorkers] = useState(
    () => storedSweep?.workers || defaultWorkerCount()
  );
  // First visit (or a session saved before the sweep existed): select the lot.
  // A button called "All Zones" that opens an empty grid is a riddle.
  const sweepInitialised = useRef(storedSweep?.selection != null);

  const pricing = usePrices(gameData, main);

  // MWIX in-game bridge: "Open in csim" lands here with a #mwiLabBridge=
  // payload. Runs after child effects (ImportExport's localStorage restore),
  // so the imported loadout wins over the previous session.
  useEffect(() => {
    // Async: a gz: payload decompresses through DecompressionStream. `live` stops a
    // StrictMode double-mount importing twice (the first run is cleaned up first).
    let live = true;
    readMwixBridgePayload().then(payload => {
      if (!live || !payload) return;
      try {
        // "Sim Party" (MWIX modules/party-sim-launch): every member into its own
        // slot, in the game's order, each with its OWN shrines — so the shared
        // trial knobs are not touched. A member's loadout is filed under its
        // game characterId (its name if absent) beside its other loadouts here.
        const partyMembers = partyFromBridgePayload(payload);
        if (partyMembers) {
          // Where each lands depends on the store, so the updater names it and party's, run after, reads it.
          const refs = {};
          setCharacters(prev => {
            let next = prev;
            for (const m of partyMembers) {
              const merged = mergeBridged(next, { gameId: m.characterId, name: m.name, legacyName: m.name,
                loadoutName: m.loadoutName, player: m.player, importSet: m.importSet, source: payload.source });
              refs[m.slot] = { characterId: merged.id, loadoutName: m.loadoutName };
              next = merged.store;
            }
            return next;
          });
          setParty(() => ({ ...createInitialParty(), ...refs }));
          setSelectedPlayers(partyMembers.map(m => m.slot));
          setActiveTab(1);
          const first = payload.importSet || {};
          if (first.zone) setZone(first.zone);
          if (first.difficultyTier != null) setDifficultyTier(Number(first.difficultyTier) || 0);
          setMazeContext(false);
          setBridgeMessage(
            `MWIX party imported into P1–P${partyMembers.length}: ` +
            partyMembers.map(m => `${m.name} (${m.loadoutName})`).join(', ')
          );
          console.info('[mwix-bridge] imported party from', payload.source, payload);
          return;
        }

        const importSet = payload.importSet || payload;
        const player = exportFormatToPlayer(importSet, 1);
        const ctx = payload.mwixContext;

        // Guild shrines: the character's own purchased shrine levels, keyed by
        // guild-buff hrid. They are a PER-MEMBER purchase, so they are folded
        // onto the player being imported — that is where the zone, labyrinth,
        // sweep and optimiser paths now read them from.
        //
        // They are ALSO still written to the shared `trialConfig.guildBuffLevels`
        // knobs. Those knobs are no longer what the zone path reads; they survive
        // as the party-wide fallback for trial builds that carry no shrines of
        // their own (utils/guildBuffs.js resolveUnitShrineBuffs), and keeping the
        // write means a bridged character still populates a sensible default for
        // a trial roster assembled afterwards.
        //
        // The payload REPLACES the stored levels rather than merging into them:
        // it is the authoritative statement of what this character owns, and a
        // character with no shrines must not silently inherit whatever the last
        // session had dialled in. An absent `guildShrines` key (an older MWIX
        // build) leaves the knobs alone — only a present object replaces them; see
        // the else branch for what the imported player gets instead. Unknown keys
        // are dropped by iterating our own definition list, so a future skilling
        // shrine leaking into the payload cannot reach either.
        const shrineLevels = ctx?.guildShrines;
        const shrineBits = [];
        if (shrineLevels && typeof shrineLevels === 'object') {
          const levels = shrineLevelsFrom(shrineLevels);
          for (const def of GUILD_COMBAT_BUFFS) {
            if (levels[def.hrid]) shrineBits.push(`${def.name} ${levels[def.hrid]}`);
          }
          player.guildShrines = levels;
          setTrialConfig(prev => ({ ...prev, guildBuffLevels: levels }));
        } else {
          // No shrine object in the payload: an older MWIX build, which says
          // nothing about shrines rather than saying the character owns none.
          // Seed the imported player from the stored party-wide knobs, for the
          // same reason the old session migration did — before that change those
          // knobs WERE this character's shrines, and a bridge import that silently
          // zeroed them would quietly understate every number the app then prints.
          player.guildShrines = { ...(loadGuildTrialState().data.trialConfig?.guildBuffLevels || {}) };
        }

        // ADAPTED ON ARRIVAL. The payload is a flat loadout and carries no
        // character grouping to begin with, so there is nothing richer upstream
        // to carry and no reason to break tampermonkey/src/kernel/sim-launch.js:
        // it becomes a character with a single loadout named `bridge`.
        const characterName = payload.character?.name || payload.loadout?.name || 'MWIX import';
        // Onto the stored character with the game's characterId, as the party path above.
        let landed;
        setCharacters(prev => {
          const merged = mergeBridged(prev, { gameId: payload.characterId ?? payload.character?.id, name: characterName,
            legacyName: payload.loadout?.name || 'MWIX import', loadoutName: 'bridge', player, importSet, source: payload.source });
          landed = merged.id;
          return merged.store;
        });
        setParty(prev => ({ ...prev, 1: { characterId: landed, loadoutName: 'bridge' } }));
        setSelectedPlayers([1]);
        setActiveTab(1);
        if (importSet.zone) setZone(importSet.zone);
        if (importSet.difficultyTier != null) {
          setDifficultyTier(Number(importSet.difficultyTier) || 0);
        }
        if (importSet.simulationTime != null) {
          setDuration(clampDuration(Number(importSet.simulationTime) || 24));
        }
        // Labyrinth context: the worker understands extra.mwixLabUpgrades and
        // extra.mwixMaze (the lab-shop combat upgrades apply only when the
        // maze toggle is on — see csim/src/worker.js).
        const labUpgrades = ctx?.labUpgrades || null;
        const maze = ctx?.maze || null;
        if (labUpgrades) {
          setLabConfig(prev => ({
            ...prev,
            upgrades: {
              combatDamage: Math.max(0, Number(labUpgrades.combatDamage) || 0),
              attackSpeed: Math.max(0, Number(labUpgrades.attackSpeed) || 0),
              castSpeed: Math.max(0, Number(labUpgrades.castSpeed) || 0),
              criticalRate: Math.max(0, Number(labUpgrades.criticalRate) || 0)
            }
          }));
        }
        setMazeContext(!!maze?.enabled);

        const bits = [];
        if (payload.loadout?.name) bits.push(payload.loadout.name);
        if (maze?.enabled) bits.push('maze on');
        if (labUpgrades && (labUpgrades.combatDamage || labUpgrades.attackSpeed || labUpgrades.castSpeed || labUpgrades.criticalRate)) {
          bits.push('lab upgrades applied');
        }
        if (shrineBits.length) bits.push('shrines: ' + shrineBits.join(', '));
        setBridgeMessage(
          `MWIX loadout imported into P1${bits.length ? ' — ' + bits.join(' · ') : ''}`
        );
        console.info('[mwix-bridge] imported payload from', payload.source, payload);
      } catch (err) {
        console.error('[mwix-bridge] import failed:', err);
        setBridgeMessage('MWIX import failed — see console.');
      } finally {
        clearMwixBridgeHash();
      }
    });
    return () => { live = false; };
  }, []);

  // Every route into `zone` — the header select, an import, the MWIX bridge,
  // the localStorage restore — goes through here, so a solo-monster hrid from an
  // older session becomes the planet it belongs to instead of leaving the select
  // blank. The tier is clamped in the same breath: T5 is meaningless on a
  // dungeon, which stops at T2.
  const handleZoneChange = useCallback((hrid) => {
    const list = gameData?.zones;
    const next = resolveZoneHrid(list, hrid);
    setZone(next);
    setDifficultyTier(tier => clampTier(list, next, tier));
  }, [gameData]);

  // The same repair, applied to whatever else writes zone OR tier: the
  // localStorage restore, the MWIX bridge and ImportExport all set them from
  // their own effects, which run before this one. Both are watched, because a
  // set exported before the tier list became data-driven can name T7 on a zone
  // the user is ALREADY standing on — the zone never changes, so watching the
  // zone alone would never re-run, and Mantine renders an unmatched Select value
  // as an empty box while Run happily simulates a tier the game does not have.
  // It writes ONLY when a repair is needed, and only if nothing else wrote in
  // the meantime (the functional updaters compare against the value this run
  // saw). On mount it runs in the same flush as the MWIX bridge effect above,
  // with the PRE-import zone in its closure; the old unconditional
  // `setZone(repaired)` queued that stale zone after the bridge's own setZone
  // and won, so a bridged zone never stuck while the tier (already a
  // functional update) did. Any write re-runs this effect with fresh values,
  // so it still converges rather than loops.
  useEffect(() => {
    if (!gameData?.zones) return;
    const repaired = resolveZoneHrid(gameData.zones, zone);
    if (repaired !== zone) {
      setZone(z => (z === zone ? repaired : z));
      return;
    }
    const clamped = clampTier(gameData.zones, zone, difficultyTier);
    if (clamped !== difficultyTier) {
      setDifficultyTier(t => (t === difficultyTier ? clamped : t));
    }
  }, [gameData, zone, difficultyTier]);

  // Default sweep selection: every zone at every tier it offers.
  useEffect(() => {
    if (sweepInitialised.current || !gameData?.zones) return;
    sweepInitialised.current = true;
    const keys = [];
    for (const z of simulableZones(gameData.zones)) {
      for (const tier of zoneTiers(z)) keys.push(comboKey(z.hrid, tier));
    }
    setAllZonesSelection(new Set(keys));
  }, [gameData]);

  useEffect(() => {
    saveAllZonesState({
      selection: [...allZonesSelection],
      hours: allZonesHours,
      workers: allZonesWorkers
    });
  }, [allZonesSelection, allZonesHours, allZonesWorkers]);

  useEffect(() => {
    // An unreadable store is not overwritten by the empty one standing in for it
    // until the user actually changes something.
    if (loadedCharacters.status === 'incompatible' && characters === restored.store) return;
    saveCharacters(characters);
  }, [characters, loadedCharacters, restored]);

  // Auto-import (utils/autoImport.js): the store follows the game snapshots; slots are never rebound.
  // `knownIds`: every game id that has had a record here, so a deleted character is not brought back.
  const [autoImportOn, setAutoImportOn] = usePersistentState('csim_ui_auto_import', true, isBool);
  const [knownIds, setKnownIds] = usePersistentState('csim_ui_imported_ids', [], Array.isArray);
  useEffect(() => {
    const ids = Object.values(characters.characters).filter(c => c.game?.id != null).map(c => String(c.game.id));
    setKnownIds(prev => (ids.every(id => prev.includes(id)) ? prev : [...new Set([...prev, ...ids])]));
  }, [characters, setKnownIds]);
  // An unset main means "the only character", which a second imported one would silently undo.
  useEffect(() => {
    const own = autoImportOn && !mainRef && ownMainRef(characters, snapshots);
    if (own) setMainRef(own);
  }, [autoImportOn, mainRef, characters, snapshots, setMainRef]);
  useEffect(() => {
    // A build at a /test/ path without its own storage (serverStorage.js) shares the live character store.
    if (!autoImportOn || !gameData || loadedCharacters.status === 'incompatible' || SNAPSHOTS_KEY.endsWith(':test')) return;
    setCharacters(prev => autoImport(prev, snapshots, gameData, knownIds));
  }, [autoImportOn, gameData, loadedCharacters, snapshots, knownIds]);

  // Records from before the auto-import: an old value and an edit look the same there, so both were kept. Said on that page load only.
  const olderRecords = useMemo(() => Object.values(restored.store.characters).filter(c => c.game?.id != null && !c.imported).map(c => c.id), [restored]);
  // Each character as its snapshot has it. Test-server snapshots are never compared with live characters.
  const gameVersions = useMemo(() => Object.fromEntries(Object.entries(SNAPSHOTS_KEY.endsWith(':test') || !gameData ? {} : snapshots)
    .map(([gameId, snapshot]) => [gameId, gameVersion(snapshot, gameData)])), [snapshots, gameData]);
  const heldBack = useMemo(() => olderRecords.map(id => characters.characters[id])
    .map(c => ({ character: c, changes: gameChanges(c, gameVersions[c?.game?.id]) })).filter(({ changes }) => changes.length), [olderRecords, characters, gameVersions]);
  const takeGameVersion = (character, pieces) => setCharacters(prev => takeGame(prev, character.id, gameVersions[character.game.id], pieces));

  // The five slots as flat players, manufactured on demand. This is THE view
  // every DTO site, panel and optimiser payload reads; nothing downstream knows
  // the model is two-level. A dangling reference resolves to null.
  const resolvedParty = useMemo(
    () => Object.fromEntries(PARTY_SLOTS.map(id => [id, resolveRef(characters, party[id])])),
    [characters, party]
  );

  /**
   * Write a flat player edit back through the split. The character half lands
   * on the character and the loadout half on the loadout, so editing P1's
   * attack level is OBSERVED BY P2 with no copy step when both wear the same
   * character — and a level has nowhere to be written twice.
   *
   * One handler for both modes: a party slot and a trial row are the same kind
   * of reference, so they cannot drift apart.
   */
  const applyPlayerEdit = useCallback((ref, updated) => {
    if (!ref?.characterId || !ref?.loadoutName) return;
    const { character, loadout } = splitPlayer(updated);
    setCharacters(prev => {
      const existing = prev.characters?.[ref.characterId];
      if (!existing) return prev;
      const merged = upsertCharacter(prev, { ...existing, ...character });
      return setLoadout(merged, ref.characterId, ref.loadoutName, loadout);
    });
  }, []);

  const handleResolvedPlayerChange = useCallback(
    (slotId, updated) => applyPlayerEdit(party[slotId], updated),
    [party, applyPlayerEdit]
  );

  // The selection, filtered down to slots that actually resolve. An unbound or
  // dangling slot is a NEW failure mode (the old copy-everything model could
  // not produce one), and the answer is simply that it contributes no DTO.
  const selectedParty = useMemo(
    () => selectedPlayers.filter(id => resolvedParty[id]),
    [selectedPlayers, resolvedParty]
  );

  /** Bind a slot to a (character, loadout) pair. No copying, ever. */
  const bindSlot = useCallback((slotId, ref) => {
    setParty(prev => ({ ...prev, [slotId]: ref }));
  }, []);

  /** A freshly-imported flat player becomes its own character, adapted on arrival. */
  const importedSeq = useRef(0);
  const handleImportPlayer = useCallback((slotId, flat) => {
    importedSeq.current += 1;
    const name = importedSeq.current === 1 ? 'Imported' : `Imported ${importedSeq.current}`;
    const id = makeId('char');
    const { character, loadout } = splitPlayer(flat);
    setCharacters(prev => upsertCharacter(prev, {
      ...character,
      id,
      name,
      loadouts: { default: loadout }
    }));
    setParty(prev => ({ ...prev, [slotId]: { characterId: id, loadoutName: 'default' } }));
  }, []);

  /**
   * A full character import: every combat loadout it owns, MERGED onto whatever
   * is already stored rather than replacing it. It lands on the stored character
   * with the same game characterId — an in-game rename re-imports onto the old
   * record and takes the new name — else on makeCharacterId(name), so
   * re-importing the same character always lands on the same key; that used to
   * destroy every shrine level, every seal and every hand-made loadout on the
   * way in. See `mergeImportedCharacter`.
   *
   * The WRITE goes through a functional updater, and must stay that way.
   * An import may call back after other edits (it used to await a network round trip), so the
   * `characters` captured in this closure is a PRE-FETCH snapshot: anything the
   * user changed while the import was in flight — a level, a shrine, a gear
   * swap, a deletion, a second import — would be overwritten by a wholesale
   * `setCharacters(result.store)` and then autosaved, making the loss permanent.
   * A functional updater re-running under StrictMode is harmless here, because
   * `mergeImportedCharacter` is idempotent on the same base.
   */
  const handleImportCharacter = useCallback((slotId, character, defaultLoadoutName) => {
    // Where it lands depends on the base now (game-id match), so the pure preview
    // names the record and the write is pinned to it (third argument), unless that
    // record has since become another game character's: the merge then lands elsewhere,
    // and the slot follows it. React runs this updater before party's, declared after.
    const preview = mergeImportedCharacter(characters, character);
    const { id } = preview;
    let landed = id;
    setCharacters(prev => {
      const merged = mergeImportedCharacter(prev, character, { id });
      landed = merged.id;
      return merged.store;
    });

    // Which loadout to bind depends only on the INCOMING character, never on
    // the base: the merge is a union, so any loadout the import carries is in
    // the result whatever was there before.
    const incoming = character.loadouts || {};
    const loadoutName = (defaultLoadoutName && incoming[defaultLoadoutName])
      ? defaultLoadoutName
      : Object.keys(incoming)[0];
    if (loadoutName) {
      setParty(prev => ({ ...prev, [slotId]: { characterId: landed, loadoutName } }));
    }

    // The notice is COSMETIC, so it may be computed against the snapshot: in
    // the rare in-flight race its counts can lag by an edit, which is a wrong
    // sentence rather than wrong data. The merge is pure, so previewing it
    // changes nothing.
    if (!preview.created) {
      setBridgeMessage(
        `Re-imported ${preview.store.characters[id]?.name || character.name} — ` +
        `${preview.replaced.length} loadout(s) updated, ` +
        `${preview.added.length} added, ${preview.kept.length} of your own kept. ` +
        'Shrines and seals preserved.'
      );
    }
  }, [characters]);

  const handleSelectedPlayersChange = useCallback((values) => {
    if (values.length === 0) return; // Must have at least one player
    setSelectedPlayers(values.map(Number).sort((a, b) => a - b));
  }, []);

  // Drag-to-resize the left column. The navbar hugs the viewport's left edge,
  // so pointer clientX IS the desired width (clamped). We persist only on
  // pointer-up (via the functional setState) to avoid a localStorage write per
  // mouse-move frame.
  const handleNavbarResizeStart = useCallback((e) => {
    e.preventDefault();
    const onMove = (ev) => {
      const w = Math.max(NAV_MIN, Math.min(NAV_MAX, Math.round(ev.clientX)));
      setNavbarWidth(w);
    };
    const onUp = () => {
      window.removeEventListener('pointermove', onMove);
      window.removeEventListener('pointerup', onUp);
      document.body.style.cursor = '';
      document.body.style.userSelect = '';
      setNavbarWidth(w => { saveNavbarWidth(w); return w; });
    };
    document.body.style.cursor = 'col-resize';
    document.body.style.userSelect = 'none';
    window.addEventListener('pointermove', onMove);
    window.addEventListener('pointerup', onUp);
  }, []);

  const handleNavbarResizeReset = useCallback(() => {
    setNavbarWidth(NAV_DEFAULT);
    saveNavbarWidth(NAV_DEFAULT);
  }, []);

  // -- Guild-trial persistence (mirrors ImportExport's localStorage pattern) --
  useEffect(() => {
    saveGuildTrialState({ roster, selectedEntryId, trialConfig });
  }, [roster, selectedEntryId, trialConfig]);

  const selectedEntry = roster.find(e => e.id === selectedEntryId) || null;
  const selectedCharacter = selectedEntry
    ? characters.characters?.[selectedEntry.characterId] || null
    : null;
  // The selected seat as a flat player — the same manufactured view the zone
  // slots get, so PlayerConfig is handed one shape and edits it one way.
  const selectedTrialPlayer = useMemo(
    () => resolveRef(characters, selectedEntry),
    [characters, selectedEntry]
  );
  // Participants = SUM of row counts (drives monster HP, speed and haste),
  // unless explicitly overridden in trial options. Rows whose character or
  // loadout is gone are not simulated (handleStartTrial skips them), so they
  // are not counted either.
  const participantCount = trialParticipants(trialConfig,
    rosterSize(roster.filter(entry => resolveRef(characters, entry))));
  // The selected trial's monster reference (rendered as cards in the viewport).
  const selectedTrialDetail = (gameData?.guildTrials || []).find(t => t.hrid === trialConfig.trialHrid) || null;

  // -- Guild-trial roster operations ----------------------------------------

  /** Add (or select) a row for a (character, loadout) reference. */
  const addRowFromRef = useCallback((ref) => {
    if (!ref?.characterId || !ref?.loadoutName) return;
    const key = refKey(ref);
    const existing = roster.find(e => refKey(e) === key);
    if (existing) {
      setSelectedEntryId(existing.id);
      return;
    }
    const entryId = makeId('re');
    setRoster(prev => [
      ...prev,
      { id: entryId, characterId: ref.characterId, loadoutName: ref.loadoutName, count: 1 }
    ]);
    setSelectedEntryId(entryId);
  }, [roster]);

  // A blank TRIAL character drops `guildShrines` rather than carrying the zone
  // slot's `{}`. The two spellings are not the same question here: `{}` means
  // "owns none" to resolveUnitShrineBuffs, whereas an absent key defers to the
  // trial header's party-wide knobs — which is the right default for a seat
  // nobody has said anything about yet. The zone-slot default stays `{}`,
  // since on that path there is no fallback to defer to. The key is now never
  // SET rather than set and deleted, which is the same fact said once.
  const addBlankBuild = useCallback(() => {
    const id = makeId('char');
    const character = { ...createCharacter({ name: 'New build', id, ownsShrines: false }), id };
    setCharacters(prev => upsertCharacter(prev, character));
    addRowFromRef({ characterId: id, loadoutName: 'default' });
  }, [addRowFromRef]);

  // A zone/lab slot joins the trial as a REFERENCE, not a deep clone: the seat
  // and the slot are now the same character wearing the same loadout, and
  // editing either is editing both.
  const addBuildFromSlot = useCallback((slotId) => {
    addRowFromRef(party[slotId]);
  }, [party, addRowFromRef]);

  // Add N participants of an EXISTING (character, loadout) pair. Counted model:
  // if the pair already has a row, its count grows; otherwise one row appears.
  const addEntriesForRef = useCallback((ref, count = 1) => {
    if (!ref?.characterId || !ref?.loadoutName) return;
    const key = refKey(ref);
    const n = Math.max(1, Math.round(Number(count) || 1));
    setRoster(prev => {
      const existing = prev.find(e => refKey(e) === key);
      if (existing) {
        return prev.map(e =>
          refKey(e) === key ? { ...e, count: clampCount((e.count ?? 1) + n) } : e
        );
      }
      return [...prev, {
        id: makeId('re'),
        characterId: ref.characterId,
        loadoutName: ref.loadoutName,
        count: clampCount(n)
      }];
    });
  }, []);

  // Duplicate = grow the row's count (no new rows for the same build).
  const handleDuplicate = useCallback((entryId, count = 1) => {
    const n = Math.max(1, Math.round(Number(count) || 1));
    setRoster(prev => prev.map(e =>
      e.id === entryId ? { ...e, count: clampCount((e.count ?? 1) + n) } : e
    ));
  }, []);

  // Direct edit of a row's ×N input (min 1 — removing is explicit via delete).
  const handleSetCount = useCallback((entryId, count) => {
    setRoster(prev => prev.map(e =>
      e.id === entryId ? { ...e, count: clampCount(count) } : e
    ));
  }, []);

  // Save-as-new: DETACH ONE UNIT INTO A NEW LOADOUT ON THE SAME CHARACTER.
  // It copies the gear, the ability slots and the consumables — and, being a
  // loadout, is structurally unable to copy a level. Two seats that differ only
  // in gear can no longer end up disagreeing about who their character is.
  //   count > 1 → decrement the source row, add a NEW count-1 row (right after
  //               it) pointing at the copy, and select it.
  //   count = 1 → repoint the row in place at the copy.
  const handleSaveAsNew = useCallback((entryId) => {
    const entry = roster.find(e => e.id === entryId);
    if (!entry) return;
    const character = characters.characters?.[entry.characterId];
    const source = character?.loadouts?.[entry.loadoutName];
    if (!source) return;
    const newName = uniqueLoadoutName(entry.loadoutName, character.loadouts);
    setCharacters(prev => setLoadout(prev, entry.characterId, newName, source));
    const count = clampCount(entry.count ?? 1);
    if (count > 1) {
      const newEntryId = makeId('re');
      setRoster(prev => {
        const idx = prev.findIndex(e => e.id === entryId);
        if (idx === -1) return prev;
        const next = prev.map(e =>
          e.id === entryId ? { ...e, count: count - 1 } : e
        );
        next.splice(idx + 1, 0, {
          id: newEntryId,
          characterId: entry.characterId,
          loadoutName: newName,
          count: 1
        });
        return next;
      });
      setSelectedEntryId(newEntryId);
    } else {
      setRoster(prev => prev.map(e => (e.id === entryId ? { ...e, loadoutName: newName } : e)));
    }
  }, [roster, characters]);

  /**
   * The four reference-holding slices, rewritten TOGETHER. A
   * `{characterId, loadoutName}` reference lives in the party AND in the trial
   * roster, and every mutation site used to mend one and forget the other —
   * in opposite directions, depending on which site you reached it from. See
   * utils/refRepair.js for the DROP rule and the history.
   */
  const applyWorld = useCallback((next) => {
    setCharacters(next.characters);
    setParty(next.party);
    setRoster(next.roster);
    setSelectedEntryId(next.selectedEntryId);
  }, []);
  const worldNow = useCallback(
    () => ({ characters, party, roster, selectedEntryId }),
    [characters, party, roster, selectedEntryId]
  );

  // Permanently delete a LOADOUT (not just a roster row). Unlike
  // handleDeleteEntry — which keeps the loadout as a re-addable orphan — this
  // removes it from the character AND drops every roster row pointing at it,
  // mending the selection if the selected row was one of them. The CHARACTER
  // survives: its levels are not this loadout's to take away.
  const handleDeleteLoadout = useCallback((ref) => {
    if (!ref?.characterId || !ref?.loadoutName) return;
    applyWorld(deleteLoadoutEverywhere(worldNow(), ref.characterId, ref.loadoutName));
  }, [applyWorld, worldNow]);

  /**
   * Permanently delete a CHARACTER and everything it owns. There was no UI for
   * this at all before — which made a recovered orphan un-removable in practice
   * — so it is wired through the same one helper from the start.
   */
  const handleDeleteCharacter = useCallback((characterId) => {
    if (!characterId) return;
    applyWorld(deleteCharacterEverywhere(worldNow(), characterId));
  }, [applyWorld, worldNow]);

  // Remove a whole row (all N participants). The master build is intentionally
  // KEPT even when this was its only row (it becomes a re-addable orphan).
  const handleDeleteEntry = useCallback((entryId) => {
    const idx = roster.findIndex(e => e.id === entryId);
    if (idx === -1) return;
    const next = roster.filter(e => e.id !== entryId);
    setRoster(next);
    if (selectedEntryId === entryId) {
      // Move the selection to the entry that shifted into this slot, else the
      // previous one, else the first, else nothing (empty roster).
      const fallback = next[idx] || next[idx - 1] || next[0] || null;
      setSelectedEntryId(fallback ? fallback.id : null);
    }
  }, [roster, selectedEntryId]);

  // PlayerConfig edits the selected entry; the character half propagates to
  // every seat and party slot wearing that character, the loadout half to every
  // roster row pointing at that loadout.
  // ONE handler for both modes — a trial seat is the same kind of reference a
  // party slot is, so the edit path cannot fork.
  const handleBuildChange = useCallback(
    (updated) => applyPlayerEdit(selectedEntry, updated),
    [selectedEntry, applyPlayerEdit]
  );

  // Renaming a seat renames the LOADOUT it wears (the character's own name is
  // edited beside it), rewriting every row that pointed at the old name.
  const handleRenameLoadout = useCallback((name) => {
    if (!selectedEntry || !name?.trim()) return;
    const next = renameLoadoutEverywhere(
      worldNow(),
      selectedEntry.characterId,
      selectedEntry.loadoutName,
      name.trim()
    );
    if (next.name === selectedEntry.loadoutName) return;
    applyWorld(next);
  }, [selectedEntry, applyWorld, worldNow]);

  /**
   * Renaming a CHARACTER needs no reference repair: `sanitizeCharacter` copies
   * the existing `id` rather than re-deriving it from the name, and both
   * holders reference `characterId`. Only the display name changes, so there is
   * deliberately no `renameCharacterEverywhere` — the property is pinned by a
   * regression test instead of guarded by dead code.
   */
  const handleRenameCharacter = useCallback((characterId, name) => {
    if (!characterId || !name) return;
    setCharacters(prev => {
      const existing = prev.characters?.[characterId];
      return existing ? upsertCharacter(prev, { ...existing, name }) : prev;
    });
  }, []);

  /**
   * Clearing is a STATE reset first and a storage wipe second. Removing the
   * keys alone was undone milliseconds later by the autosave effects (this
   * file's saveCharacters and saveGuildTrialState, ImportExport's saveSession),
   * which rewrote every key from the still-in-memory state. ImportExport keeps
   * its removeItem calls as belt-and-braces for effects that may not have run.
   */
  const handleClearSaved = useCallback(() => {
    setCharacters(emptyStore());
    setKnownIds([]); // a fresh start: the auto-import brings the game's characters in anew
    setParty(createInitialParty());
    setSelectedPlayers([1]);
    setRoster([]);
    setSelectedEntryId(null);
    setTrialConfig({ ...DEFAULT_TRIAL_CONFIG });
  }, [setKnownIds]);

  // WIRE FORMAT UNCHANGED, adapted on arrival. The {masterBuilds, roster}
  // payload is a two-repo protocol (utils/rosterBridge.js) and carries no
  // character grouping to begin with, so each master build becomes a character
  // of its own with a single loadout named `default`.
  const handleImportRoster = useCallback((data) => {
    const builds = data.masterBuilds || {};
    setCharacters(prev => {
      let next = prev;
      for (const [buildId, build] of Object.entries(builds)) {
        if (!build || typeof build !== 'object') continue;
        // A roster without abilityMemoryVersion holds the old coerced [] (characterStore.js).
        const { character, loadout } = splitPlayer(dropLegacyEmptyMemory(build, data));
        // Merge loadouts only: upsertCharacter replaces, and a re-import must not wipe
        // saved loadouts. Not mergeImportedCharacter: a roster build carries no
        // guildShrines (SCLIRoster omits them on purpose) and must keep falling back
        // to the party-wide shrine levels, and a re-import renames the character.
        next = upsertCharacter(next, {
          ...character,
          id: buildId,
          name: build.name || buildId,
          loadouts: { ...(next.characters?.[buildId]?.loadouts || {}), default: loadout }
        });
      }
      return next;
    });
    const rows = normalizeRoster(
      (Array.isArray(data.roster) ? data.roster : []).map(r => ({
        id: r.id,
        characterId: r.characterId || r.buildId,
        loadoutName: r.loadoutName || 'default',
        count: r.count
      }))
    );
    setRoster(rows);
    setSelectedEntryId(rows[0]?.id ?? null);
    if (data.trialConfig) {
      setTrialConfig(prev => ({ ...prev, ...data.trialConfig }));
    }
  }, []);

  /** A single build pasted into the trial panel: one character, one loadout. */
  const handleImportBuild = useCallback((flat, name) => {
    const id = makeId('char');
    const { character, loadout } = splitPlayer(flat);
    setCharacters(prev => upsertCharacter(prev, {
      ...character,
      id,
      name: name || 'Imported build',
      loadouts: { default: loadout }
    }));
    addRowFromRef({ characterId: id, loadoutName: 'default' });
  }, [addRowFromRef]);

  // SCLIRoster roster link: the dashboard's "open in csim" is a plain <a> at
  // `#rosterBridge=gz:<base64url>` carrying the whole trial roster. Decoding
  // lives in utils/rosterBridge.js, which is one half of a two-repo protocol —
  // the other half is optimizer/src/model/rosterLink.js in SCLIRoster.
  //
  // Two cases, one handler. On MOUNT the hash is already there, and this effect
  // is declared AFTER handleImportRoster deliberately so the dependency reads
  // top-down and the callback cannot be consumed before it exists — the mount
  // race the MWIX bridge effect above had to be positioned around too. On a
  // RELAUNCH the tab is already open and the browser only fires `hashchange`,
  // with no remount at all, so a mount-only import would silently do nothing
  // the second time the reader clicked. Both paths run `consume`.
  //
  // The hash is cleared on the way out, success or failure. It has to be: an
  // uncleared fragment makes the NEXT click on the same link a navigation to
  // the URL already displayed, which fires no event and loads no roster.
  useEffect(() => {
    let cancelled = false;

    const consume = async () => {
      const value = readRosterLinkValue(window.location.hash);
      // `null` and `''` are different answers and only one of them is "do
      // nothing". ABSENT (null) means this is not a roster link at all — an
      // ordinary visit, or someone else's fragment — so return before touching
      // the hash. PRESENT-BUT-EMPTY (`#rosterBridge=`, what a truncated or
      // hand-mangled link looks like) means this IS a roster link and it is
      // broken, which is exactly the case the whole design set out to make
      // diagnosable: it falls through to the `try`, where the `gz:` prefix
      // check produces "unrecognised roster link encoding" and the `finally`
      // clears the hash. A falsy test here swallowed it — no message, and an
      // uncleared fragment that made the reader's second click a no-op.
      if (value === null) return;
      try {
        const data = validateRosterPayload(await decodeRosterLinkValue(value));
        if (cancelled) return;
        handleImportRoster(data);
        setSimMode('guildTrial');
        const seats = (data.roster || []).reduce((n, r) => n + (Number(r.count) || 1), 0);
        const trial = String(data.trialConfig?.trialHrid || '').split('/').pop() || 'trial';
        const tier = data.trialConfig?.startTier ?? '?';
        setBridgeMessage(`roster link imported — ${seats} seats · ${trial} · tier ${tier}`);
      } catch (err) {
        if (cancelled) return;
        // The word "failed" is load-bearing: the alert below colours on it.
        setSimMode('guildTrial');
        setBridgeMessage(
          `roster link failed — ${err?.message || 'unknown error'}. ` +
          'Use Import roster and paste the JSON.'
        );
      } finally {
        clearRosterLinkHash();
      }
    };

    consume();
    window.addEventListener('hashchange', consume);
    return () => {
      cancelled = true;
      window.removeEventListener('hashchange', consume);
    };
  }, [handleImportRoster]);

  const handleStartTrial = useCallback(() => {
    if (roster.length === 0) return;
    // Counted rows expand into `count` DTOs each, with UNIQUE hrids
    // (player1..playerN) so per-unit trial death stats don't collide. Trials
    // disable consumables, so strip food/drinks (the engine ignores them too).
    // hridToLoadout records which (character, loadout) each unit came from so
    // the results view can group per-hrid stats (avgPlayerDps etc.) back.
    const playerDTOs = [];
    const hridToLoadout = {};
    for (const entry of roster) {
      // Resolved per row, as it must be: this is the ONE DTO site the shared
      // resolvedParty memo cannot serve. A dangling reference is skipped.
      const build = resolveRef(characters, entry);
      if (!build) continue;
      const label = `${characters.characters[entry.characterId]?.name || entry.characterId} — ${entry.loadoutName}`;
      const n = clampCount(entry.count ?? 1);
      for (let i = 0; i < n; i++) {
        const hrid = `player${playerDTOs.length + 1}`;
        hridToLoadout[hrid] = {
          characterId: entry.characterId,
          loadoutName: entry.loadoutName,
          label
        };
        // Shrines ride on the UNIT, not on the party. The guild buys the
        // ceiling, the member buys the level (the game's own wording, quoted at
        // sim/engine.js:attachShrineBuffs in SCLIRoster), so two seats in the
        // same trial legitimately carry different shrine levels. The worker
        // concatenates this onto the trial-wide buffs; a DTO without the field
        // is unchanged.
        playerDTOs.push({
          ...toPlayerDTO(build, { hrid, stripConsumables: true }),
          // `includeSeals: false` because the game grants no seals inside a
          // trial — same reason the neutral `extra` below zeroes the community
          // buffs. `partyShrineLevels` is the trial's own fallback and is passed
          // ONLY here; every other path resolves shrines strictly per player.
          extraBuffs: resolvePlayerExtraBuffs(build, {
            partyShrineLevels: trialConfig.guildBuffLevels,
            includeSeals: false
          })
        });
      }
    }

    if (playerDTOs.length === 0) return;

    const effectiveParticipants = trialParticipants(trialConfig, playerDTOs.length);
    const trialDetail = (gameData?.guildTrials || []).find(t => t.hrid === trialConfig.trialHrid);
    // Debugging knob: UI stores PERCENT (default 100), engine wants a ratio.
    // Scales enemy effective level (tier × enemyScale) without moving the
    // ladder/reward tiers. Older engine builds simply ignore the option.
    const enemyScale = (trialConfig.enemyScale ?? 100) / 100;

    runGuildTrial({
      players: withLevelGapDebuff(playerDTOs),
      guildTrial: {
        trialHrid: trialConfig.trialHrid,
        startTier: trialConfig.startTier,
        participantCount: effectiveParticipants,
        trialOptions: { enemyScale }
      },
      // BUILDINGS only. Buildings are genuinely guild-wide — every
      // participant stands in the same guild hall — so they belong on the
      // trial-wide list. Shrines used to be here too and no longer are: they
      // are a per-member purchase and now travel on each unit's DTO as
      // `extraBuffs` (see the roster loop above). Buildings remain trial-only;
      // the zone/labyrinth path deliberately ships shrines alone.
      guildBuffs: resolveGuildBuildingBuffs(trialConfig.guildBuildingLevels),
      // Community buffs / seals / MooPass do NOT apply inside guild trials —
      // the game does not grant them, so the UI hides the Buffs control in
      // trial mode and sends a neutral extra here to match.
      extra: {
        comExp: 0,
        comDrop: 0,
        mooPass: false
      },
      iterations: trialIterations(trialConfig),
      aggregateOptions: {
        buildersHallBonus: (trialConfig.buildersHallBonus || 0) / 100,
        treasuryBonus: (trialConfig.treasuryBonus || 0) / 100
      },
      meta: {
        trialName: trialDetail?.name || trialConfig.trialHrid,
        trialHrid: trialConfig.trialHrid,
        participantCount: effectiveParticipants,
        startTier: trialConfig.startTier,
        iterations: trialIterations(trialConfig),
        // Captured at run time so the results view can flag debugging runs
        // even after the knob is changed back.
        enemyScale,
        // Unit-hrid → { characterId, loadoutName, label } for the DPS grouping.
        hridToLoadout
      }
    });
  }, [roster, characters, trialConfig, gameData, runGuildTrial]);

  // -- Optimiser tools (TOOLS, utils/optimizerTarget.js) ---------------------
  // What every tool sends, built once: the selected party as engine DTOs, the
  // target, the consumable cost table, `extra` and the party-wide guild buffs.
  // Live while ANY tool is open — only the open tool's payload is previewed or
  // run (`tools`, below) — and each tool adds its own settings to it.
  const toolBase = useMemo(() => {
    if (!isTool(simMode)) return null;
    // NOT stripped for a labyrinth target, deliberately. The server does the
    // stripping (api/lib/target.js), and it needs to SEE the food and drink
    // triggers in order to list them back with "stripped on labyrinth entry"
    // beside them — a user who set those thresholds is owed the explanation.
    const players = withLevelGapDebuff(selectedParty.map(playerId => ({
      ...toPlayerDTO(resolvedParty[playerId], { hrid: `player${playerId}` }),
      // Display only — the engine never reads it. The optimiser lists triggers
      // for the whole party, and "player2" does not say whose heal threshold a
      // row is; the character's name does. Echoed back on every trigger row.
      name: characters.characters?.[party[playerId]?.characterId]?.name || undefined,
      // Shrines and seals ride on the UNIT, exactly as the trial path has done
      // since 2026-09-18. The API concatenates this tail onto its shared buff
      // list in api/lib/triggerSearch/poolWorker.js and bounds.js, and the
      // candidate DTOs are deep clones of these (triggerSearch/params.js
      // applyValues), so every candidate is scored on the real character.
      extraBuffs: resolvePlayerExtraBuffs(resolvedParty[playerId], { includeSeals: sealsApply({ simMode, optTarget }), allSeals })
    })));
    return {
      players,
      ...toTargetPayload(optTarget, { zone, difficultyTier, labConfig }),
      // Consumable production times, in seconds — the ironcow currency. Present
      // only on the `iron` price source; without them the optimiser cannot see the
      // food bill and would drive every consumable threshold toward "eat
      // constantly". See buildConsumableCosts. Sent regardless of target: the
      // server ignores them for a labyrinth, where nothing is eaten.
      consumableCosts: buildConsumableCosts(players, {
        prices: pricing.prices,
        fetchedPrices: pricing.fetchedPrices,
        unit: pricing.unit,
        expenseMode: pricing.expenseMode,
        // Hand-entered per-item costs win over the fetched ones. A 0 here is a
        // deliberate "free at the margin", not a missing value.
        itemCostOverrides: pricing.itemCostOverrides
      }),
      // Drop credit: seconds each over the consumable class, only with the Costs
      // page's toggle on and a seconds source (buildDropCreditCosts). The server
      // credits it beside a known bill — a cost table, or nothing slotted to eat
      // (api/lib/optimizerTool.js sanitiseDropCreditCosts) — never in a labyrinth.
      dropCreditCosts: buildDropCreditCosts({
        prices: pricing.prices,
        fetchedPrices: pricing.fetchedPrices,
        unit: pricing.unit,
        expenseMode: pricing.expenseMode,
        itemCostOverrides: pricing.itemCostOverrides,
        dropCredit: pricing.dropCredit
      }),
      // The API's buildExtraBuffs honours mooPass / comExp / comDrop, which is
      // now the whole of `extra` worth sending: seals moved onto the player DTOs
      // above, and the mwix lab keys are a browser-worker concern.
      extra: {
        comExp: extraOptions.comExp,
        comDrop: extraOptions.comDrop,
        mooPass: extraOptions.mooPass
      },
      // Empty, and deliberately still sent: this field is the PARTY-WIDE buff
      // list, and shrines are no longer party-wide. The server composes
      // buildExtraBuffs(extra).concat(guildBuffs), so omitting it would work
      // too — sending [] says the emptiness is meant.
      guildBuffs: []
    };
  }, [
    simMode,
    optTarget,
    labConfig,
    resolvedParty,
    selectedParty,
    characters,
    party,
    zone,
    difficultyTier,
    extraOptions,
    allSeals,
    // usePrices returns a fresh object literal each render, so depend on the stable
    // values inside it rather than the wrapper — otherwise the preview refetches on
    // every keystroke anywhere in the app.
    pricing.prices,
    pricing.fetchedPrices,
    pricing.unit,
    pricing.expenseMode,
    pricing.itemCostOverrides,
    pricing.dropCredit
  ]);

  // ---------------------------------------------------------------------------
  // Trigger optimiser
  // ---------------------------------------------------------------------------
  // Destructured so the callbacks below have stable identities — the hook returns
  // a fresh object literal every render, which would otherwise churn every deps
  // array that mentions it.
  const { runOptimizer: runTriggerOptimizer, preview: triggerOptPreview } = triggerOpt;

  // Objective is left to the server: it picks the time-denominated one when the
  // consumable costs are present, and raw throughput when they are not.
  const triggerOptPayload = useMemo(
    () => toolBase && { ...toolBase, stages: toStages(triggerOptConfig), workers: triggerOptConfig.workers || undefined },
    [toolBase, triggerOptConfig]
  );

  // Reconcile the selection against the latest preview. Trigger addresses are
  // positional, so editing an ability can invalidate a stored selection; drop
  // anything stale, and fall back to "everything searchable" when nothing is left.
  useEffect(() => {
    const rows = triggerOptPreview?.triggers;
    if (!rows) return;
    const searchable = rows.filter(row => row.searchable);
    const valid = new Set(searchable.map(triggerKey));
    setTriggerOptSelection(previous => {
      const kept = previous.filter(entry => valid.has(triggerKey(entry)));
      return kept.length ? kept : searchable;
    });
  }, [triggerOptPreview]);

  useEffect(() => {
    saveTriggerOptState({ config: triggerOptConfig });
  }, [triggerOptConfig]);

  const handleStartTriggerOpt = useCallback(() => {
    if (!triggerOptPayload || triggerOptSelection.length === 0) return;
    runTriggerOptimizer({
      ...triggerOptPayload,
      selection: triggerOptSelection.map(toAddress),
      meta: { optTarget, zone, difficultyTier, labConfig }
    });
  }, [triggerOptPayload, triggerOptSelection, runTriggerOptimizer, optTarget, zone, difficultyTier, labConfig]);

  // -- Equipment optimizer ---------------------------------------------------
  // Same API transport and the same consumable-cost currency as the trigger
  // optimiser, so most of this mirrors the block above. The two differences worth
  // noticing: `scan` replaces `stages` (one stage, not four), and the selection is
  // a list of stable row ids rather than positional addresses.
  const { runOptimizer: runEquipOptimizer, preview: equipOptPreview } = equipOpt;

  // Same per-unit buffs as the trigger optimiser: the scan's candidate DTOs
  // are structuredClones of these (equipmentScan/candidates.js
  // applyEnhancement), so `extraBuffs` survives into every probe.
  const equipOptPayload = useMemo(
    () => toolBase && { ...toolBase, scan: toScan(equipOptConfig), workers: equipOptConfig.workers || undefined },
    [toolBase, equipOptConfig]
  );

  // Reconcile the selection against the latest preview: swapping an item can make
  // a previously scannable slot unscannable (a charm with no combat stats, an item
  // already at +20). Falls back to "everything scannable" when nothing is left,
  // which is also the first-run default.
  useEffect(() => {
    const rows = equipOptPreview?.equipment;
    if (!rows) return;
    const scannable = rows.filter(row => row.scannable).map(row => row.id);
    const valid = new Set(scannable);
    setEquipOptSelection(previous => {
      const kept = previous.filter(id => valid.has(id));
      return kept.length ? kept : scannable;
    });
  }, [equipOptPreview]);

  useEffect(() => {
    saveEquipmentOptState({ config: equipOptConfig });
  }, [equipOptConfig]);

  const handleStartEquipOpt = useCallback(() => {
    if (!equipOptPayload || equipOptSelection.length === 0) return;
    runEquipOptimizer({
      ...equipOptPayload,
      selection: equipOptSelection,
      meta: { optTarget, zone, difficultyTier, labConfig }
    });
  }, [equipOptPayload, equipOptSelection, runEquipOptimizer, optTarget, zone, difficultyTier, labConfig]);

  // Rows for the panels' override editor: the party's slotted consumables, each
  // with its fetched time and whatever the user has said instead. Derived from the
  // shared payload so it cannot drift from the cost table actually being sent —
  // every tool sends the same party (toolBase).
  const consumableCostRows = useMemo(
    () =>
      describeConsumableCosts(toolBase?.players, {
        prices: pricing.prices,
        fetchedPrices: pricing.fetchedPrices,
        unit: pricing.unit,
        expenseMode: pricing.expenseMode,
        itemCostOverrides: pricing.itemCostOverrides
      }),
    [
      toolBase,
      pricing.prices,
      pricing.fetchedPrices,
      pricing.unit,
      pricing.expenseMode,
      pricing.itemCostOverrides
    ]
  );

  // The selected party as engine DTOs, independent of mode. The optimiser payload
  // memos each return null outside their own mode, so the Costs tab — which is not
  // a simulation mode at all — needs its own view of the party.
  const selectedPlayerDTOs = useMemo(
    () => selectedParty.map(playerId =>
      toPlayerDTO(resolvedParty[playerId], { hrid: `player${playerId}` })
    ),
    [resolvedParty, selectedParty]
  );

  // -- All Zones sweep -------------------------------------------------------
  // Destructured for stable identities: the hook returns a fresh object literal
  // every render, which would otherwise churn every deps array mentioning it.
  const { run: runAllZones } = allZones;

  // Exactly the party, buffs and shrines a single Run would send — the sweep
  // is the same simulation done many times, not a different one. That
  // includes each player's own shrines and seals, which ride on the DTO.
  // Shared by the All Zones sweep and Progress's zone finder.
  const sweepBase = useCallback(() => {
    const playerDTOs = selectedParty.map(playerId => ({
      ...toPlayerDTO(resolvedParty[playerId], {
        hrid: `player${playerId}`,
        stripConsumables: mazeContext
      }),
      extraBuffs: resolvePlayerExtraBuffs(resolvedParty[playerId], { includeSeals: sealsApply({ mazeContext }), allSeals })
    }));
    return {
      players: withLevelGapDebuff(playerDTOs),
      workers: allZonesWorkers,
      extra: {
        ...extraOptions,
        mwixLabUpgrades: labConfig.upgrades,
        mwixMaze: { enabled: mazeContext }
      },
      // Party-wide shrines are gone; each DTO carries its own. See the single
      // Run below for the full account.
      guildBuffs: []
    };
  }, [resolvedParty, selectedParty, mazeContext, extraOptions, allSeals, labConfig, allZonesWorkers]);

  const handleRunAllZones = useCallback(() => {
    // Game order (sortIndex), then tier — the pool consumes the list in order,
    // so the table fills roughly easiest-first rather than in Set insertion
    // order.
    //
    // The selection is persisted and is the sole input to the run, so it is
    // validated rather than trusted: an unknown hrid or an out-of-range tier (a
    // hand-edited store, or a data drop that lowers a ceiling) would otherwise
    // reach the engine, which scales monsters by formula rather than by table and
    // would return a plausible-looking row for a tier the game does not offer.
    const order = new Map();
    const tierCeiling = new Map();
    simulableZones(gameData?.zones).forEach((z, index) => {
      order.set(z.hrid, index);
      tierCeiling.set(z.hrid, maxTierFor(z));
    });
    const combos = [...allZonesSelection]
      .map(parseComboKey)
      .filter(
        combo =>
          order.has(combo.zoneHrid) &&
          combo.difficultyTier >= 0 &&
          combo.difficultyTier <= tierCeiling.get(combo.zoneHrid)
      )
      .sort(
        (a, b) =>
          order.get(a.zoneHrid) - order.get(b.zoneHrid) || a.difficultyTier - b.difficultyTier
      );
    if (combos.length === 0) return;
    if (selectedParty.length === 0) return;

    runAllZones({ ...sweepBase(), combos, simulationTimeLimit: allZonesHours * ONE_HOUR, hours: allZonesHours });
    setAllZonesOpen(false);
    setAllZonesView(true);
  }, [
    gameData,
    allZonesSelection,
    allZonesHours,
    selectedParty,
    sweepBase,
    runAllZones,
    setAllZonesOpen
  ]);

  const dungeonRunMode = simMode === 'zone' && !!findZone(gameData?.zones, zone)?.isDungeon;

  // Character names for the party as it is NOW. A run snapshots these into its
  // meta at start, and its results are labelled from that snapshot.
  const playerNames = useMemo(() => {
    const out = {};
    for (const id of [1, 2, 3, 4, 5]) {
      const ref = party[id];
      const character = ref && characters.characters?.[ref.characterId];
      if (character) out[`player${id}`] = `${character.name || character.id} · ${ref.loadoutName}`;
    }
    return out;
  }, [characters, party]);

  // -- Loadout and Abilities: one member against what it wears now ---------
  const { slot: subjectSlot, index: subjectIndex, mainSlot } =
    pickSubjectSlot({ selectedParty, party, mainId: main?.id, picked: subjectPick });
  const subjectOptions = selectedParty.map(id => ({ value: String(id), label: `P${id} · ${playerNames[`player${id}`] ?? ''}` }));
  const subjectNotice = main && mainSlot == null && subjectSlot != null
    ? `${main.name || main.id} is not in the selected party, so this uses P${subjectSlot}.` : null;
  // EPH is a planet's measure; on a dungeon or in the labyrinth the server ranks on its own default.
  const planetTarget = optTarget === 'zone' && !findZone(gameData?.zones, zone)?.isDungeon;

  const loadoutOptPayload = useMemo(() => {
    if (!toolBase || subjectIndex < 0) return null;
    const ref = party[subjectSlot];
    const candidates = loadoutCandidates(characters.characters?.[ref.characterId], ref.loadoutName);
    return { ...toolBase, subjectIndex, candidates,
      // Price what every candidate loadout eats too (as Swaps prices what is owned): left out, a candidate's food is free.
      consumableCosts: buildConsumableCosts([...toolBase.players, ...candidates.map(c => c.player)], {
        prices: pricing.prices, fetchedPrices: pricing.fetchedPrices, unit: pricing.unit,
        expenseMode: pricing.expenseMode, itemCostOverrides: pricing.itemCostOverrides }),
      objective: planetTarget ? loadoutOptConfig.objective : undefined, scan: loadoutOptConfig };
  }, [toolBase, subjectIndex, subjectSlot, party, characters, planetTarget, loadoutOptConfig,
    pricing.prices, pricing.fetchedPrices, pricing.unit, pricing.expenseMode, pricing.itemCostOverrides]);

  const abilityOptPayload = useMemo(() => {
    if (!toolBase || subjectIndex < 0) return null;
    const ref = party[subjectSlot];
    const character = characters.characters?.[ref.characterId];
    return { ...toolBase, subjectIndex,
      // Every ability the character has a level for; the API adds whatever is slotted.
      ownedAbilities: character?.abilityLevels || {},
      // The triggers this loadout last gave each ability: a swapped-in one is tried, and applied, with them
      // (toPlayerDTO drops abilityMemory, so the DTO cannot carry them).
      triggerMemory: character?.loadouts?.[ref.loadoutName]?.triggerMemory || {},
      coordinates: abilityOptConfig.coordinates, search: abilityOptConfig.search, passes: abilityOptConfig.passes,
      objective: planetTarget ? abilityOptConfig.objective : undefined, scan: abilityOptConfig };
  }, [toolBase, subjectIndex, subjectSlot, party, characters, planetTarget, abilityOptConfig]);

  const progressOptPayload = useMemo(() => {
    if (!toolBase || subjectIndex < 0) return null;
    return { ...toolBase, subjectIndex, levels: progressOptConfig.levels, stats: progressOptConfig.stats,
      objective: planetTarget ? progressOptConfig.objective : undefined, scan: progressOptConfig };
  }, [toolBase, subjectIndex, planetTarget, progressOptConfig]);

  const subjectRef = subjectSlot == null ? null : party[subjectSlot];
  const swapKey = subjectRef ? `${subjectRef.characterId}|${subjectRef.loadoutName}` : null;
  const swapAllowed = swapPick?.key === swapKey ? swapPick.allowed : null;
  const swapInventory = characters.characters?.[subjectRef?.characterId]?.inventory;
  const swapOptPayload = useMemo(() => {
    if (!toolBase || subjectIndex < 0) return null;
    // Price every owned consumable, not only the slotted ones: an unpriced candidate would look free under effective EPH.
    const plate = (swapInventory || []).filter((e) => gameData?.items?.[e.itemHrid]?.consumableDetail).map((e) => ({ hrid: e.itemHrid }));
    return { ...toolBase, subjectIndex, owned: swapInventory || [], allowed: swapAllowed ?? undefined,
      search: swapOptConfig.search, passes: swapOptConfig.passes,
      consumableCosts: buildConsumableCosts([...toolBase.players, { food: plate }], {
        prices: pricing.prices, fetchedPrices: pricing.fetchedPrices, unit: pricing.unit,
        expenseMode: pricing.expenseMode, itemCostOverrides: pricing.itemCostOverrides }),
      objective: planetTarget ? swapOptConfig.objective : undefined, scan: swapOptConfig };
  }, [toolBase, subjectIndex, swapInventory, gameData, swapAllowed, swapOptConfig, planetTarget,
    pricing.prices, pricing.fetchedPrices, pricing.unit, pricing.expenseMode, pricing.itemCostOverrides]);

  // -- The labyrinth tools: every room of one character's run, not one fight ---------
  const labCharacter = characters.characters?.[subjectRef?.characterId];
  const labSnapshot = snapshots[labCharacter?.game?.id];
  // Fill the lab-shop levels from the game. Keyed by value, so a level edited by hand
  // stays until the character, or its levels in the game, change.
  const gameUpgrades = JSON.stringify(gameLabConfig(labSnapshot)?.upgrades ?? null);
  useEffect(() => {
    const upgrades = JSON.parse(gameUpgrades);
    if (upgrades) setLabConfig(prev => ({ ...prev, upgrades }));
  }, [labCharacter?.id, gameUpgrades]);
  const labRoomPicks = labPicks[labCharacter?.id];
  const labGearEdits = labGear[labCharacter?.id];
  const labRooms = useMemo(() => monsterKits(labCharacter, labSnapshot, labRoomPicks), [labCharacter, labSnapshot, labRoomPicks]);
  const labRunPayload = useMemo(() => (toolBase && optTarget === 'labyrinth' && labCharacter ? labPayload({
    character: labCharacter, snapshot: labSnapshot, picks: labRoomPicks, gearEdits: labGearEdits, plan: labPlan, labConfig, extra: toolBase.extra, gameData,
    buffsOf: (player) => resolvePlayerExtraBuffs(player, { includeSeals: false })
  }) : null), [toolBase, optTarget, labCharacter, labSnapshot, labRoomPicks, labGearEdits, labPlan, labConfig, gameData]);
  const labBuildPayload = useMemo(() => labRunPayload && { ...labRunPayload, skills: undefined, monsters: labTicked, starts: labPlan.starts,
    owned: labCharacter?.inventory || [], ownedAbilities: labCharacter?.abilityLevels || {} }, [labRunPayload, labTicked, labPlan.starts, labCharacter]);
  const { runOptimizer: runLabRun } = labRun;
  const { runOptimizer: runLabBuild } = labBuild;
  const handleStartLabRun = useCallback(() => { if (labRunPayload) runLabRun(labRunPayload); }, [runLabRun, labRunPayload]);
  const handleStartLabBuild = useCallback(() => {
    if (labBuildPayload) runLabBuild({ ...labBuildPayload, meta: { characterId: labCharacter?.id } });
  }, [runLabBuild, labBuildPayload, labCharacter]);
  const pickLabRooms = useCallback((characterId, picked) => setLabPicks(all => {
    const rooms = { ...all[characterId] };
    for (const [room, depth, name] of picked) {
      rooms[room] = [rooms[room]?.[0] ?? null, rooms[room]?.[1] ?? null];
      rooms[room][depth] = name;
    }
    return { ...all, [characterId]: rooms };
  }), [setLabPicks]);
  /** Lab Builds' Save: each build becomes a stored loadout, and that room's pick. One build for every depth fills both. */
  const saveLabBuilds = useCallback((rows, result) => {
    const { characterId } = result.meta;
    const named = rows.map(row => ({ row, name: buildName(row, gameData?.monsters?.[row.monster]?.name ?? row.monster, result.swapFloor) }));
    setCharacters(store => named.reduce((next, { row, name }) => setLoadout(next, characterId, name, buildLoadout(row.kit)), store));
    pickLabRooms(characterId, named.flatMap(({ row, name }) => (result.swapFloor == null ? [0, 1] : [row.depth]).map(depth => [row.monster, depth, name])));
  }, [gameData, pickLabRooms]);

  // A run remembers whose loadout it measured, so Apply writes there — and the abilities it measured, so Abilities'
  // Apply writes only the slots a row changed.
  const startSubjectRun = useCallback((run, payload) => {
    if (!payload) return;
    run({ ...payload, meta: { optTarget, zone, difficultyTier, labConfig,
      subject: { slot: subjectSlot, ...party[subjectSlot], abilities: payload.players[payload.subjectIndex]?.abilities },
      // The party as measured: the zone finder refuses a build edited since (levels, gear, abilities, other members).
      build: JSON.stringify(payload.players) } });
  }, [optTarget, zone, difficultyTier, labConfig, subjectSlot, party]);

  // Stable, as handleStartTriggerOpt / handleStartEquipOpt are, so handleStartSimulation's useCallback holds.
  const { runOptimizer: runLoadoutOptimizer } = loadoutOpt;
  const { runOptimizer: runAbilityOptimizer } = abilityOpt;
  const handleStartLoadoutOpt = useCallback(
    () => startSubjectRun(runLoadoutOptimizer, loadoutOptPayload), [startSubjectRun, runLoadoutOptimizer, loadoutOptPayload]);
  const handleStartAbilityOpt = useCallback(
    () => startSubjectRun(runAbilityOptimizer, abilityOptPayload), [startSubjectRun, runAbilityOptimizer, abilityOptPayload]);
  const { runOptimizer: runProgressOptimizer } = progressOpt;
  const handleStartProgressOpt = useCallback(
    () => startSubjectRun(runProgressOptimizer, progressOptPayload), [startSubjectRun, runProgressOptimizer, progressOptPayload]);

  // Progress's "Find top 10 zones": the subject's charm / coffee variants over every simulable zone and tier.
  // Built ahead of the click so the button can say how many runs it would start.
  const { start: startZoneFinder } = zoneFinder;
  const finderJob = useMemo(() => {
    const r = progressOpt.results;
    const slot = r?.meta?.subject?.slot;
    const index = selectedParty.indexOf(slot);
    if (!r?.rows?.length || index < 0 || !gameData) return null;
    const base = sweepBase();
    const variants = finderVariants(base.players[index], r.rows, gameData.items);
    return {
      base: { ...base, variants: Object.fromEntries(variants.map(v => [v.key, base.players.map((p, i) => (i === index ? v.player : p))])) },
      combos: simulableZones(gameData.zones).flatMap(z => zoneTiers(z).flatMap(difficultyTier =>
        variants.map(v => ({ zoneHrid: z.hrid, difficultyTier, variant: v.key })))),
      progressRows: r.rows, subjectHrid: `player${slot}`, variants, monsters: gameData.monsters, items: gameData.items };
  }, [progressOpt.results, selectedParty, gameData, sweepBase]);
  const handleFindZones = useCallback(() => finderJob && startZoneFinder(finderJob), [finderJob, startZoneFinder]);
  // The party as Progress would send it now, to compare with the build it measured.
  const progressBuild = useMemo(() => progressOptPayload && JSON.stringify(progressOptPayload.players), [progressOptPayload]);
  const { runOptimizer: runSwapOptimizer } = swapOpt;
  const handleStartSwapOpt = useCallback(
    () => startSubjectRun(runSwapOptimizer, swapOptPayload), [startSubjectRun, runSwapOptimizer, swapOptPayload]);

  /** Loadout's Apply: wear that loadout in the slot the run measured. */
  const applyLoadoutRow = useCallback((row, subject) => {
    if (!characters.characters?.[subject?.characterId]?.loadouts?.[row.name]) return;
    bindSlot(subject.slot, { characterId: subject.characterId, loadoutName: row.name });
  }, [characters, bindSlot]);

  /** Abilities' Apply: the slots the row changed into the loadout the run measured, as it is NOW (candidateOptimizer.js). */
  const applyAbilityRow = useCallback((row, subject) => {
    const player = resolveRef(characters, subject);
    if (player) applyPlayerEdit(subject, withAbilities(player, applyAbilityChanges(player, row.abilities, subject.abilities)));
  }, [characters, applyPlayerEdit]);

  /** Swaps' Apply: the row's changes into the loadout the run measured, through the same store path as the sheet. */
  const applySwapRow = useCallback((row, subject) => {
    const player = resolveRef(characters, subject);
    if (player) applyPlayerEdit(subject, applySwapChanges(player, row.changes));
  }, [characters, applyPlayerEdit]);

  // Party loop (Swaps, Abilities): each selected member in turn gets that tool's best single change (a clear gain only)
  // applied, for `passes` rounds of the party. A state machine over renders: each step waits for the payload and preview.
  const [partyLoop, setPartyLoop] = useState(null); // { kind, passes, pass, order, i, phase: pick|run|wait|done, applied, changed, stopped, pruned: {slot: [candidate id]} }
  const [partyLoopPasses, setPartyLoopPasses] = useState(5);
  const swapReady = useMemo(() => samePayload(swapOpt.previewFor, swapOptPayload), [swapOpt.previewFor, swapOptPayload]);
  const loopTools = useMemo(() => ({
    swap: { engine: swapOpt, payload: swapOptPayload, run: runSwapOptimizer, apply: applySwapRow },
    ability: { engine: abilityOpt, payload: abilityOptPayload, run: runAbilityOptimizer, apply: applyAbilityRow }
  }), [swapOpt, swapOptPayload, runSwapOptimizer, applySwapRow, abilityOpt, abilityOptPayload, runAbilityOptimizer, applyAbilityRow]);
  const loopTool = partyLoop ? loopTools[partyLoop.kind] : null;
  // Abilities' later passes skip what this member's earlier turns measured as clearly worse (prunedAfterTurn).
  const loopSlot = partyLoop?.order[partyLoop.i];
  const loopPruned = partyLoop?.pruned?.[loopSlot];
  const loopPayload = useMemo(() => (loopTool?.payload && partyLoop?.kind === 'ability'
    ? { ...loopTool.payload, exclude: loopPruned || [] } : loopTool?.payload), [loopTool, partyLoop?.kind, loopPruned]);
  const loopReady = useMemo(() => !!loopTool && samePayload(loopTool.engine.previewFor, loopPayload), [loopTool, loopPayload]);
  useEffect(() => {
    if (!partyLoop || partyLoop.phase === 'done' || !loopTool) return;
    const { engine } = loopTool;
    const payload = loopPayload;
    const stopLoop = () => setPartyLoop(l => ({ ...l, phase: 'done', stopped: true }));
    const slot = partyLoop.order[partyLoop.i];
    if (partyLoop.phase === 'pick') {
      if (!selectedParty.includes(slot)) setPartyLoop(l => nextPartyStep(l, false));
      else { setSubjectPick(slot); setPartyLoop(l => ({ ...l, phase: 'run' })); }
      return;
    }
    if (partyLoop.phase === 'run') {
      if (subjectSlot !== slot || engine.previewing) return;
      if (engine.error) { stopLoop(); return; }
      // Its own preview, so the loop goes on with another tool open (the panel previews only the open one).
      if (!loopReady) { engine.fetchPreview(payload); return; }
      if (!engine.preview?.candidates) { setPartyLoop(l => nextPartyStep(l, false)); return; }
      // One change at a time whatever the panel's search mode: a turn applies a single change.
      startSubjectRun(loopTool.run, { ...payload, search: 'swaps' });
      setPartyLoop(l => ({ ...l, phase: 'wait' }));
      return;
    }
    if (engine.loading) return;
    const r = engine.results;
    // Cancelled or failed: the results are an earlier run's, or none.
    if (engine.error || engine.stale || r?.meta?.subject?.slot !== slot) { stopLoop(); return; }
    const row = headlineRow(r.rows);
    if (row) loopTool.apply(row, r.meta.subject);
    setPartyLoop(l => ({ ...nextPartyStep(l, !!row),
      // An applied change moves every member's baseline (party fights), so every prune list starts again.
      pruned: l.kind !== 'ability' ? l.pruned : row ? {} : { ...l.pruned, [slot]: prunedAfterTurn(l.pruned?.[slot], r.rows, false) } }));
  }, [partyLoop, loopTool, loopPayload, loopReady, selectedParty, subjectSlot, startSubjectRun]);
  const partyLoopRunning = !!partyLoop && partyLoop.phase !== 'done';
  const togglePartyLoop = useCallback((kind) => {
    if (partyLoopRunning) { loopTool?.engine.cancel(); setPartyLoop(l => ({ ...l, phase: 'done', stopped: true })); return; }
    if (selectedParty.length) setPartyLoop({ kind, passes: partyLoopPasses, pass: 1, order: [...selectedParty], i: 0, phase: 'pick', applied: 0, changed: false, pruned: {} });
  }, [partyLoopRunning, loopTool, selectedParty, partyLoopPasses]);
  const partyLoopControls = (kind, engine, noun) => {
    const mine = partyLoop?.kind === kind;
    return (
      <>
        <Group gap="xs" align="flex-end">
          <NumberInput size="xs" w={90} label="Party loops" min={1} max={20} value={partyLoopPasses}
            onChange={(v) => setPartyLoopPasses(Math.max(1, Math.min(20, Math.floor(Number(v)) || 1)))} disabled={partyLoopRunning} />
          <Button size="xs" variant={partyLoopRunning ? 'light' : 'filled'} color={partyLoopRunning ? 'red' : undefined}
            onClick={() => togglePartyLoop(kind)} disabled={partyLoopRunning ? !mine : (!selectedParty.length || engine.loading)}>
            {partyLoopRunning ? 'Stop party loop' : 'Optimise party'}
          </Button>
        </Group>
        <Text size="xs" c="dimmed">{mine
          ? partyLoop.phase === 'done'
            ? `${partyLoop.stopped ? 'Stopped' : 'Done'}: ${partyLoop.applied} ${noun}${partyLoop.applied === 1 ? '' : 's'} applied.`
            : `Loop ${partyLoop.pass}/${partyLoop.passes} · P${partyLoop.order[partyLoop.i]} · ${partyLoop.applied} applied so far`
              + (loopPruned?.length ? ` · ${loopPruned.length} clearly worse skipped.` : '.')
          : `Each member in turn takes its best clear-gain ${noun}, round the party; stops early when a loop changes nothing.`}</Text>
      </>
    );
  };

  const subjectPanelProps = (engine, config, setConfig, costRows) => ({
    preview: engine.preview, previewing: engine.previewing, loading: engine.loading,
    config, onConfigChange: setConfig, subjectOptions, subject: subjectSlot == null ? null : String(subjectSlot),
    onSubjectChange: (value) => setSubjectPick(Number(value)), subjectNotice, pricing, consumableCostRows: costRows
  });
  // What the server will compare: it caps the list and reports the rest as skipped (api/lib/tools/loadout.js).
  // Read from a preview of THIS payload; until one arrives, the payload's own list (and Run waits for it).
  const loadoutFresh = useMemo(() => samePayload(loadoutOpt.previewFor, loadoutOptPayload), [loadoutOpt.previewFor, loadoutOptPayload]);
  const loadoutCount = (loadoutFresh ? loadoutOpt.preview?.candidates : loadoutOptPayload?.candidates.length) || 0;
  const abilityCount = abilityOpt.preview?.candidates ?? 0;
  const progressCount = progressOpt.preview?.candidates ?? 0;
  const swapCount = swapOpt.preview?.candidates ?? 0;

  // The optimiser tools, keyed by their TOOLS value. Every mode-generic site
  // below (Run, Stop, the settings panel, the results pane) reads the open one,
  // so adding a tool is a TOOLS entry, its hook and payload above, and one entry
  // here. `panel` and `results` are render functions, so only the open tool's run.
  const tools = {
    triggerOpt: {
      engine: triggerOpt,
      payload: triggerOptPayload,
      start: handleStartTriggerOpt,
      runLabel: `Optimise ${triggerOptSelection.length} threshold${triggerOptSelection.length === 1 ? '' : 's'}`,
      runDisabled: !triggerOpt.preview || triggerOpt.previewing || triggerOptSelection.length === 0,
      empty: 'Pick which trigger thresholds to search above, then press Run.',
      panel: (costRows) => (
        <TriggerOptimizerPanel
          preview={triggerOpt.preview}
          previewing={triggerOpt.previewing}
          selection={triggerOptSelection}
          onSelectionChange={setTriggerOptSelection}
          config={triggerOptConfig}
          onConfigChange={setTriggerOptConfig}
          loading={triggerOpt.loading}
          pricing={pricing}
          consumableCostRows={costRows}
        />
      ),
      results: (r, onClear) => (
        <TriggerOptimizerResults
          results={r}
          items={gameData?.items}
          abilities={gameData?.abilities}
          onClear={onClear}
        />
      )
    },
    equipOpt: {
      engine: equipOpt,
      payload: equipOptPayload,
      start: handleStartEquipOpt,
      runLabel: 'Run equipment scan',
      runDisabled: !equipOptPayload || equipOptSelection.length === 0,
      empty: 'Pick which equipment slots to probe above, then press Run.',
      panel: (costRows) => (
        <EquipmentOptimizerPanel
          preview={equipOpt.preview}
          previewing={equipOpt.previewing}
          selection={equipOptSelection}
          onSelectionChange={setEquipOptSelection}
          config={equipOptConfig}
          onConfigChange={setEquipOptConfig}
          loading={equipOpt.loading}
          pricing={pricing}
          consumableCostRows={costRows}
        />
      ),
      results: (r, onClear) => (
        <EquipmentOptimizerResults
          results={r}
          onClear={onClear}
          gameItems={gameData?.items}
          pricing={pricing}
          protectionPricing={equipOptConfig.protectionPricing}
          protectAt={equipOptConfig.protectAt}
          onProtectionPricingChange={(value) =>
            setEquipOptConfig(prev => ({ ...prev, protectionPricing: value }))
          }
          onProtectAtChange={(value) =>
            setEquipOptConfig(prev => ({ ...prev, protectAt: value }))
          }
        />
      )
    },
    loadoutOpt: {
      engine: loadoutOpt,
      payload: loadoutOptPayload,
      start: handleStartLoadoutOpt,
      runLabel: `Compare ${loadoutCount} loadout${loadoutCount === 1 ? '' : 's'}`,
      runDisabled: !loadoutCount || loadoutOpt.previewing || !loadoutFresh,
      empty: 'Pick whose saved loadouts to compare above, then press Run.',
      panel: (costRows) => (
        <CandidateOptimizerPanel {...subjectPanelProps(loadoutOpt, loadoutOptConfig, setLoadoutOptConfig, costRows)}
          title="Loadout" blurb="Simulates every saved loadout of one character at this target against the one it wears now, on shared seeds.">
          <Text size="xs" c="dimmed">{loadoutOptPayload?.candidates.length
            ? `Against ${party[subjectSlot]?.loadoutName}: ${loadoutOptPayload.candidates.map(c => c.name).join(', ')}.`
            : 'This character has no other saved loadout.'}</Text>
          {loadoutFresh && loadoutOpt.preview?.skipped > 0 && <Text size="xs" c="orange">Only the first {loadoutCount} are compared; {loadoutOpt.preview.skipped} more are left out.</Text>}
        </CandidateOptimizerPanel>
      ),
      results: (r, onClear) => (
        <CandidateResults results={r} title="Loadout" currentLabel={`${r.meta?.subject?.loadoutName ?? 'Current'} (worn)`}
          applyLabel="Wear" onApply={(row) => applyLoadoutRow(row, r.meta?.subject)} onClear={onClear} />
      )
    },
    abilityOpt: {
      engine: abilityOpt,
      payload: abilityOptPayload,
      start: handleStartAbilityOpt,
      runLabel: abilityOptConfig.search === 'best' ? 'Find the best combination' : `Try ${abilityCount} change${abilityCount === 1 ? '' : 's'}`,
      runDisabled: !abilityCount || abilityOpt.previewing || !!abilityOpt.preview?.refusal,
      empty: 'Pick which ability slots to try above, then press Run.',
      panel: (costRows) => (
        <CandidateOptimizerPanel {...subjectPanelProps(abilityOpt, abilityOptConfig, setAbilityOptConfig, costRows)}
          title="Abilities" blurb="Tries each ability this character has a level for in each unlocked slot (the aura slot takes specials only) and each cast order of abilities 1–4, against the current setup on shared seeds.">
          <AbilitySearchOptions preview={abilityOpt.preview} config={abilityOptConfig} onConfigChange={setAbilityOptConfig} loading={abilityOpt.loading} />
          {partyLoopControls('ability', abilityOpt, 'ability change')}
        </CandidateOptimizerPanel>
      ),
      results: (r, onClear) => (
        <CandidateResults results={r} title="Abilities" currentLabel="Current abilities"
          onApply={(row) => applyAbilityRow(row, r.meta?.subject)} onClear={onClear} />
      )
    },
    progressOpt: {
      engine: progressOpt,
      payload: progressOptPayload,
      start: handleStartProgressOpt,
      runLabel: `Measure ${progressCount} level-up${progressCount === 1 ? '' : 's'}`,
      runDisabled: !progressCount || progressOpt.previewing,
      empty: 'Pick whose levels to probe above, then press Run.',
      panel: (costRows) => (
        <CandidateOptimizerPanel {...subjectPanelProps(progressOpt, progressOptConfig, setProgressOptConfig, costRows)}
          title="Progress" blurb="Raises the weapon's damage stat, attack, any ticked stat and each slotted ability by the same number of levels, one at a time, against the current levels on shared seeds; the gain is divided by the levels added.">
          <ProgressOptions preview={progressOpt.preview} config={progressOptConfig} onConfigChange={setProgressOptConfig} loading={progressOpt.loading} />
        </CandidateOptimizerPanel>
      ),
      results: (r, onClear) => {
        const s = r.meta?.subject;
        // The finder needs the measured character still in the party as measured.
        const moved = !s || !selectedParty.includes(s.slot) || party[s.slot]?.characterId !== s.characterId
          || party[s.slot]?.loadoutName !== s.loadoutName || r.meta?.build !== progressBuild;
        return (
          <Stack gap="md">
            <CandidateResults results={r} title="Progress" currentLabel="Current levels" extraColumns={progressColumns(pricing)} onClear={onClear} />
            <ZoneFinderResults finder={zoneFinder} current={zoneFinder.job?.progressRows === r.rows} onFind={handleFindZones}
              disabled={activeLoading || progressOpt.stale || !!r.saturated || !r.rows?.length || moved}
              planned={moved ? null : finderJob} workers={allZonesWorkers} zones={gameData?.zones} items={gameData?.items} />
          </Stack>
        );
      }
    },
    swapOpt: {
      engine: swapOpt,
      payload: swapOptPayload,
      start: handleStartSwapOpt,
      runLabel: swapOptConfig.search === 'best' ? 'Find the best combination' : `Try ${swapCount} swap${swapCount === 1 ? '' : 's'}`,
      runDisabled: !swapCount || swapOpt.previewing || !!swapOpt.preview?.refusal,
      empty: 'Tick which owned items to try above, then press Run.',
      panel: (costRows) => (
        <CandidateOptimizerPanel {...subjectPanelProps(swapOpt, swapOptConfig, setSwapOptConfig, costRows)} title="Swaps"
          blurb="Tries the food, drinks and gear this character owns (and can wear), one swap at a time or the best combination, against the current setup on shared seeds.">
          <SwapOptions preview={swapOpt.preview} config={swapOptConfig} onConfigChange={setSwapOptConfig} loading={swapOpt.loading}
            allowed={swapAllowed} onAllowedChange={(allowed) => setSwapPick({ key: swapKey, allowed })} hasInventory={!!swapInventory}
            ready={swapReady} />
          {partyLoopControls('swap', swapOpt, 'swap')}
        </CandidateOptimizerPanel>
      ),
      results: (r, onClear) => (
        <CandidateResults results={r} title="Swaps" currentLabel="Current setup" onApply={(row) => applySwapRow(row, r.meta?.subject)} onClear={onClear} />
      )
    }
  };
  const labPanelProps = (engine) => ({ plan: labPlan, onPlanChange: setLabPlan, loading: engine.loading, character: labCharacter, snapshot: labSnapshot,
    rooms: labRooms, picks: labRoomPicks, onPick: (room, depth, name) => pickLabRooms(labCharacter.id, [[room, depth, name]]),
    subjectOptions, subject: subjectSlot == null ? null : String(subjectSlot), onSubjectChange: (value) => setSubjectPick(Number(value)),
    monsters: gameData?.monsters, labConfig, onLabConfigChange: setLabConfig });
  tools.labRun = {
    engine: labRun,
    payload: labRunPayload,
    start: handleStartLabRun,
    runLabel: 'Full Run',
    runDisabled: !labRun.preview?.rooms || labRun.previewing,
    empty: 'Give each room its loadout above, then press Full Run.',
    panel: () => <LabPanel {...labPanelProps(labRun)} items={gameData?.items} skills={labRunPayload?.skills} gearEdits={labGearEdits}
      onGearEdit={(skill, edits) => setLabGear(all => ({ ...all, [labCharacter.id]: { ...all[labCharacter.id], [skill]: edits } }))} />,
    results: (r, onClear) => <LabRunResults results={r} monsters={gameData?.monsters} items={gameData?.items} onClear={onClear} />
  };
  tools.labBuild = {
    engine: labBuild,
    payload: labBuildPayload,
    start: handleStartLabBuild,
    runLabel: `Find ${labBuild.preview?.builds ?? 0} build${labBuild.preview?.builds === 1 ? '' : 's'}`,
    runDisabled: !labBuild.preview?.builds || labBuild.previewing,
    empty: 'Tick the monsters to build for above, then press Find. It can take a while: leave the tab open.',
    panel: () => <LabPanel builds ticked={labTicked} onTickedChange={setLabTicked} {...labPanelProps(labBuild)}
      error={labCharacter && !labCharacter.inventory ? 'Import this character from the game (again) to list what it owns; until then only worn gear is known.' : null} />,
    results: (r, onClear) => <LabBuildResults results={r} monsters={gameData?.monsters} items={gameData?.items} abilities={gameData?.abilities} onClear={onClear}
      onSave={characters.characters?.[r.meta?.characterId] ? (rows) => saveLabBuilds(rows, r) : undefined} />
  };
  // The header, progress bar and results pane read from whichever engine the
  // current mode uses: a tool's API hook, or the browser worker.
  const tool = isTool(simMode) ? tools[simMode] : null;
  const isApiOpt = !!tool;
  const apiEngine = tool?.engine;

  // Re-preview the open tool on every configuration change, debounced: a cheap
  // server-side call, but editing a threshold fires this on each keystroke.
  const toolPayload = tool?.payload;
  const fetchToolPreview = tool?.engine.fetchPreview;
  const startTool = tool?.start;
  useEffect(() => {
    if (!toolPayload) return undefined;
    const timer = setTimeout(() => fetchToolPreview(toolPayload), 350);
    return () => clearTimeout(timer);
  }, [toolPayload, fetchToolPreview]);

  const handleStartSimulation = useCallback(() => {
    // A single run replaces the sweep table with its own results — two answers
    // in one pane, one of them stale, helps nobody.
    setAllZonesView(false);
    if (simMode === 'guildTrial') {
      handleStartTrial();
      return;
    }
    if (startTool) {
      startTool();
      return;
    }
    // Every selected slot is empty or dangling: there is nothing to simulate.
    if (selectedParty.length === 0) return;
    const isLab = simMode === 'labyrinth';
    // The game STRIPS every consumable (food, drinks, teas) on labyrinth
    // entry — the player walks in with gear and abilities only; the supply
    // crates are the sole nutrition inside. MWIX's labyrinth-sim enforces
    // the same rule (tampermonkey/src/modules/labyrinth-sim). NOTE: the old
    // upstream's simulator does NOT strip consumables for lab sims, which inflates
    // its predicted clear rates — we deliberately match the game instead.
    const stripConsumables = isLab || mazeContext;

    // Build player DTOs for all selected players (shared transform — see
    // utils/playerDTO.js — so zone/lab and trials never drift apart).
    const playerDTOs = selectedParty.map(playerId => ({
      ...toPlayerDTO(resolvedParty[playerId], { hrid: `player${playerId}`, stripConsumables }),
      extraBuffs: resolvePlayerExtraBuffs(resolvedParty[playerId], { includeSeals: sealsApply({ simMode, mazeContext }), allSeals })
    }));
    const extra = {
      ...extraOptions,
      // Lab-shop upgrades apply only when the maze context is on; the
      // worker gates them on extra.mwixMaze.enabled (see csim/src/worker.js).
      mwixLabUpgrades: labConfig.upgrades,
      mwixMaze: { enabled: isLab || mazeContext }
    };

    // The run fields hold whatever was typed until they lose focus; a start
    // straight from the keyboard clamps them here too (and shows the result).
    const runs = clampRunCount(dungeonRuns);
    const runHours = clampRunHours(maxRunHours);
    if (dungeonRunMode) {
      setDungeonRuns(runs);
      setMaxRunHours(runHours);
    }
    // Workers only for a zone known to be a planet: an unloaded or unknown
    // zone might be a dungeon, which must never be repeated in hours mode.
    const workers = clampZoneWorkers(zoneWorkers);
    const planet = !isLab && findZone(gameData?.zones, zone)?.isDungeon === false;
    if (planet) setZoneWorkers(workers);

    runSimulation({
      players: withLevelGapDebuff(playerDTOs),
      zone: isLab ? null : { zoneHrid: zone, difficultyTier },
      labyrinth: isLab
        ? {
            labyrinthHrid: labConfig.monsterHrid,
            roomLevel: labConfig.roomLevel,
            crates: Object.values(labConfig.crates).filter(Boolean)
          }
        : null,
      simulationTimeLimit: duration * ONE_HOUR,
      ...(dungeonRunMode ? { maxRuns: runs, maxRunDurationNs: runHours * ONE_HOUR } : {}),
      ...(planet ? { zoneRuns: workers } : {}),
      extra,
      // Shrine buffs are still permanent character buffs that apply to every
      // fight (the game exposes them via
      // guildActionTypeBuffsMap["/action_types/combat"]) — but they are bought
      // per MEMBER, so they are no longer a party-wide list. Each player's own
      // shrines, and their own seals, ride on their DTO as `extraBuffs`, which
      // src/worker.js concatenates onto this list. This field now carries
      // nothing on the zone/labyrinth path, and is kept explicit so that a
      // reader does not have to wonder whether it was forgotten.
      guildBuffs: [],
      // Labels as of this run, so re-binding a slot later does not relabel it.
      meta: { playerNames }
    });
  }, [resolvedParty, selectedParty, simMode, zone, difficultyTier, labConfig, mazeContext, duration, zoneWorkers, gameData, dungeonRunMode, dungeonRuns, maxRunHours, extraOptions, allSeals, runSimulation, handleStartTrial, startTool, playerNames]);

  // Pickers for the slot binder, and the label the party checkboxes wear.
  const characterOptions = useMemo(
    () => Object.values(characters.characters || {})
      .map(c => ({ value: c.id, label: c.name || c.id }))
      .sort((a, b) => a.label.localeCompare(b.label)),
    [characters]
  );
  // What the member sheet's character has edited over the game.
  const activeCharacter = characters.characters?.[party[activeTab]?.characterId];
  const activeGame = gameVersions[activeCharacter?.game?.id];
  const activeChanges = useMemo(() => gameChanges(activeCharacter, activeGame), [activeCharacter, activeGame]);
  const activeLoadoutOptions = useMemo(() => Object.keys(activeCharacter?.loadouts || {})
    .map(name => ({ value: name, label: activeChanges.includes(`loadouts:${name}`) ? `${name} · edited` : name })), [activeCharacter, activeChanges]);
  // Rail card labels: character name and loadout, read from the store.
  const railLabels = useMemo(() => {
    const out = {};
    for (const id of PARTY_SLOTS) {
      const ref = party[id];
      const character = ref && characters.characters?.[ref.characterId];
      out[id] = character
        ? { name: character.name || character.id, loadout: ref.loadoutName }
        : { name: `P${id}`, loadout: '' };
    }
    return out;
  }, [characters, party]);
  const handleToggleInRun = useCallback((id) => {
    const next = selectedPlayers.includes(id)
      ? selectedPlayers.filter(x => x !== id)
      : [...selectedPlayers, id];
    handleSelectedPlayersChange(next.map(String));
  }, [selectedPlayers, handleSelectedPlayersChange]);
  const handleSelectMember = useCallback((id) => {
    if (sheetOpen && activeTab === id) {
      setSheetOpen(false);
      return;
    }
    setActiveTab(id);
    setSheetOpen(true);
    closeNav();
  }, [sheetOpen, activeTab, setSheetOpen, closeNav]);
  const handleMainChange = useCallback(
    (c) => setMainRef({ id: c.id, gameId: c.game?.id ?? null }), [setMainRef]);
  // The chip's "Import character" (nothing stored): the import lives in the member
  // sheet, which Trial and Costs do not show, so land on Zone with P1's sheet open.
  const handleOpenImport = useCallback(() => {
    if (simMode === 'guildTrial' || simMode === 'itemCosts') setSimMode('zone');
    setActiveTab(1);
    setSheetOpen(true);
    closeNav();
  }, [simMode, setSheetOpen, closeNav]);

  // The sweep shows its table in zone mode only; switching to Lab or Trials
  // hides it without discarding it, so coming back finds it where you left it.
  const showAllZones = simMode === 'zone' && allZonesView;
  // A running sweep counts as loading in EVERY mode, including the optimisers:
  // it owns the machine's cores until it finishes, so a Run button that invited a
  // second engine to start beside it would be lying — and with Stop hidden, the
  // sweep could not be called off from the mode the user happened to be in.
  const activeSweep = zoneFinder.running ? zoneFinder : allZones.running ? allZones : null;
  const sweeping = !!activeSweep;
  const activeLoading = (isApiOpt ? apiEngine.loading : simLoading) || sweeping;
  // The label and the number must describe the SAME engine. Gating the label on
  // `sweeping` while the number fell through to whichever engine ran last printed
  // "Sweeping zones — 12/78 done · 100.0%" from a single run finished minutes ago.
  const activeProgress = sweeping
    ? activeSweep.progress
    : isApiOpt
      ? apiEngine.progress
      : simProgress;
  const activeResults = isApiOpt ? apiEngine.results : results;
  const activeError = isApiOpt ? apiEngine.error : simError;
  // The sweep wins: it is the only engine that can be running while the user is
  // looking at a different mode, so Stop must reach it from anywhere.
  const handleStop = sweeping ? activeSweep.cancel : isApiOpt ? apiEngine.cancel : cancelRun;

  const isTrial = simMode === 'guildTrial';
  const isCosts = simMode === 'itemCosts';
  // One Run, in the run strip, for every mode. The optimisers' panels hold
  // settings only; their Run label keeps the count their own button showed.
  const runButtonProps = isApiOpt ? { runLabel: tool.runLabel, runDisabled: tool.runDisabled } : {};
  // Costs is a settings view: no party editing, so no sheet.
  const showSheet = sheetOpen && !isCosts;
  // A new run no longer clears the old results (that unmounted the results
  // tree and reset its tabs). Until the new figures arrive, the old ones stay
  // on screen, dimmed and badged as the previous run, so they are never read
  // as current. Costs and the All Zones sweep are separate views and never
  // stale in this sense.
  const resultsStale = !!activeResults && !isCosts && !showAllZones
    && (isApiOpt ? apiEngine.stale : simStale);
  // The results header's Clear: empties this mode's results pane. Offered only
  // while nothing is running (a run in progress is stopped with Stop).
  const clearActiveResults = activeLoading
    ? undefined
    : (isApiOpt ? apiEngine.clearResults : clearSimResults);

  return (
    <AppShell
      // Two rows: brand, target, Costs and the cog (56) over the tool tabs (40).
      header={{ height: 96 }}
      navbar={{ width: navbarWidth, breakpoint: 'sm', collapsed: { mobile: !navOpened } }}
      aside={{ width: 500, breakpoint: '90em', collapsed: { desktop: !showSheet, mobile: !showSheet } }}
      padding="md"
    >
      <AppShell.Header>
        <HeaderControls
          part="header"
          simMode={simMode}
          onSimModeChange={setSimMode}
          optTarget={optTarget}
          onOptTargetChange={setOptTarget}
          labConfig={labConfig}
          autoImport={autoImportOn}
          onAutoImportChange={setAutoImportOn}
          characterChip={
            <MainCharacterChip
              characters={characters}
              main={main}
              onChange={handleMainChange}
              onImport={handleOpenImport}
            />
          }
        >
          <Group gap="xs" wrap="nowrap">
            <Burger opened={navOpened} onClick={handleToggleNav} hiddenFrom="sm" size="sm" aria-label="Toggle party rail" />
            {/* On phones the brand moves to the top of the rail (below), so
                the mode tabs have the header to themselves. */}
            <Title order={4} style={{ whiteSpace: 'nowrap' }} visibleFrom="sm">
              MWI Combat Simulator
            </Title>
            <Badge variant="light" color="teal" size="sm" visibleFrom="sm">
              in-browser
            </Badge>
            {TEST_BUILD && (
              <Badge variant="filled" color="red" size="sm" title="Built from the test server's game data">
                TEST DATA · {DATA_VERSION}
              </Badge>
            )}
            {(mazeContext || simMode === 'labyrinth' || (isApiOpt && optTarget === 'labyrinth')) && (
              <Badge variant="light" color="grape" size="sm" title="Labyrinth context active">
                maze
              </Badge>
            )}
          </Group>
        </HeaderControls>
      </AppShell.Header>

      <AppShell.Navbar>
        {/* Drag-to-resize handle pinned to the rail's right edge. Double-click
            restores the default width. */}
        <div
          className="nav-resize-handle"
          onPointerDown={handleNavbarResizeStart}
          onDoubleClick={handleNavbarResizeReset}
          role="separator"
          aria-orientation="vertical"
          aria-label="Resize sidebar (double-click to reset)"
          title="Drag to resize · double-click to reset"
        />
        <ScrollArea type="hover" style={{ height: '100%' }}>
          <Stack gap="sm" p="sm">
            <Group gap="xs" wrap="nowrap" hiddenFrom="sm">
              <Title order={5} style={{ whiteSpace: 'nowrap' }}>
                MWI Combat Simulator
              </Title>
              <Badge variant="light" color="teal" size="sm">
                in-browser
              </Badge>
            </Group>
            {isTrial ? (
              <ChunkBoundary resetKey={simMode}>
              <Suspense fallback={Pending}>
              <GuildTrialPanel
                  characters={characters}
                  roster={roster}
                  selectedEntryId={selectedEntryId}
                  participantCount={participantCount}
                  items={gameData?.items}
                  party={party}
                  trialConfig={trialConfig}
                  onSelectEntry={(id) => { setSelectedEntryId(id); setSheetOpen(true); closeNav(); }}
                  onDuplicate={handleDuplicate}
                  onSetCount={handleSetCount}
                  onSaveAsNew={handleSaveAsNew}
                  onDelete={handleDeleteEntry}
                  onDeleteLoadout={handleDeleteLoadout}
                  onAddEntryFromRef={addEntriesForRef}
                  onAddBuildFromSlot={addBuildFromSlot}
                  onAddRowFromRef={addRowFromRef}
                  onAddBlankBuild={addBlankBuild}
                  onImportRoster={handleImportRoster}
                  onImportBuild={handleImportBuild}
                />
              </Suspense>
              </ChunkBoundary>
            ) : (
              <>
                <PartyRail
                  slots={PARTY_SLOTS}
                  labels={railLabels}
                  resolvedParty={resolvedParty}
                  selectedPlayers={selectedPlayers}
                  activeTab={activeTab}
                  sheetOpen={showSheet}
                  onSelect={handleSelectMember}
                  onToggle={handleToggleInRun}
                  showFoodWarning={simMode === 'zone'}
                />
                <ImportExport
                  resolvedParty={resolvedParty}
                  party={party}
                  characters={characters}
                  onImportPlayer={handleImportPlayer}
                  selectedPlayers={selectedPlayers}
                  activeTab={activeTab}
                  zone={zone}
                  // Coercing setter: an exported set may name a solo monster
                  // ("/actions/combat/fly"), which is no longer selectable.
                  setZone={handleZoneChange}
                  difficultyTier={difficultyTier}
                  setDifficultyTier={setDifficultyTier}
                  duration={duration}
                  setDuration={setDuration}
                  zoneWorkers={zoneWorkers}
                  dungeonRuns={dungeonRuns}
                  maxRunHours={maxRunHours}
                  onClearSaved={handleClearSaved}
                />

                <GlobalBuffsCard extraOptions={extraOptions} onExtraChange={setExtraOptions} />
                <Switch
                  label="All scrolls on all players"
                  description={sealsApply({ simMode, optTarget, mazeContext })
                    ? "Overrides each player's own seals while on"
                    : 'No effect in the labyrinth'}
                  size="xs"
                  checked={allSeals}
                  disabled={!sealsApply({ simMode, optTarget, mazeContext })}
                  onChange={(e) => setAllSeals(e.currentTarget.checked)}
                />
              </>
            )}
          </Stack>
        </ScrollArea>
      </AppShell.Navbar>

      <AppShell.Aside>
        <ScrollArea type="hover" style={{ height: '100%' }}>
          <Stack gap="sm" p="md">
            <Group justify="space-between" wrap="nowrap">
              <Title order={5} style={{ minWidth: 0 }}>
                {isTrial
                  ? (selectedCharacter?.name || 'Roster entry')
                  : `P${activeTab} · ${railLabels[activeTab]?.name ?? ''}`}
              </Title>
              <CloseButton onClick={() => setSheetOpen(false)} aria-label="Close editor" />
            </Group>
            {isTrial ? (
              <>
                {selectedTrialPlayer ? (
                  <>
                    <TextInput
                      label="Character name"
                      value={selectedCharacter?.name || ''}
                      onChange={(e) =>
                        handleRenameCharacter(selectedCharacter?.id, e.currentTarget.value)}
                      size="xs"
                    />
                    {/* Uncontrolled and committed on blur/Enter, unlike the
                        character name: a loadout's name is also its KEY in the
                        store, so renaming on every keystroke would rewrite the
                        key (and every roster row pointing at it) four times to
                        type "tank". `key` resets the field when the selection
                        moves. */}
                    <TextInput
                      key={selectedEntryId}
                      label="Loadout name"
                      defaultValue={selectedEntry?.loadoutName || ''}
                      onBlur={(e) => handleRenameLoadout(e.currentTarget.value)}
                      onKeyDown={(e) => { if (e.key === 'Enter') e.currentTarget.blur(); }}
                      size="xs"
                    />
                    <Text size="xs" c="dimmed">
                      Levels, houses, shrines and seals belong to the CHARACTER and
                      are shared by every seat and party slot wearing it; only gear,
                      abilities and consumables belong to this loadout.
                    </Text>
                    <PlayerConfig
                      gameData={gameData}
                      player={selectedTrialPlayer}
                      ownedTalismans={selectedCharacter?.ownedTalismans}
                      onPlayerChange={handleBuildChange}
                      playerId={roster.findIndex(e => e.id === selectedEntryId) + 1}
                      hideConsumables
                      hideSeals
                    />
                  </>
                ) : (
                  <Text size="sm" c="dimmed">
                    Select a roster entry to edit its character and loadout.
                  </Text>
                )}
              </>
            ) : (
              <>
                {/* The slot binder: pick a CHARACTER, then one of ITS loadouts.
                    Two slots may name the same character — that is the point:
                    they then share one set of levels, with no copy step. */}
                <Group gap={6} grow>
                  <Select
                    label={`P${activeTab} character`}
                    data={characterOptions}
                    value={party[activeTab]?.characterId ?? null}
                    onChange={(characterId) => {
                      if (!characterId) return bindSlot(activeTab, null);
                      const names = Object.keys(
                        characters.characters[characterId]?.loadouts || {}
                      );
                      bindSlot(activeTab, { characterId, loadoutName: names[0] || 'default' });
                    }}
                    placeholder={characterOptions.length ? 'Character…' : 'Import a character first'}
                    disabled={characterOptions.length === 0}
                    clearable
                    size="xs"
                    comboboxProps={{ withinPortal: false }}
                  />
                  <Select
                    label="Loadout"
                    data={activeLoadoutOptions}
                    value={party[activeTab]?.loadoutName ?? null}
                    onChange={(loadoutName) => {
                      const characterId = party[activeTab]?.characterId;
                      if (!characterId || !loadoutName) return;
                      bindSlot(activeTab, { characterId, loadoutName });
                    }}
                    placeholder="Loadout…"
                    disabled={activeLoadoutOptions.length === 0}
                    size="xs"
                    comboboxProps={{ withinPortal: false }}
                  />
                </Group>

                <CharacterImport
                  activeTab={activeTab}
                  onLoadCharacter={(character, defaultLoadoutName) =>
                    handleImportCharacter(activeTab, character, defaultLoadoutName)}
                />
                <LoadoutManager
                  characters={characters}
                  setCharacters={setCharacters}
                  slotRef={party[activeTab]}
                  slotId={activeTab}
                  setParty={setParty}
                  player={resolvedParty[activeTab]}
                  onDeleteLoadout={handleDeleteLoadout}
                  onDeleteCharacter={handleDeleteCharacter}
                  onRenameCharacter={handleRenameCharacter}
                  changes={activeChanges}
                  onTakeGame={(pieces) => takeGameVersion(activeCharacter, pieces)}
                />

                <Divider />

                {resolvedParty[activeTab] ? (
                  <PlayerConfig
                    gameData={gameData}
                    player={resolvedParty[activeTab]}
                    ownedTalismans={characters.characters?.[party[activeTab]?.characterId]?.ownedTalismans}
                    onPlayerChange={(updatedPlayer) =>
                      handleResolvedPlayerChange(activeTab, updatedPlayer)}
                    playerId={activeTab}
                  />
                ) : (
                  <Text size="sm" c="dimmed">
                    P{activeTab} is empty. Bind a character and loadout above, or
                    import one — levels, houses, shrines and seals then belong to
                    that character and are shared by every slot wearing it.
                  </Text>
                )}
              </>
            )}
          </Stack>
        </ScrollArea>
      </AppShell.Aside>

      <AppShell.Main>
        <Stack gap="md">
          {!isCosts && (
            <Paper withBorder radius="md" p="xs">
              <HeaderControls
                part="strip"
                simMode={simMode}
                optTarget={optTarget}
                zones={gameData?.zones}
                zone={zone}
                onZoneChange={handleZoneChange}
                difficultyTier={difficultyTier}
                onDifficultyChange={setDifficultyTier}
                monsters={gameData?.monsters}
                labConfig={labConfig}
                onLabConfigChange={setLabConfig}
                duration={duration}
                onDurationChange={setDuration}
                zoneWorkers={zoneWorkers}
                onZoneWorkersChange={setZoneWorkers}
                dungeonRunMode={dungeonRunMode}
                dungeonRuns={dungeonRuns}
                onDungeonRunsChange={setDungeonRuns}
                maxRunHours={maxRunHours}
                onMaxRunHoursChange={setMaxRunHours}
                onStart={handleStartSimulation}
                onStop={handleStop}
                onOpenAllZones={() => setAllZonesOpen(true)}
                onOpenFullRun={() => { setOptTarget('labyrinth'); setSimMode('labRun'); }}
                loading={activeLoading}
                {...runButtonProps}
                guildTrials={gameData?.guildTrials}
                trialConfig={trialConfig}
                onTrialConfigChange={setTrialConfig}
                rosterLength={rosterSize(roster)}
              />
            </Paper>
          )}

          {/* Mode settings: the optimisers' own knobs, directly under the Run
              they govern. They read the very build the user edits in the
              sheet, and re-preview on every change. */}
          {isApiOpt && (
            <Paper withBorder radius="md" p="sm">
              <UnstyledButton onClick={() => setModeSettingsOpen(o => !o)} w="100%" aria-expanded={modeSettingsOpen}>
                <Group justify="space-between">
                  <Text size="xs" fw={600} tt="uppercase" c="dimmed" style={{ letterSpacing: '0.08em' }}>Settings</Text>
                  <Text size="xs" c="dimmed">{modeSettingsOpen ? 'Hide ▴' : 'Show ▾'}</Text>
                </Group>
              </UnstyledButton>
              <Collapse expanded={modeSettingsOpen}>
                <div className="mode-settings">
                  <ChunkBoundary resetKey={simMode}>
                  <Suspense fallback={Pending}>
                  {tool.panel(consumableCostRows)}
                  </Suspense>
                  </ChunkBoundary>
                </div>
              </Collapse>
            </Paper>
          )}
          {bridgeMessage && (
            <Alert
              color={bridgeMessage.includes('failed') ? 'red' : 'teal'}
              variant="light"
              withCloseButton
              onClose={() => setBridgeMessage(null)}
            >
              {bridgeMessage}
            </Alert>
          )}
          {heldBack.length > 0 && (
            <Alert role="status" color="yellow" variant="light">
              <Text size="sm" mb={6}>Some saved characters are out of date, or were edited in csim. Update them here to match your latest game data.</Text>
              <Group gap={6}>
                {heldBack.map(({ character, changes }) => (
                  <Button key={character.id} size="compact-sm" variant="light" onClick={() => {
                    if (confirm(`Update ${character.name} in csim? This replaces: ${changes.map(pieceLabel).join(', ')}. Edits made in csim to these are lost.`)) takeGameVersion(character, changes);
                  }}>Update {character.name}</Button>
                ))}
              </Group>
            </Alert>
          )}

          {activeLoading && (
            <ProgressBar
              progress={activeProgress}
              status={
                sweeping
                  ? // Before isApiOpt: the zone finder runs from the Progress tool.
                    // Combinations finished, not percent alone: a sweep's bar
                    // moves slowly and the count is what tells you where it is.
                    // Reports the hours the RUN was started with, not the knob's
                    // current value, which the user may have edited since.
                    `${zoneFinder.running ? `Finding zones, ${zoneFinder.stage === 'verify' ? 'finalists' : 'quick pass'}` : 'Sweeping zones'}` +
                    ` — ${activeSweep.meta?.completed ?? 0}/${activeSweep.meta?.total ?? 0} done ` +
                    `(${activeSweep.meta?.hours ?? allZonesHours} h each) · ${activeProgress.toFixed(1)}%`
                  : isApiOpt
                    ? // The stage label carries the real information here — a
                      // percentage alone tells the user nothing about whether the
                      // run is screening cheaply or verifying at 72 simulated hours.
                      `${apiEngine.stage ? `${apiEngine.stage}: ` : ''}${apiEngine.label || 'Optimising…'} · ${activeProgress.toFixed(1)}%`
                    : simMode === 'guildTrial'
                      ? `Running ${trialConfig.iterations} trial iterations… ${activeProgress.toFixed(1)}%`
                      : dungeonRunMode
                        ? `Simulating ${dungeonRuns} dungeon runs (max ${maxRunHours} h each)… ${activeProgress.toFixed(1)}%`
                        : simMode === 'zone' && zoneWorkers > 1
                          ? `Simulating ${zoneWorkers} × ${duration} hours of combat… ${activeProgress.toFixed(1)}%`
                          : `Simulating ${duration} hours of combat… ${activeProgress.toFixed(1)}%`
              }
            />
          )}

          {activeError && (
            <Alert color="red" title={isApiOpt ? 'Optimiser error' : 'Simulation error'} variant="light">
              {activeError.message}
            </Alert>
          )}

          {/* Not gated on the sweep being the visible pane: a sweep that stalls
              while the user is reading the Lab tab would otherwise just stop,
              silently, with nothing anywhere to say why. The zone finder's likewise. */}
          {allZones.error && (
            <Alert color="red" title="Zone sweep error" variant="light">
              {allZones.error.message}
            </Alert>
          )}
          {zoneFinder.error && (
            <Alert color="red" title="Zone finder error" variant="light">
              {zoneFinder.error.message}
            </Alert>
          )}

          {simMode === 'guildTrial' && gameData && (
            <ChunkBoundary resetKey={simMode}>
            <Suspense fallback={Pending}>
              <TrialMonsterCards
                trial={selectedTrialDetail}
                monsters={gameData.monsters}
                abilities={gameData.abilities}
              />
            </Suspense>
            </ChunkBoundary>
          )}

          {resultsStale && (
            <Group>
              <Badge variant="light" color="yellow">
                {/* The engine whose results these are, not the sweep: a sweep
                    running in the background is not a new run of this mode. */}
                {(isApiOpt ? apiEngine.loading : simLoading)
                  ? 'Previous run, new run in progress'
                  : 'Previous run, the last run did not finish'}
              </Badge>
            </Group>
          )}

          <div className="results-pane" data-stale={resultsStale || undefined}>
          {/* Reset on a new result too, so a view that failed to render one
              result gets a fresh try with the next. */}
          <ChunkBoundary resetKey={[simMode, activeResults]}>
          <Suspense fallback={Pending}>
          {simMode === 'itemCosts' ? (
            <ItemCostsView
              playerDTOs={selectedPlayerDTOs}
              gameItems={gameData?.items}
              pricing={pricing}
              protectionPricing={equipOptConfig.protectionPricing}
              // The last zone run, for the Drop credit list: what it dropped,
              // for the member open in the P-tab.
              simResult={results}
              focusHrid={`player${activeTab}`}
            />
          ) : showAllZones ? (
            <AllZonesResults
              rows={allZones.rows}
              zones={gameData?.zones}
              pricing={pricing}
              meta={allZones.meta}
              running={allZones.running}
              onOpenPicker={() => setAllZonesOpen(true)}
              // Whose numbers the table shows. The sweep measures every member,
              // but a party is five characters and their experience is not one
              // pool — the table answers for the player whose config is open in
              // the left panel, and follows the P-tab without re-running.
              focusHrid={`player${activeTab}`}
            />
          ) : isApiOpt && activeResults ? (
            tool.results(activeResults, clearActiveResults)
          ) : activeResults && activeResults.__kind === 'guildTrial' ? (
            <GuildTrialResults result={activeResults} onClear={clearActiveResults} />
          ) : (
            <SimulationResults
              results={activeResults}
              monsters={gameData?.monsters}
              items={gameData?.items}
              abilities={gameData?.abilities}
              pricing={pricing}
              zones={gameData?.zones}
              playerNames={activeResults?.meta?.playerNames ?? playerNames}
              onClear={clearActiveResults}
              // Whose loot the Drops tab shows. Same convention as the All Zones
              // table: the party's members do not share a drop table — drop
              // rate and rare find are per-character stats — so the panel
              // answers for the player open in the P-tab, and follows it
              // immediately without a re-run.
              focusHrid={`player${activeTab}`}
            />
          )}
          </Suspense>
          </ChunkBoundary>
          </div>

          {!activeResults && !activeLoading && !showAllZones && simMode !== 'itemCosts' && (
            <Center mih={300}>
              <Text c="dimmed">
                {simMode === 'guildTrial'
                  ? 'Build a roster on the left, then press Run.'
                  : isApiOpt
                    ? tool.empty
                    : 'Set up your party on the left, then press Run — or All Zones to sweep every zone and tier at once.'}
              </Text>
            </Center>
          )}
        </Stack>
      </AppShell.Main>

      {/* Mounted on first open, so its chunk loads on first use rather than at
          startup, and kept mounted after so its close transition can play.
          A failed load shows in a modal of its own (the picker's place) with
          Retry, and reopening the picker retries too. */}
      {allZonesMounted && (
        <ChunkBoundary
          resetKey={allZonesOpen}
          renderError={(content) => (
            <Modal opened={allZonesOpen} onClose={() => setAllZonesOpen(false)} title="All Zones">
              {content}
            </Modal>
          )}
        >
        <Suspense fallback={null}>
          <AllZonesModal
            opened={allZonesOpen}
            onClose={() => setAllZonesOpen(false)}
            zones={gameData?.zones}
            selection={allZonesSelection}
            onSelectionChange={setAllZonesSelection}
            hours={allZonesHours}
            onHoursChange={setAllZonesHours}
            workers={allZonesWorkers}
            onWorkersChange={setAllZonesWorkers}
            onRun={handleRunAllZones}
            running={sweeping}
          />
        </Suspense>
        </ChunkBoundary>
      )}
      {/* Roboburble (src/assistant): reads this render's state, writes only through these setters. */}
      {ROBOBURBLE_ENABLED && (
        <ChunkBoundary>
        <Suspense fallback={null}>
        <Roboburble
          state={{ gameData, characters, party, activeTab, selectedPlayers, roster, selectedEntryId, simMode, optTarget,
            zone, difficultyTier, duration, labConfig, trialConfig, results: activeResults, loading: activeLoading,
            progress: activeProgress, error: activeError, runDisabled: !!tool?.runDisabled }}
          setters={{ characters: setCharacters, zone: handleZoneChange, difficultyTier: setDifficultyTier, duration: setDuration,
            labConfig: setLabConfig, trialConfig: setTrialConfig, simMode: setSimMode, optTarget: setOptTarget }}
          run={handleStartSimulation}
        />
        </Suspense>
        </ChunkBoundary>
      )}
    </AppShell>
  );
}

export default App;
