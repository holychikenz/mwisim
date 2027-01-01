#!/usr/bin/env bash
# =============================================================================
# build.sh — every build in this repository, in one place.
#
# Two build products live here and each has its own toolchain:
#   1. cargo (rust/crates/csim-gen) -> rust/src/generated.rs  (code generation)
#   2. vite (ui/)     -> ui/dist/                            (React UI)
#      `ui` first rebuilds the wasm twin (rust/pkg/) when wasm-pack is on PATH,
#      and fails if that build fails; without wasm-pack it warns and bundles rust/pkg as is,
#      or fails if there is none: the page cannot start without its engine.
# plus api/, which has no build step: tests, and the npm scripts of the gates (rust/crates/csim-tools).
#
# NOTE ON api/: the api npm scripts run with api/ as the working directory,
# where package.json and their relative paths live. The loader registers
# against its own URL, so a plain `node --import ./api/register-loader.js …`
# works from anywhere.
#
# Usage:  ./build.sh [target ...]
#   (no target)  same as: install gen ui
#   install      npm ci/install in ui/ and api/
#   gen          regenerate rust/src/generated.rs (SKIPs without cargo: only the Rust build reads it)
#   ui           vite build      -> ui/dist/ (rebuilds rust/pkg first when wasm-pack is on PATH, else warns, or fails with no rust/pkg)
#   lint         eslint in ui/
#   test         api and ui tests
#   check        the Rust tests (generated.rs is current among them) + api and ui tests + sim:check + eval:check + twin-quick
#                (what CI runs); without cargo only the api and ui tests run, on rust/pkg as it is
#   all          everything above
#   rust         cargo test + build of everything in rust/: the twin, csim-tools (the command line and gates), csim-gen, mwi-econ; needs a Rust toolchain
#   wasm         wasm-pack build of the twin -> rust/pkg/ (CSIM_ENGINE=wasm, and the UI's engine)
#   wasm-engine  the same with only the exports MWIX calls, load_data and run -> rust/pkg-engine/ (under half the size)
#   twin         twin:check — the Rust twin against the frozen goldens (fixtures/twin/), bit for bit
#                (native, plus wasm when rust/pkg/ is built)
#   twin-quick   the fast twin subset in `check`: selftest + check --seeds=2;
#                rebuilds native, and wasm when wasm-pack is on PATH (else native only);
#                SKIPs (and passes) without cargo or a built csim-native
#   clean        remove ui/dist/
# rust, wasm, wasm-engine and twin are deliberately NOT in the default or in `all`: with a rust/pkg/ built elsewhere,
# a machine without Rust keeps building (`ui` only rebuilds wasm when wasm-pack is present).
# =============================================================================
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$ROOT"

wasm_done=  # script-private: set once rust/pkg is rebuilt in this run, never read from the environment

say() { printf '\n\033[1;34m==>\033[0m %s\n' "$*"; }

# npm ci when a lockfile is present and honoured, npm install otherwise.
install_deps() {
  local dir="$1"
  say "install: ${dir}"
  if [ -f "${dir}/package-lock.json" ]; then
    (cd "$dir" && npm ci)
  else
    (cd "$dir" && npm install)
  fi
}

t_install() { install_deps ui; install_deps api; }

t_gen() {
  if ! command -v cargo >/dev/null; then say "SKIP gen: no cargo, and only the Rust build reads rust/src/generated.rs"; return 0; fi
  say "generate: rust/src/generated.rs"
  # csim-gen alone: the rest of rust/ does not compile without the file it writes.
  cargo run --release --locked -q --manifest-path rust/Cargo.toml -p csim-gen -- gen
}

t_ui() {
  # Never bundle a stale rust/pkg (the glue's exports must match the JS that calls them), nor a page without its engine: it cannot start.
  if command -v wasm-pack >/dev/null; then
    say "wasm-pack (rust/ -> rust/pkg/)"
    # Explicit `if !`: set -e does not fire inside a function called from a condition.
    if ! wasm_fresh; then echo "ui: wasm build FAILED" >&2; return 1; fi
  elif [ -f rust/pkg/csim_twin.js ] && [ -f rust/pkg/csim_twin_bg.wasm ]; then
    say "WARN: wasm-pack not on PATH; ui/dist bundles rust/pkg as it is, which may be stale"
  else
    echo "ui: no engine: rust/pkg is not built and wasm-pack is not on PATH. Install Rust and wasm-pack (cargo install wasm-pack), then run ./build.sh wasm ui" >&2; return 1
  fi
  say "vite -> ui/dist/"; (cd ui && npm run build)
}
t_lint() { say "eslint (ui)";          (cd ui && npm run lint); }
t_test() { say "api and ui tests";     (cd api && npm test) && (cd ui && npm test); }

