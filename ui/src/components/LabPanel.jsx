import { Alert, Button, Checkbox, Group, NumberInput, SegmentedControl, SimpleGrid, Stack, Switch, Table, Text } from '@mantine/core';
import { Select } from './SearchSelect';
import { EntityIcon } from './EntityIcon';
import { gameKits, gameLabConfig, labSupplies, skillLoadoutId, skillLoadouts } from '../utils/labPlan';
import { LAB_MONSTERS, LAB_SKILLS, MAX_FLOOR, TORCH_PRESERVE } from '../../../shared/labyrinth.js';

// =============================================================================
// LabPanel — the settings of the labyrinth tools: whose run, what counts as
// clearing a room, one loadout per monster or two with a swap floor, and which
// loadout each room gets. `builds` switches it to Lab Builds' own options: the
// monsters to search, not the skills. Presentational; the state lives in App.
// =============================================================================

const titled = (hrid) => hrid.split('/').pop().split('_').map((w) => w[0].toUpperCase() + w.slice(1)).join(' ');
const RoomName = ({ hrid, name }) => (
  <Group gap={6} wrap="nowrap"><EntityIcon hrid={hrid} /><Text size="xs">{name}</Text></Group>
);

export function LabPanel({ builds = false, plan, onPlanChange, loading, character, snapshot, rooms, picks, onPick, subjectOptions, subject, onSubjectChange,
  monsters, labConfig, onLabConfigChange, ticked, onTickedChange, error }) {
  const set = (patch) => onPlanChange({ ...plan, ...patch });
  const number = (key, props, value = plan[key], save = (n) => set({ [key]: n })) => (
    <NumberInput size="xs" allowDecimal={false} value={value} disabled={loading} {...props}
      onChange={(v) => { const n = Math.floor(Number(v)); if (v !== '' && n >= props.min && n <= props.max) save(n); }} />
  );
  const supplies = labSupplies(snapshot, plan);
  // Set back to the game's own value, it follows the game again.
  const supply = (key, value) => set({ supplies: { ...plan.supplies, [key]: value === labSupplies(snapshot, {})[key] ? undefined : value } });
  const loadoutNames = Object.keys(character?.loadouts || {});
  const game = gameLabConfig(snapshot);
  const differs = game && (Object.entries(game.crates).some(([k, v]) => (labConfig.crates[k] || null) !== v)
    || Object.entries(game.upgrades).some(([k, v]) => labConfig.upgrades[k] !== v));

  return (
    <Stack gap="md">
      <Text size="xs" c="dimmed">{builds
          ? 'Builds the best loadout for each ticked monster from the gear and abilities this character owns: every saved loadout is tried, then gear and abilities are improved in turn until neither helps.'
          : 'Finds the highest level each room still meets the target at, with the loadout it is given, then plays whole runs: how deep the torches and shrouds carry, and the chests found.'}</Text>
      <SimpleGrid cols={{ base: 1, sm: 2 }} spacing="md">
      <Stack gap="xs">
        {subjectOptions.length ? (
          <Select size="xs" label="Character" data={subjectOptions} value={subject} onChange={(v) => v && onSubjectChange(v)} allowDeselect={false} disabled={loading} />
        ) : <Text size="xs" c="dimmed">Tick a party member on the left.</Text>}

        <Text size="xs" fw={600}>A room counts as cleared when</Text>
        <SegmentedControl size="xs" fullWidth value={plan.mode} onChange={(mode) => set({ mode })} disabled={loading}
          data={[{ value: 'time', label: 'Average time' }, { value: 'clear', label: 'Clear chance' }]} />
        {plan.mode === 'time'
          ? number('seconds', { key: 'seconds', label: 'Longest average clear', description: 'Failed attempts included: 120 s at a 50% chance is 60 s an attempt.', min: 5, max: 3600, step: 10, suffix: ' s' })
          : number('percent', { key: 'percent', label: 'Lowest clear chance', min: 1, max: 100, step: 5, suffix: ' %' })}

      </Stack>
      <Stack gap="xs">
        <Switch size="xs" label="Two loadouts per monster" checked={plan.twoKits} onChange={(e) => set({ twoKits: e.currentTarget.checked })} disabled={loading} />
        {plan.twoKits && number('swapFloor', { label: 'Swap on floor', description: 'The second loadout is worn from this floor on.', min: 2, max: 24 })}
        <Group grow align="flex-end">
          {number('attempts', { label: 'Attempts per try', description: 'More is slower and surer.', min: 50, max: 5000, step: 50 })}
          {builds && number('starts', { label: 'Weapon styles', description: 'Most to develop per monster.', min: 1, max: 4 })}
        </Group>
        {!builds && (
          <>
            {number('rushFloor', { label: 'Rush for exit up to floor', description: 'After it, every room that meets the target is cleared while the torches last.', min: 0, max: MAX_FLOOR },
              supplies.rushFloor, (n) => supply('rushFloor', n))}
            <Group grow align="flex-end">
              {number('torches', { label: 'Torches', min: 1, max: 5000, step: 10 }, supplies.torches, (n) => supply('torches', n))}
              <Select size="xs" label="Torch" value={supplies.torch} onChange={(v) => v && supply('torch', v)} allowDeselect={false} disabled={loading}
                data={Object.keys(TORCH_PRESERVE).map((hrid) => ({ value: hrid, label: titled(hrid) }))} />
              {number('shrouds', { label: 'Expert shrouds', min: 0, max: 1000 }, supplies.shrouds, (n) => supply('shrouds', n))}
            </Group>
          </>
        )}
      </Stack>
      </SimpleGrid>

        {differs && (
          <Alert variant="light" color="yellow" p="xs">
            <Group justify="space-between" gap="xs">
              <Text size="xs">Supplies differ from this character&apos;s crates and lab-shop upgrades in the game.</Text>
              <Button size="compact-xs" variant="light" onClick={() => onLabConfigChange({ ...labConfig, ...game })} disabled={loading}>Use the game&apos;s</Button>
            </Group>
          </Alert>
        )}
        {!game && (
          <Text size="xs" c="orange">
            {snapshot ? 'This game snapshot has no labyrinth settings' : 'No game snapshot of this character'}: update the csim import userscript and reload
            the game to fill in room loadouts, crates and upgrades{snapshot ? '' : '; skilling rooms are left out until then'}. The Supplies button sets the last two by hand.
          </Text>
        )}
        {error && <Text size="xs" c="red">{error}</Text>}

        <Table fz="xs" verticalSpacing={2} withRowBorders={false}>
          <Table.Thead>
            <Table.Tr>
              <Table.Th>
                {builds ? (
                  <Checkbox size="xs" label="Monster" checked={ticked.length === LAB_MONSTERS.length} indeterminate={ticked.length > 0 && ticked.length < LAB_MONSTERS.length}
                    onChange={() => onTickedChange(ticked.length === LAB_MONSTERS.length ? [] : LAB_MONSTERS)} disabled={loading} />
                ) : 'Monster'}
              </Table.Th>
              <Table.Th>{plan.twoKits ? `Below floor ${plan.swapFloor}` : 'Loadout'}</Table.Th>
              {plan.twoKits && <Table.Th>Floor {plan.swapFloor} on</Table.Th>}
            </Table.Tr>
          </Table.Thead>
          <Table.Tbody>
            {LAB_MONSTERS.map((hrid) => {
              const name = monsters?.[hrid]?.name ?? titled(hrid);
              return (
                <Table.Tr key={hrid}>
                  <Table.Td>
                    {builds ? (
                      <Checkbox size="xs" checked={ticked.includes(hrid)} disabled={loading} label={<RoomName hrid={hrid} name={name} />}
                        onChange={() => onTickedChange(ticked.includes(hrid) ? ticked.filter((m) => m !== hrid) : [...ticked, hrid])} />
                    ) : <RoomName hrid={hrid} name={name} />}
                  </Table.Td>
                  {(plan.twoKits ? [0, 1] : [0]).map((depth) => (
                    <Table.Td key={depth}>
                      <Select size="xs" data={loadoutNames} value={rooms?.[hrid]?.[depth] ?? null} placeholder="Not assigned" disabled={loading}
                        aria-label={`${name} loadout${depth ? ' after the swap' : ''}`} searchable
                        // Cleared, or the game's own choice: follow the game again.
                        onChange={(v) => onPick(hrid, depth, v === gameKits(snapshot, hrid, character?.loadouts)[depth] ? null : v)} />
                    </Table.Td>
                  ))}
                </Table.Tr>
              );
            })}
          </Table.Tbody>
        </Table>
        {!builds && snapshot && (
          <SimpleGrid cols={{ base: 2, md: 3 }} spacing="xs" verticalSpacing="xs">
            {LAB_SKILLS.map((hrid) => (
              <Select key={hrid} size="xs" label={<RoomName hrid={hrid} name={titled(hrid)} />} placeholder="Worn gear" disabled={loading} searchable
                aria-label={`${titled(hrid)} loadout`} data={skillLoadouts(snapshot, hrid).map((l) => ({ value: l.id, label: l.name }))}
                value={skillLoadoutId(snapshot, hrid, picks)} onChange={(v) => onPick(hrid, 0, v)} />
            ))}
          </SimpleGrid>
        )}
        {builds && <Text size="xs" c="dimmed">The loadouts here are what each build is compared with; a build is kept only if it goes deeper, or as deep and faster.</Text>}
    </Stack>
  );
}
