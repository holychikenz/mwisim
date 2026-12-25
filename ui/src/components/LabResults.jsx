import { Alert, Button, Collapse, Group, Paper, SimpleGrid, Stack, Table, Text, Title } from '@mantine/core';
import { useState } from 'react';
import { EntityIcon } from './EntityIcon';
import { ClearResultsButton, NumTd, StatCard } from './ResultParts';
import { floorCleared } from '../../../shared/labyrinth.js';

// =============================================================================
// LabResults — what the labyrinth tools found (api/lib/tools/labRun.js,
// labBuild.js): LabRunResults lists every room's limit and every floor's odds;
// LabBuildResults shows each build beside what it replaces, with Save.
// =============================================================================

const titled = (hrid) => (hrid || '').split('/').pop().split('_').map((w) => (w ? w[0].toUpperCase() + w.slice(1) : w)).join(' ');
const pct = (x) => `${(x * 100).toFixed(x > 0 && x < 0.1 ? 1 : 0)}%`;
const seconds = (s) => (Number.isFinite(s) ? `${s.toFixed(0)} s` : 'never');
const targetText = (t) => (t.mode === 'clear' ? `at least ${t.value}% of attempts cleared` : `at most ${t.value} s per clear on average`);

export function LabRunResults({ results: r, monsters, onClear }) {
  const name = (hrid) => monsters?.[hrid]?.name ?? titled(hrid);
  // The rooms that end the run first, first. A room worn in two loadouts stays together, in depth order.
  const ends = {};
  for (const row of r.rows) if (!(row.hrid in ends) || ends[row.hrid] >= row.low - 1) ends[row.hrid] = row.limit;
  const rows = r.rows.toSorted((a, b) => ends[a.hrid] - ends[b.hrid] || a.hrid.localeCompare(b.hrid) || a.depth - b.depth);
  const deepest = r.floors.find((f) => f.floor === r.deepest);
  const minutesThere = r.floors.reduce((sum, f) => (f.floor <= r.deepest ? sum + f.minutes : sum), 0);
  return (
    <Stack gap="md">
      <Group justify="space-between">
        <Title order={5}>Full run · {targetText(r.target)}</Title>
        <ClearResultsButton onClear={onClear} />
      </Group>
      {r.missing.length > 0 && (
        <Alert color="yellow" variant="light" p="xs"><Text size="xs">Left out, no loadout known: {r.missing.map(name).join(', ')}. The floors below are drawn without them.</Text></Alert>
      )}
      <SimpleGrid cols={{ base: 1, sm: 3 }}>
        <StatCard label="Deepest floor" value={r.deepest ? `Floor ${r.deepest}` : 'None'} hint={deepest ? `${pct(deepest.reach)} of runs find a way through it` : 'Under half the runs cross floor 1'} />
        <StatCard label="Every room clears to" value={r.everyRoom ? `Floor ${r.everyRoom}` : 'None'} hint="No room has to be walked round" />
        <StatCard label="Time to get there" value={deepest ? `${(minutesThere / 60).toFixed(1)} h` : '—'} hint="Quickest way each floor, at least" />
      </SimpleGrid>
      {/* By the pane's own width: the character panel beside it takes a third of the window. */}
      <SimpleGrid type="container" cols={{ base: 1, '1000px': 2 }}>
        <Table.ScrollContainer minWidth={420}>
          <Table striped highlightOnHover fz="xs">
            <Table.Thead><Table.Tr>
              <Table.Th>Floor</Table.Th><Table.Th>Levels</Table.Th><Table.Th ta="right">Rooms in reach</Table.Th><Table.Th ta="right">Way through</Table.Th>
              <Table.Th ta="right">Runs past it</Table.Th><Table.Th ta="right">Minutes</Table.Th>
            </Table.Tr></Table.Thead>
            <Table.Tbody>
              {r.floors.map((f) => (
                <Table.Tr key={f.floor} fw={f.floor === r.deepest ? 700 : undefined}>
                  <Table.Td>{f.floor}</Table.Td><Table.Td>{f.levels.join('–')}</Table.Td><NumTd>{pct(f.open)}</NumTd><NumTd>{pct(f.cross)}</NumTd>
                  <NumTd faded={f.reach < 0.01}>{pct(f.reach)}</NumTd><NumTd>{f.minutes.toFixed(1)}</NumTd>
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
        Floors are drawn at random and crossed from corner to corner through rooms that meet the target. The way through is the best one, as if the whole
        floor were visible, so a real run takes longer. Shrouds are not counted: each one passes a room that is over its limit, and so may carry a run deeper.
      </Text>
    </Stack>
  );
}

const limitText = (x) => (x ? `level ${x.limit}${x.capped ? ' (all)' : ''} · ${seconds(x.seconds)}` : 'nothing assigned');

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
                <Text key={i} size="xs" c="dimmed">Level {s.level} · {s.label}{s.deltaPct == null ? '' : ` · +${(s.deltaPct * 100).toFixed(1)}%`}</Text>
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