t_check() {
  # The twin is the only engine now, so never test a stale build: rebuild native, and wasm when
  # wasm-pack can, before any test (each a no-op when fresh; wasm at most once per run).
  if command -v cargo >/dev/null; then
    say "the generated tables are current"; (cd rust && cargo test --release --locked --quiet -p csim-gen)
    say "the Rust tests"; (cd rust && cargo test --release --locked --workspace --quiet)
    say "rebuild the twin"; (cd rust && cargo build --release --locked --workspace --quiet)
    if command -v wasm-pack >/dev/null && ! wasm_fresh; then echo "check: wasm build FAILED" >&2; return 1; fi
  fi
  t_test
  if ! command -v cargo >/dev/null; then say "SKIP the Rust tests, sim:check, eval:check and twin-quick: no cargo"; return 0; fi
  say "api sim:check";  (cd api && npm run sim:check)
  say "api eval:check"; (cd api && npm run eval:check)
  t_twin_quick
}

# csim-twin depends on mwi-econ (wasm item_values), so mwi-econ's serde_json preserve_order is always
# on in the twin; measured harmless (twin:check 278/278, identical hashes, native and wasm).
# Tests first: they overwrite the library with one that unwinds, so a build before them would be repeated by whatever runs next.
t_rust() { say "cargo (rust/)"; (cd rust && cargo test --release --locked --workspace && cargo build --release --locked --workspace); }
wasm_build() { (cd rust && wasm-pack "$@" build --release --target web --out-dir pkg --out-name csim_twin -- --locked); }
# One quiet wasm rebuild per run: `all`/`ui check` would otherwise pay wasm-bindgen + wasm-opt twice.
wasm_fresh() { [ -n "$wasm_done" ] || { wasm_build --quiet && wasm_done=1; }; }
t_wasm() { say "wasm-pack (rust/ -> rust/pkg/)"; wasm_build && wasm_done=1; }
t_wasm_engine() { say "wasm-pack (rust/ -> rust/pkg-engine/)"; (cd rust && wasm-pack build --release --target web --out-dir pkg-engine --out-name csim_twin -- --locked --no-default-features); }
t_twin() {
  local engines; engines="$(twin_engines)"
  say "api twin:check (${engines})"
  # `|| exit 1`: a loop's status is its last iteration's, so a native failure would hide behind a passing wasm.
  (cd api && for e in ${engines//,/ }; do npm run twin:check -- selftest --engine="$e" || exit 1; done && npm run twin:check -- check --engines="$engines")
}

# The engines twin-quick and twin run: native, plus wasm when rust/pkg/ is built.
twin_engines() { if [ -f rust/pkg/csim_twin_bg.wasm ]; then echo native,wasm; else echo native; fi; }

t_twin_quick() {
  if ! command -v cargo >/dev/null || [ ! -x rust/target/release/csim-native ]; then
    say "SKIP twin-quick: no cargo or no rust/target/release/csim-native (run ./build.sh rust)"
    return 0
  fi
  # Never test a stale build: rebuild native (a no-op when fresh), and wasm when wasm-pack can.
  (cd rust && cargo build --release --locked --workspace --quiet)
  local engines=native
  if command -v wasm-pack >/dev/null; then
    # Explicit: on the left of && a failed build would skip set -e and leave a stale rust/pkg checked by `twin`.
    if ! wasm_fresh; then echo "twin-quick: wasm build FAILED" >&2; return 1; fi
    engines=native,wasm
  else
    echo "twin-quick: wasm skipped (wasm-pack not on PATH); checking native only"
  fi
  say "twin-quick (${engines})"
  (cd api && for e in ${engines//,/ }; do npm run --silent twin:check -- selftest --engine="$e" || exit 1; done \
    && npm run --silent twin:check -- check --engines="$engines" --seeds=2 | grep -v '^  MATCH ')
}

t_clean() { say "clean"; rm -rf ui/dist; }

t_all() { t_install; t_gen; t_ui; t_lint; t_check; }

targets=("$@")
[ ${#targets[@]} -eq 0 ] && targets=(install gen ui)

for t in "${targets[@]}"; do
  case "$t" in
    install|gen|ui|lint|test|check|rust|wasm|twin|clean|all) "t_${t}" ;;
    twin-quick) t_twin_quick ;;
    wasm-engine) t_wasm_engine ;;
    *) echo "unknown target: $t" >&2; sed -n '/^# Usage:/,/^# ===/p' "$0" >&2; exit 2 ;;
  esac
done

say "done: ${targets[*]}"
