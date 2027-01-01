# UI design: Moss & Stone

Decisions for the React UI redesign (agreed 2026-10-09). Theme tokens live in
`src/theme.js`; this file records the rules the layout follows.

## Theme
- Palette **Moss & Stone**: moss accent, stone grounds, raked-sand data marks.
  Semantic names keep their meaning (red bad, yellow/orange warn, teal good).
- Scheme follows the OS by default; Auto / Light / Dark switch in the settings cog.
- Type: the system UI font throughout (headings by weight, not a second
  family), tabular digits. Web fonts were tried and rejected: they rendered
  poorly at the sidebar's 12–13 px. No kanji or other decorative glyphs.

## Structure (L2)
- **Header** (two rows, 96 px): brand, the target (Zone · Lab · Trial), then
  Costs (a ledger icon, inline SVG since there is no icon package; a toggle:
  pressed again it returns to where you were), the settings cog and, at the far
  right, the main-character chip. Under them, the tools for that target: Simulate | Triggers ·
  Gear. A tool that cannot fight the target is disabled (Trial offers Simulate
  only); adding one is one entry in `TOOLS` (`src/utils/optimizerTarget.js`).
  Neither row is remembered: a reload opens Zone · Simulate.
- **Main character**: the header chip shows initials, name and CL (avatar
  only below `sm`); its menu switches main among the stored characters. With
  none stored it is a muted "Import character" that opens P1's sheet. Main is
  remembered by store id and game characterId (`csim_ui_main_character`), so a
  rename plus re-import keeps it; a choice whose character is gone falls back
  to the only character, else none, and is not written back. With auto-import
  on and none chosen, the only character is saved as main once a game snapshot
  shows it is the user's own. It seeds P1 when
  no session is stored (the slot Triggers, Gear and Costs read). Iron time
  follows it: fetched once per session, never over its own cached times, and
  quietly.
- **Rail** (left, narrow): one card per party member — character, loadout,
  combat level, warnings, in/out of the sim. Trial mode shows the roster as
  the same `.member-card`s: name, CL, loadout · weapon · best skill, the
  own-shrines line, and ×N with the row actions (+1, save as new, delete). The roster tools (add
  build, existing loadout, duplicate ×N) sit above the cards and roster
  import/export below. Roster entries carry no sign-up role yet, so no role
  chip is shown. Global buffs sit in a card at the rail's foot.
- **Editor sheet**: clicking a card opens it. Tabs: Levels · Gear · Abilities ·
  Buffs · Food. Pinned beside the results at ≥1440 px, overlays below that.
  Open/closed is remembered on wide screens only; below 1440 px the sheet
  always starts closed, and opening the rail from the burger closes it.
- **Run strip**: top of the main pane — zone/tier/hours (or the mode's
  equivalents), All Zones, Run. Mode settings (optimiser slots, fidelity,
  thresholds, trial options) live in a collapsible panel directly under it.
  The optimiser panels use the main pane's width: two columns from Mantine
  `lg` (what to search on the left; costs, workload and fidelity on the
  right), one column below.
- **One Run**: the run strip's Run (and Stop) is the only one, in every mode.
  The optimisers' panels hold settings only; in Triggers the strip's button
  reads "Optimise N thresholds", in Gear "Run equipment scan", and each is
  disabled until there is something to run.
- **Narrow screens** (below Mantine `sm`, 768 px): the rail is hidden and a
  burger in the header opens it as an overlay; picking a member closes it and
  opens the sheet. The brand moves from the header to the top of the rail, so
  the target and tools keep the header. In row 1 the burger and the right-hand
  group (Costs, cog, chip — avatar only) stay put and only the target scrolls
  sideways; the tools row scrolls too.
- **Roboburble** (`src/assistant/`): a 56 px round launcher at the bottom right
  of the main pane. It sits beside the pinned sheet (`--app-shell-aside-offset`)
  and never in the header, which is full. It opens a non-modal panel above
  itself; Escape closes it and returns focus to the launcher. Tools write
  through App's own setters, and every edit gets an Undo chip. Hidden for now:
  it renders only when the build sets `VITE_ROBOBURBLE=true` (`src/assistant/enabled.js`).

## Gear (G2)
Paper doll: slots as a 3-column grid of tiles (slot, item, +N). Clicking a tile
opens one searchable picker with the enhancement level; owned items first.
This is text mode; image mode replaces it (below).

## Images or text
The settings cog switches between **Images** (the default) and **Text**.
- Images: the sheet's Gear, Abilities and Food tabs become one **Loadout** tab
  laid out as the game's loadout screen: equipment, then abilities, then food on
  one row and drinks on the next. A tile opens its editor under its section; the
  cog below a tile opens it with the triggers unfolded. Names elsewhere (result
  tables, pickers, levels, house rooms) get their icon beside them, never instead.
- Text: no icons at all, and the separate tabs.
- Icons are standalone SVGs in `public/icons/`, written by `csim-gen refresh-icons` (README, "Refreshing game data");
  `src/utils/icons.js` maps an hrid to its file and `EntityIcon` draws it.

## Results
- **Summary (S2)**: three grouped cards — Run (zone name, difficulty, time
  simulated), Pace (enc/h, effective enc/h, encounters), Outcome (XP/h raw and
  effective, deaths/h). Every value keeps its own slot.
