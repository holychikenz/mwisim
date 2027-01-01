# csim — MWI combat simulator

All of the game logic is Rust, in `rust/`: the engine, the optimisers, the
labyrinth, the costs. It runs as wasm in the page and natively on the command
line. JavaScript is the React page in `ui/`, plus the few files listed under
"JavaScript outside `ui/`". Game data is in `src/combatsimulator/data/`.
Everything builds through `./build.sh` (`./build.sh rust wasm` for the engine):

```bash
./build.sh            # install, generate, build the UI (ui/dist/)
./build.sh check      # what CI runs
cd ui && npm run dev  # http://localhost:5173

# one simulation on the command line, from this folder, after ./build.sh rust
node api/cli.js --zone /actions/combat/fly --level 80
```

## Layout

| Path | What is in it |
|---|---|
| `rust/src/` | The engine (`run`) and every rule around it as JSON calls (`api.rs`); native and wasm. `rust/crates/mwi-econ`: item values, enhancing, alchemy. `rust/crates/csim-tools`: the command line, the bench and the gates (`sim:check`, `lab:check`, `eval:check`, `twin:check`). `rust/crates/csim-gen`: the generated tables, and the refresh of game data and icons |
| `src/combatsimulator/data/` | The game's own data, and nothing else. SCLIRoster, cow-server and MWIX read it here |
| `ui/` | The page. Its web workers are in `ui/src/workers/`: `simWorker.js` runs one simulation, `multiWorker.js` and `allZonesWorker.js` spread many over a pool of it, `twinWasm.js` loads the engine into each |
| `api/` | The npm scripts that start the gates, the tests of the JavaScript that calls Rust, and the few files SCLIRoster imports (`api/lib/`) |
| `fixtures/` | What the gates and tests compare with. `fixtures/golden/README.md`: the answers of the JavaScript that Rust replaced |
| `shared/` | The JavaScript side of calling Rust (`wasm.js`, `twinEngine.js`), and two files that SCLIRoster imports. Each header says when it can go |

## JavaScript outside `ui/`

About 900 lines without the tests and the userscript, none of it game logic:

| Files | Why they are still JavaScript |
|---|---|
| `shared/wasm.js`, `shared/twinEngine.js` | They call the wasm from JavaScript |
| `shared/guildTrialRuns.js`, `shared/guildTrialStats.js`, `api/lib/`, `api/loader.js` | SCLIRoster uses these paths |
| `api/register-loader.js` | Lets Node run the tests of `ui/` and `api/` |
| `api/wasm-serve.mjs` | Runs the wasm in Node, so that the gates judge what the page runs |
| `api/cli.js` | Starts the Rust command line |
| `userscript/csim-import.user.js` | It is a browser userscript |

New game logic goes in Rust: `rust/src/api.rs` makes it callable from the page, and cow-server uses the crates directly.

## Labyrinth tools

Under the Lab target, on top of the single-room tools:

- **Full Run** (`rust/src/optimizer/tools/lab_run.rs`): the highest level every room, skilling included, still meets a target at
  (average clear time or clear chance), and how deep that carries a run on its torches and shrouds, rushing for the exit up
  to a set floor, with the chests it finds.
- **Lab Builds** (`rust/src/optimizer/tools/lab_build.rs`): the best build per monster from owned gear and abilities, one or two per
  monster with a swap floor: below it the fastest on average over the rooms a run clears, from it on the deepest.

Room loadouts, crates and lab-shop levels come from the game through `userscript/csim-import.user.js` 0.5.0 or later; talismans need 0.6.0.
In Full Run, a skill's name opens its gear, which can be changed for the lab only, and the community buff levels can be set.
The maze, its loot and the skilling odds are the Rust module `rust/src/labyrinth.rs` (`csim_twin::labyrinth`, public, so
cow-server can call it too); the searches are `rust/src/optimizer/lab.rs`.

## Refreshing game data

`src/combatsimulator/data/*.json` is the game's own catalogue, one file per
top-level key of the `init_client_data` message. MWIX captures that message in
a live game tab and the webapp writes it to `cowstuff/milkyway_client_info.json`;
this repo is refreshed from that file and from nothing else:

```bash
csim-gen() { cargo run --release --locked -q --manifest-path rust/Cargo.toml -p csim-gen -- "$@"; }
csim-gen refresh-data --check   # what would change
csim-gen refresh-data           # write
csim-gen refresh-icons          # the game's icons, from its live site
./build.sh gen                  # generated tables follow the data
./build.sh check                # then read any red case
```

The last two steps are not optional (and `check` fails when a new entity has no icon). The generated tables are a pure function
of this data, and the eval baseline in `fixtures/eval/` was recorded against
the old numbers, so a game patch lands as a failing check. That failure is the
point: read it, decide whether it is the game or a bug, and only then
`npm run eval:record` in `api/`.

Pass a path to refresh from a dump elsewhere. Nothing is auto-discovered, which
is what keeps test-server data out of the bundle.

The Dragon/Constellation patch mechanics and their open `[U]` assumptions are in `PATCH-DRAGON-CONSTELLATION.md`.

See `ui/README.md` and `MWIX-RELATIONSHIP.md` for more.
