#!/usr/bin/env node
// =============================================================================
// Records fixtures/golden from the JavaScript that is being ported to Rust.
//
//   node --import ./api/register-loader.js tools/golden/record.mjs [--js-root=DIR] [--only=name] [--out=DIR]
//
// The JS under test, its game data and its wasm engine come from --js-root. A golden is
// written once: an existing file is refused, and there is no way to force it.
// =============================================================================

import { existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

import pure from './cases.mjs';
import { encode } from './encode.mjs';
import tools from './tools.mjs';

const REPO = resolve(dirname(fileURLToPath(import.meta.url)), '..', '..');
const flag = (name, fallback) => process.argv.find((a) => a.startsWith(`--${name}=`))?.slice(name.length + 3) ?? fallback;
const root = resolve(flag('js-root', REPO));
const out = resolve(flag('out', join(REPO, 'fixtures', 'golden')));
const only = flag('only');
process.env.CSIM_ENGINE = 'wasm'; // V8's own Math, on every machine

/** One line per call: `{fn, args, value}` or `{fn, args, error, errorKind, status?, extra?}`. */
function recorder() {
  const lines = [];
  return {
    lines,
    async put(fn, args, run) {
      const line = { fn, args: encode(args) }; // before the run: some functions change their arguments
      try {
        line.value = encode(await run());
      } catch (e) {
        const kind = [TypeError, RangeError].find((K) => e instanceof K)?.name ?? 'Error';
        Object.assign(line, { error: e.message, errorKind: kind }, e.status !== undefined && { status: e.status, extra: encode(e.extra) });
      }
      lines.push(JSON.stringify(line));
    },
  };
}

/** No real character: an address, an id, or a name out of the captured fixtures/lab files. */
const labFiles = readdirSync(join(REPO, 'fixtures', 'lab')).filter((f) => f.endsWith('.json'));
const captured = labFiles.flatMap((f) => [f.split('.')[1], JSON.parse(readFileSync(join(REPO, 'fixtures', 'lab', f), 'utf8')).player?.name]);
const PERSONAL = [/[\w.+-]+@[\w-]+\.\w/, /character_?id/i, ...captured.filter((n) => n?.length > 2).map((n) => new RegExp(n.replace(/\W/g, '\\$&'), 'i'))];

const js = (path) => import(pathToFileURL(join(root, path)).href);
await (await js('api/lib/twin/index.mjs')).selectTwinFromEnv();
const data = (name) => JSON.parse(readFileSync(join(root, 'src', 'combatsimulator', 'data', `${name}.json`), 'utf8'));
const { mulberry32 } = await js('api/lib/triggerSearch/rng.js');
const { BUILDS, toCsimPlayer, buildPlayer } = await js('api/bench/builds.mjs').catch(() => js('api/tests/builds.mjs'));
const [items, abilityData] = [data('itemDetailMap'), data('abilityDetailMap')];
const player = buildPlayer ?? ((build, level, index = 1) => toCsimPlayer(BUILDS[build], { level, index, items, abilityData }));

const files = { ...pure, ...tools };
const names = Object.keys(files).filter((name) => !only || name === only);
if (!names.length) throw new Error(`no golden called ${only}`);
const taken = names.filter((name) => existsSync(join(out, name)));
if (taken.length) {
  console.error(`golden: already recorded, never overwritten: ${taken.join(', ')}`);
  process.exit(1);
}
mkdirSync(out, { recursive: true });
for (const name of names) {
  const { lines, put } = recorder();
  const whole = await files[name]({ js, data, put, player, BUILDS, encode, root, random: mulberry32(20261231) });
  const text = whole === undefined ? `${lines.join('\n')}\n` : `${JSON.stringify(encode(whole))}\n`;
  const leak = PERSONAL.find((p) => p.test(text));
  if (leak) throw new Error(`${name}: personal data (${leak})`);
  writeFileSync(join(out, name), text, { flag: 'wx' });
  console.log(`${name}: ${lines.length || (whole.runs ?? Object.keys(whole)).length} cases, ${text.length} B`);
}
process.exit(0);