- **Never show a slot for a figure the run does not have** (no "Profit —").
- **Experience (X1)**: character names, zero cells kept but faded, per-player
  share bar.
- Result tabs stay plain.
- **Tables**: every result table sits in a `Section` paper (title left,
  caption or total right). Numbers are right-aligned tabular digits (`NumTd`);
  zeros and unpriced cells stay but fade (`.num-faded`, "—"). Engine ids are
  shown as names via `nameOf` (party member, monster, item, ability; else a
  tidied last segment), never as hrids. Shares are `sand` bars (`ShareBar`).
  Side-by-side sections (kills | deaths, the four restore/usage tables) wrap
  to one column on narrow screens. A capped table says so ("Top 30 of N").
  Shared parts live in `src/components/ResultParts.jsx` (`StatGroup`,
  `StatCard`, `Section`, `NumTd`, `ShareBar`).

## Persistence
- UI **choices** (open tab, panel open/closed, sort order, view toggles) are
  remembered across re-runs and reloads through one helper,
  `usePersistentState(key, default, validate)` in `src/hooks/usePersistentState.js`.
  Keys start with `csim_ui_`; every stored value is validated against what is
  allowed, and storage failures fall back to the default silently.
- Never data or session state: those have their own stores.
- A remembered choice the current view does not offer (Lab Stats after a zone
  run) falls back for that view only and is **not** written back, so it
  returns when it applies again.
- Re-running keeps the previous results mounted (no reset of tabs or scroll),
  dimmed and badged "Previous run" until the new results arrive; a failed or
  stopped run leaves them badged "the last run did not finish". Stop never
  clears results. This holds only for results of the same kind as the new run
  (zone, labyrinth, guild trial, each optimiser): a run of another kind clears
  them at start, so a trial never shows a zone run as its previous run. The
  shared slot is `useRunResults` (`src/hooks/useRunResults.js`). The results
  header's **Clear** (beside Download JSON, shown only while nothing runs)
  empties the pane for the current mode. Anything a results view
  derives and holds itself (e.g. Gear's return-on-investment costs) is tied to
  the run it came from and never shown against another.
- Key registry: `csim_ui_result_tab`, `csim_ui_sheet_tab`, `csim_ui_sheet_open`
  (wide screens only),
  `csim_ui_mode_settings_open`, `csim_ui_global_buffs_open`,
  `csim_ui_drops_credit_mode`, `csim_ui_trial_monsters_collapsed`,
  `csim_ui_trigopt_stages_open`, `csim_ui_equipopt_fidelity_open`,
  `csim_ui_allzones_sort`, `csim_ui_images`, `csim_ui_main_character`, `csim_ui_assistant`,
  `csim_ui_lab_plan` (community buff levels included, one set for all characters), `csim_ui_lab_rooms` (per character: the loadout picked for each labyrinth room),
  `csim_ui_lab_gear` (per character and skill: gear changed for skilling rooms, over the game's loadout; never in
  `csim_characters`, so no combat menu sees it), `csim_ui_auto_import`, `csim_ui_imported_ids` (game ids that have
  had a record here: one deleted since is not auto-imported again).
  API keys are data, not choices: `csim_assistant_key_anthropic` /
  `csim_assistant_key_openai`, written only by the assistant's settings and
  removed by Forget key.

## Performance
- **Mode views load lazily.** The trial panel, trial results and monster
  cards, both optimisers' panels and results, All Zones (picker and table)
  and Costs are `React.lazy` chunks, fetched the first time their mode is
  opened. The All Zones picker mounts on first open and stays mounted (so
  its close transition plays). Zone/Lab results, Drops, the rail and the
  editor sheet stay in the entry chunk.
- One `Suspense` wraps the results pane (plus one each for the trial rail,
  the mode-settings panel and the trial monster cards). Each sits inside a
  `ChunkBoundary` (`src/components/ChunkBoundary.jsx`): a chunk that fails to
  load shows "This view failed to load" with Retry and Reload instead of
  blanking the app. `React.lazy` caches a failed import, so the lazies go
  through `retryableLazy` (`src/utils/retryableLazy.js`), which swaps in a
  fresh lazy after a failure: Retry, switching mode, or (results pane) a new
  result calls `import()` again. A chunk gone after a rebuild still needs
  Reload. A results view that throws while rendering shows "This view failed
  to render" with Retry. The All Zones picker's boundary shows its error in a
  modal and retries when the picker is reopened. Lazy element types are
  module-level constants, so a re-run never remounts a view: once its chunk is
  loaded, a re-run shows the dimmed previous results, not a loader.
- **Vendor and game data are separate chunks** (`react`, `mantine`,
  `gamedata`, via `manualChunks` in `vite.config.js`), cached independently of
  app code. The game data is still needed at start (`useGameData`), so this
  shrinks the entry chunk and helps caching; it does not reduce what a first
  visit downloads.
- The simulation workers are bundled on their own and are untouched by this
  splitting.
- The assistant panel, its WebLLM worker (~6 MB) and its Whisper worker (plus
  the 27 MB ORT wasm, fetched only when Whisper is used) are lazy; the
  launcher is the only eager part.

## Rule of thumb
No information is dropped: it may move, group or fade, never vanish.
