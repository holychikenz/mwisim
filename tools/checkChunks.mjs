// Fails on a built chunk that waits, by top-level `await import()`, for a chunk that needs it back: such a worker hangs with no error.
// `npm run build` in ui/ runs it on ui/dist: node tools/checkChunks.mjs [assets folder]
import { readdirSync, readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const dir = process.argv[2] ?? fileURLToPath(new URL('../ui/dist/assets', import.meta.url));
const names = readdirSync(dir).filter((name) => name.endsWith('.js'));
const targets = (text, pattern) => [...text.matchAll(pattern)].map((match) => match[1]);
const chunks = new Map(names.map((name) => {
  const text = readFileSync(`${dir}/${name}`, 'utf8');
  const awaited = targets(text, /await import\(["'`]\.\/([^"'`]+\.js)["'`]\)/g);
  return [name, { awaited, needs: [...awaited, ...targets(text, /(?:from|import)\s*["']\.\/([^"']+\.js)["']/g)] }];
}));

const reaches = (from, to, seen = new Set()) => {
  if (from === to) return true;
  if (seen.has(from)) return false;
  seen.add(from);
  return (chunks.get(from)?.needs ?? []).some((next) => reaches(next, to, seen));
};

const bad = [...chunks].flatMap(([name, { awaited }]) => awaited.filter((next) => reaches(next, name)).map((next) => `${name} waits for ${next}, which needs it back`));
if (!names.length) bad.push(`no chunks in ${dir}`);
if (bad.length) {
  console.error(bad.join('\n'));
  process.exit(1);
}
console.log(`${names.length} chunks, none waits for itself`);
