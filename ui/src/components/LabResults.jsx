import { Alert, Button, Collapse, Group, Modal, Paper, SimpleGrid, Stack, Table, Text, Title, UnstyledButton } from '@mantine/core';
import { useState } from 'react';
import { EntityIcon } from './EntityIcon';
import { ClearResultsButton, NumTd, StatCard } from './ResultParts';
import { runDrops } from '../utils/labPlan';
import { compact } from '../utils/candidateOptimizer';
import { floorCleared, LAB_SKILLS } from '../../../shared/labyrinth.js';
import openableLootDropMap from '../../../src/combatsimulator/data/openableLootDropMap.json';

// =============================================================================
// LabResults — what the labyrinth tools found (api/lib/tools/labRun.js,
// labBuild.js): LabRunResults lists every room's limit and every floor's odds;
// LabBuildResults shows each build beside what it replaces, with Save.
// =============================================================================

const titled = (hrid) => (hrid || '').split('/').pop().split('_').map((w) => (w ? w[0].toUpperCase() + w.slice(1) : w)).join(' ');
const pct = (x) => `${(x * 100).toFixed(x > 0 && x < 0.1 ? 1 : 0)}%`;
const seconds = (s) => (Number.isFinite(s) ? `${s.toFixed(0)} s` : 'never');
const averageTime = (s) => (Number.isFinite(s) ? `${s.toFixed(1)} s` : 'never');
const targetText = (t) => (t.mode === 'clear' ? `at least ${t.value}% of attempts cleared` : `at most ${t.value} s per clear on average`);

const LODESTONES = ['pathbreaker', 'pathfinder', 'pathseeker'].map((n) => `/items/${n}_lodestone`);
const SKILLING_SCROLLS = ['gathering', 'gourmet', 'processing', 'efficiency', 'action_speed'].map((n) => `/items/seal_of_${n}`);
const COMBAT_SCROLLS = ['combat_drop', 'attack_speed', 'cast_speed', 'damage', 'critical_rate'].map((n) => `/items/seal_of_${n}`);

function Reward({ icons, label, value, hint }) {
  return (
    <div>
      <Group gap={0} wrap="nowrap">{icons.map((hrid) => <EntityIcon key={hrid} hrid={hrid} size={16} />)}</Group>
      <Text size="sm" fw={700}>{value} <Text span size="xs" fw={400}>{label}</Text></Text>
      {hint && <Text size="xs" c="dimmed">{hint}</Text>}
    </div>
  );
}

/** Rare drops need the decimals, common ones do not. */
const count = (n) => n.toLocaleString('en', { maximumFractionDigits: n < 1 ? 3 : n < 100 ? 1 : 0 });

/** A table of [{ hrid, name, cells }], in the order given, behind a results card. */
function BreakdownModal({ opened, onClose, title, note, columns, rows }) {
  return (
    <Modal opened={opened} onClose={onClose} title={title} size="md">
      <Stack gap="sm">
        <Text size="xs" c="dimmed">{note}</Text>
        <Table striped fz="sm" verticalSpacing={4}>
          <Table.Thead><Table.Tr>{columns.map((c, i) => <Table.Th key={c} ta={i ? 'right' : undefined}>{c}</Table.Th>)}</Table.Tr></Table.Thead>
          <Table.Tbody>
            {rows.map((row) => (
              <Table.Tr key={row.hrid}>
                <Table.Td><Group gap={6} wrap="nowrap"><EntityIcon hrid={row.hrid} />{row.name}</Group></Table.Td>
                {row.cells.map((cell, i) => <NumTd key={i}>{cell}</NumTd>)}
              </Table.Tr>
            ))}
          </Table.Tbody>
        </Table>
      </Stack>
    </Modal>
  );
}

