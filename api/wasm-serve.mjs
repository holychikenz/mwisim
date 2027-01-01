// The wasm engine for the gates in rust/crates/csim-tools (src/engine.rs): the line protocol of `csim-native serve`, "<id> <json>" each
// way, over rust/pkg in Node, so that they judge what the page and the userscript run.
// One line kind more: {"expect":{seed,draws,pow,numbers}} is answered with what V8 itself makes of a {"selftest":...}, without the wasm.

import { readFileSync } from 'node:fs';
import { createInterface } from 'node:readline';

import { mulberry32 } from './lib/triggerSearch/rng.js';
import { TWIN_DATA_NAMES } from '../shared/twinEngine.js';

const read = (path) => readFileSync(new URL(`../${path}`, import.meta.url));

let twin = null;
let loads = 0;
async function load() {
  // The glue keeps one instance per module URL, and a trap leaves that one unsound: each load needs its own.
  const fresh = await import(`../rust/pkg/csim_twin.js?instance=${++loads}`);
  fresh.initSync({ module: read('rust/pkg/csim_twin_bg.wasm') });
  fresh.load_data(`{${TWIN_DATA_NAMES.map((name) => `"${name}":${read(`src/combatsimulator/data/${name}.json`)}`).join()}}`);
  return fresh;
}

const minusZero = (_key, v) => (Object.is(v, -0) ? '@-0' : v); // JSON has none
function expect({ seed, draws, pow, numbers }) {
  const random = mulberry32(seed);
  return JSON.stringify({ ok: true, rng: Array.from({ length: draws }, () => random()), pow: pow.map((x) => Math.pow(x, 1.4)), numbers: numbers.map((text) => JSON.parse(text)) }, minusZero);
}

async function answer(line) {
  const [, kind, inner] = /^\{"(call|selftest|expect)":(.*)\}$/s.exec(line) ?? [];
  if (kind === 'expect') return expect(JSON.parse(inner));
  twin ??= await load();
  try {
    return kind ? twin[kind](inner) : twin.run(line, null);
  } catch (e) {
    twin = null; // a trap
    console.error(e);
    return JSON.stringify({ ok: false, error: e.message });
  }
}

for await (const line of createInterface({ input: process.stdin })) {
  const at = line.indexOf(' ');
  process.stdout.write(`${line.slice(0, at)} ${await answer(line.slice(at + 1))}\n`);
}
