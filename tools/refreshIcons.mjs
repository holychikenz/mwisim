// =============================================================================
// refreshIcons — import the game's icons into ui/public/icons/<family>/<slug>.svg.
//
//   node tools/refreshIcons.mjs
//
// The game draws every icon from hash-named SVG sprites (one `<symbol id=slug>`
// each) listed in its main JS chunk. Each symbol is self-contained, so it is
// written out as a standalone file and the UI downloads only the icons it shows
// (cow-server's item_icons.rs slices the same way). Run after a game patch.
// Everything is downloaded and checked before the old icons are replaced.
// =============================================================================
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const GAME = 'https://www.milkywayidle.com';
const OUT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../ui/public/icons');
// Avatars, chat icons, logos and shop upgrades have no counterpart in the simulator.
const FAMILIES = ['items', 'abilities', 'combat_monsters', 'actions', 'skills', 'misc', 'buffs', 'achievements'];

/** Sprite text -> Map(slug -> standalone SVG). Throws on a symbol that would not render alone. */
export function sliceSprite(sprite) {
  const icons = new Map();
  for (const [, attrs, body] of sprite.matchAll(/<symbol\b([^>]*)>([\s\S]*?)<\/symbol>/g)) {
    const id = attrs.match(/\sid="([^"]+)"/)?.[1];
    // The slug becomes a file name, so nothing but the game's own slug alphabet is accepted.
    if (!/^[a-z0-9_]+$/.test(id ?? '')) throw new Error(`unexpected symbol id: ${id}`);
    const own = new Set([...body.matchAll(/\sid="([^"]+)"/g)].map((m) => m[1]));
    for (const [, url, href] of body.matchAll(/url\(#([^)]+)\)|href="#([^"]+)"/g)) {
      if (!own.has(url ?? href)) throw new Error(`${id} references #${url ?? href}, which is outside its symbol`);
    }
    const kept = attrs.replace(/\s(id|xmlns)="[^"]*"/g, '');
    icons.set(id, `<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"${kept}>${body}</svg>`);
  }
  if (icons.size === 0 || icons.size !== sprite.split('<symbol').length - 1) {
    throw new Error(`sliced ${icons.size} symbols; the sprite's format has changed`);
  }
  return icons;
}

async function get(url) {
  const res = await fetch(url);
  if (!res.ok) throw new Error(`${url}: HTTP ${res.status}`);
  return res.text();
}

async function main() {
  const chunk = (await get(GAME)).match(/\/static\/js\/main\.[a-z0-9]+\.chunk\.js/)?.[0];
  if (!chunk) throw new Error('no main JS chunk on the game page');
  const js = await get(GAME + chunk);
  const sliced = await Promise.all(FAMILIES.map(async (family) => {
    const file = js.match(new RegExp(`static/media/${family}_sprite\\.[a-z0-9]+\\.svg`))?.[0];
    if (!file) throw new Error(`no ${family} sprite in ${chunk}`);
    return [family, sliceSprite(await get(`${GAME}/${file}`))];
  }));

  fs.rmSync(OUT, { recursive: true, force: true });
  for (const [family, icons] of sliced) {
    fs.mkdirSync(path.join(OUT, family), { recursive: true });
    for (const [slug, svg] of icons) fs.writeFileSync(path.join(OUT, family, `${slug}.svg`), svg);
    console.log(`${family}: ${icons.size}`);
  }
}

if (process.argv[1] === fileURLToPath(import.meta.url)) await main();