export function LabRunResults({ results: r, monsters, items, onClear }) {
  const [open, setOpen] = useState(null); // 'xp' | 'drops'
  const name = (hrid) => monsters?.[hrid]?.name ?? titled(hrid);
  // The rooms that end the run first, first. A room worn in two loadouts stays together, in depth order.
  const ends = {};
  for (const row of r.rows) if (!(row.hrid in ends) || ends[row.hrid] >= row.low - 1) ends[row.hrid] = row.limit;
  const rows = r.rows.toSorted((a, b) => ends[a.hrid] - ends[b.hrid] || a.hrid.localeCompare(b.hrid) || a.depth - b.depth);
  const deepest = r.floors.find((f) => f.floor === r.deepest);
  // Averages over every run: a floor counts for the share of runs that get to it.
  const perRun = (key) => r.floors.reduce((sum, f) => sum + f.arrive * f[key], 0);
  const drops = runDrops(Object.fromEntries(['tokens', 'runes', 'chests', 'boxes', 'combatBoxes'].map((key) => [key, perRun(key)])), openableLootDropMap);
  const scrolls = (kinds) => ({ value: drops[kinds[0]].toFixed(1), hint: `${(drops[kinds[0]] * kinds.length).toFixed(0)} in all` });
  const xp = Object.entries(r.xp ?? {}).sort((a, b) => b[1] - a[1]);
  const xpOf = (rows) => rows.reduce((sum, [, amount]) => sum + amount, 0);
  const totalXp = xpOf(xp);
  const skillingXp = xpOf(xp.filter(([skill]) => LAB_SKILLS.includes(skill)));
  return (
    <Stack gap="md">
      <Group justify="space-between">
        <Title order={5}>Full run · {targetText(r.target)}</Title>
        <ClearResultsButton onClear={onClear} />
      </Group>
      {r.missing.length > 0 && (
        <Alert color="yellow" variant="light" p="xs"><Text size="xs">Left out, no loadout known: {r.missing.map(name).join(', ')}. The floors below are drawn without them.</Text></Alert>
      )}
      {r.torchesShort && (
        <Alert color="yellow" variant="light" p="xs"><Text size="xs">
          Torches run out in {pct(r.torchesShort.share)} of runs, leaving rooms that meet the target uncleared.{' '}
          {r.torchesShort.rushFloor == null
            ? 'No rush floor makes them last: bring more or better torches.'
            : `Rush for exit up to floor ${r.torchesShort.rushFloor} (now ${r.supplies.rushFloor}) to make them last.`}
        </Text></Alert>
      )}
      <SimpleGrid cols={{ base: 1, sm: 2, lg: 4 }}>
        <StatCard label="Deepest floor" value={`Floor ${r.deepest}`} hint={`${pct(deepest.arrive)} of runs get to it`} />
        {r.xp ? (
          <UnstyledButton className="card-button" onClick={() => setOpen('xp')}>
            <StatCard label="Experience a run" value={compact(totalXp)} hint={`${compact(skillingXp)} skilling, ${compact(totalXp - skillingXp)} combat · click for each skill`} />
          </UnstyledButton>
        ) : <StatCard label="Experience a run" value="—" hint="Needs a game snapshot of this character" />}
        <StatCard label="Chests a run" value={perRun('chests').toFixed(1)} hint={`Refinement chests · and ${perRun('boxes').toFixed(0)} Purdora's boxes, ${perRun('treasure').toFixed(0)} treasure rooms`} />
        <StatCard label="Time a run" value={`${(perRun('minutes') / 60).toFixed(1)} h`} hint={`${perRun('torches').toFixed(0)} of ${r.supplies.torches} torches, ${perRun('shrouds').toFixed(1)} of ${r.supplies.shrouds} shrouds used`} />
      </SimpleGrid>
      <UnstyledButton className="card-button" onClick={() => setOpen('drops')}>
      <Paper p="sm" radius="md" withBorder>
        <Text size="xs" c="dimmed" mb={6}><Text span inherit tt="uppercase" style={{ letterSpacing: '0.06em' }}>Rewards a run, boxes opened</Text> · click for every drop</Text>
        <Group gap="md" align="flex-start">
          <Reward icons={['/items/labyrinth_token']} label="tokens" value={drops['/items/labyrinth_token'].toFixed(0)} />
          <Reward icons={['/items/purity_rune']} label="purity runes" value={drops['/items/purity_rune'].toFixed(1)} />
          <Reward icons={LODESTONES} label="of each lodestone" value={drops[LODESTONES[0]].toFixed(2)} />
          <Reward icons={['/items/explorers_compass']} label="compasses" value={drops['/items/explorers_compass'].toFixed(2)} />
          <Reward icons={SKILLING_SCROLLS} label="of each skilling scroll" {...scrolls(SKILLING_SCROLLS)} />
          <Reward icons={COMBAT_SCROLLS} label="of each combat scroll" {...scrolls(COMBAT_SCROLLS)} />
        </Group>
      </Paper>
      </UnstyledButton>
      <BreakdownModal opened={open === 'xp'} onClose={() => setOpen(null)} title="Experience a run" columns={['Skill', 'Experience', 'Share']}
        note="The average of whole runs, with this character's experience bonuses. Combat rooms train the weapon's skill (30%) and the charm's (70%)."
        rows={xp.map(([hrid, amount]) => ({ hrid, name: titled(hrid), cells: [Math.round(amount).toLocaleString('en'), pct(amount / totalXp)] }))} />
      <BreakdownModal opened={open === 'drops'} onClose={() => setOpen(null)} title="Drops a run" columns={['Item', 'Average']}
        note={`Opened: ${perRun('chests').toFixed(1)} refinement chests, ${(perRun('boxes') - perRun('combatBoxes')).toFixed(1)} skilling and ${perRun('combatBoxes').toFixed(1)} combat Purdora's boxes.`}
        rows={Object.entries(drops).filter(([, n]) => n > 0).sort((a, b) => b[1] - a[1]).map(([hrid, n]) => ({ hrid, name: items?.[hrid]?.name ?? titled(hrid), cells: [count(n)] }))} />
      {/* By the pane's own width: the character panel beside it takes a third of the window. */}
      <SimpleGrid type="container" cols={{ base: 1, '1000px': 2 }}>
        <Table.ScrollContainer minWidth={640}>
          <Table striped highlightOnHover fz="xs">
            <Table.Thead><Table.Tr>
              <Table.Th>Floor</Table.Th><Table.Th>Levels</Table.Th><Table.Th ta="right">Rooms in reach</Table.Th><Table.Th ta="right">Runs there</Table.Th>
              <Table.Th ta="right">Find the exit</Table.Th><Table.Th ta="right">Torches</Table.Th><Table.Th ta="right">Shrouds</Table.Th><Table.Th ta="right">Treasure</Table.Th>
              <Table.Th ta="right">Chests</Table.Th><Table.Th ta="right">Boxes</Table.Th><Table.Th ta="right">Minutes</Table.Th>
            </Table.Tr></Table.Thead>
            <Table.Tbody>
              {r.floors.map((f) => (
                <Table.Tr key={f.floor} fw={f.floor === r.deepest ? 700 : undefined}>
                  <Table.Td>{f.floor}</Table.Td><Table.Td>{f.levels.join('–')}</Table.Td><NumTd>{pct(f.open)}</NumTd><NumTd faded={f.arrive < 0.01}>{pct(f.arrive)}</NumTd>
                  <NumTd>{pct(f.cross)}</NumTd>{['torches', 'shrouds', 'treasure', 'chests', 'boxes', 'minutes'].map((key) => <NumTd key={key}>{f[key].toFixed(1)}</NumTd>)}
                </Table.Tr>
              ))}
            </Table.Tbody>
          </Table>
        </Table.ScrollContainer>
        <Table.ScrollContainer minWidth={520}>
          <Table striped highlightOnHover fz="xs">
            <Table.Thead><Table.Tr>
              <Table.Th>Room</Table.Th><Table.Th>Loadout</Table.Th><Table.Th ta="right">Highest level</Table.Th><Table.Th ta="right">Whole floors</Table.Th>
              <Table.Th ta="right">Clear there</Table.Th><Table.Th ta="right">Time there</Table.Th>
            </Table.Tr></Table.Thead>
            <Table.Tbody>
              {rows.map((row) => {
                const none = row.limit < row.low;
                return (
                  <Table.Tr key={`${row.hrid}:${row.depth}`}>
                    <Table.Td><Group gap={6} wrap="nowrap"><EntityIcon hrid={row.hrid} />{name(row.hrid)}</Group></Table.Td>
                    <Table.Td>{row.kit}{(row.depth > 0 || row.high < 500) && <Text span size="xs" c="dimmed"> · L{row.low}–{row.high}</Text>}</Table.Td>
                    <NumTd strong={!none} faded={none}>{none ? `under ${row.low}` : `${row.limit}${row.limit === row.high ? ' (all)' : ''}`}</NumTd>
                    <NumTd>{none ? '—' : floorCleared(row.limit) || '—'}</NumTd>
                    <NumTd>{pct(row.at.chance)}</NumTd>
                    <NumTd>{seconds(row.at.seconds)}</NumTd>
                  </Table.Tr>
                );
              })}
            </Table.Tbody>
          </Table>
        </Table.ScrollContainer>
      </SimpleGrid>
      <Text size="xs" c="dimmed">
        Whole runs over random floors. Up to floor {r.supplies.rushFloor} a run goes straight to the exit; after it, it clears every room that meets the target and
        that it can reach, keeping back the torches it needs to go deeper. Shrouds go only on rooms over their limit that no way avoids, as few a floor as
        possible. A floor&apos;s numbers are the average of the runs that get to it. Floors are planned as if fully seen, so beacons are taken to last. Chests are
        Labyrinth Refinement Chests, paid at the exit from floor 6 on; box odds are fitted to captured runs.
      </Text>
    </Stack>
  );
}

// A build below the swap floor carries its `average` over the rooms it clears there; the others their time at the limit.
const limitText = (x) => (x ? `level ${x.limit}${x.capped ? ' (all)' : ''} · ${x.average === undefined ? seconds(x.seconds) : `${averageTime(x.average)} on average${x.capped ? '' : ' up to it'}`}` : 'nothing assigned');
// A step without a level was scored on the average clear time, where less is better.
const gainText = ({ level, deltaPct }) => (deltaPct == null ? '' : level == null ? ` · ${(deltaPct * 100).toFixed(1)}% less time on average` : ` · +${(deltaPct * 100).toFixed(1)}%`);

function BuildCard({ row, name, swapFloor, items, abilities, onSave }) {
  const [open, setOpen] = useState(false);
  const gear = Object.entries(row.kit.equipment || {}).filter(([, p]) => p?.hrid);
  return (
    <Paper p="sm" radius="md" withBorder>
      <Stack gap={6}>
        <Group justify="space-between" wrap="nowrap">
          <Group gap={6} wrap="nowrap"><EntityIcon hrid={row.monster} size={24} /><Text fw={600} size="sm">{name}{row.depth ? ` · floor ${swapFloor} on` : swapFloor ? ` · below floor ${swapFloor}` : ''}</Text></Group>
          {onSave && !row.unchanged && <Button size="compact-xs" variant="light" onClick={() => onSave([row])}>Save</Button>}
        </Group>
        <Text size="xs">{row.unchanged ? `${row.assigned} is already the best found: ` : `${row.assigned ?? 'Now'}: ${limitText(row.before)} → `}<b>{limitText(row.after)}</b></Text>
        <Group gap="xs">{gear.map(([slot, p]) => (
          <Group key={slot} gap={4} wrap="nowrap"><EntityIcon hrid={p.hrid} size={18} /><Text size="xs">{items?.[p.hrid]?.name ?? titled(p.hrid)} +{p.enhancementLevel ?? 0}</Text></Group>
        ))}</Group>
        <Group gap="xs">{(row.kit.abilities || []).filter((a) => a?.hrid).map((a) => (
          <Group key={a.hrid} gap={4} wrap="nowrap"><EntityIcon hrid={a.hrid} size={18} /><Text size="xs">{abilities?.[a.hrid]?.name ?? titled(a.hrid)}</Text></Group>
        ))}</Group>
        {row.steps.length > 0 && (
          <>
            <Button size="compact-xs" variant="subtle" color="gray" w="fit-content" onClick={() => setOpen((o) => !o)} aria-expanded={open}>
              {open ? 'Hide' : 'Show'} the {row.steps.length} change{row.steps.length === 1 ? '' : 's'} from {row.from}
            </Button>
            <Collapse expanded={open}>
              {row.steps.map((s, i) => (
                <Text key={i} size="xs" c="dimmed">{s.level == null ? '' : `Level ${s.level} · `}{s.label}{gainText(s)}</Text>
              ))}
            </Collapse>
          </>
        )}
      </Stack>
    </Paper>
  );
}

/** `onSave(rows)` writes builds as loadouts and assigns them; absent when the character is gone. */
export function LabBuildResults({ results: r, monsters, items, abilities, onSave, onClear }) {
  const better = r.rows.filter((row) => !row.unchanged);
  return (
    <Stack gap="md">
      <Group justify="space-between">
        <Title order={5}>Lab builds · {targetText(r.target)}</Title>
        <Group gap="xs">
          {onSave && better.length > 0 && <Button size="xs" onClick={() => onSave(better)}>Save {better.length === 1 ? 'the new build' : `all ${better.length} new builds`}</Button>}
          <ClearResultsButton onClear={onClear} />
        </Group>
      </Group>
      <Text size="xs" c="dimmed">
        Saving adds loadouts named “Lab …” to this character here, not in the game, and assigns them for Full Run; saving again replaces them.
      </Text>
      <SimpleGrid cols={{ base: 1, xl: 2 }}>
        {r.rows.map((row) => (
          <BuildCard key={row.id} row={row} name={monsters?.[row.monster]?.name ?? titled(row.monster)} swapFloor={r.swapFloor} items={items} abilities={abilities} onSave={onSave} />
        ))}
      </SimpleGrid>
    </Stack>
  );
}
