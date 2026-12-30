import { useState, useCallback, useMemo } from 'react';
import { usePersistentState, oneOf } from '../hooks/usePersistentState';
import {
  ActionIcon,
  Badge,
  Button,
  Collapse,
  Group,
  NumberInput,
  SegmentedControl,
  SimpleGrid,
  Stack,
  Tabs,
  Text,
  UnstyledButton
} from '@mantine/core';
import { Select } from './SearchSelect';
import { getFood, getDrinks, getCombatAbilities, getAuras, getCombatTalismanModifiers } from '../hooks/useGameData';
import { TriggerEditor } from './TriggerEditor';
import { CharacterBonuses } from './CharacterBonuses';
import { EntityIcon } from './EntityIcon';
import { useImages } from '../hooks/useImages';
import { iconPath } from '../utils/icons';
import { talismansForSlot, withAbilities, withTalisman } from '../utils/characterStore';

const SKILL_NAMES = ['stamina', 'intelligence', 'attack', 'melee', 'defense', 'ranged', 'magic'];

const EQUIPMENT_SLOTS = [
  { key: '/equipment_types/head', label: 'Head' },
  { key: '/equipment_types/body', label: 'Body' },
  { key: '/equipment_types/legs', label: 'Legs' },
  { key: '/equipment_types/feet', label: 'Feet' },
  { key: '/equipment_types/hands', label: 'Hands' },
  { key: '/equipment_types/main_hand', label: 'Main Hand' },
  { key: '/equipment_types/two_hand', label: 'Two Hand' },
  { key: '/equipment_types/off_hand', label: 'Off Hand' },
  { key: '/equipment_types/pouch', label: 'Pouch' },
  { key: '/equipment_types/belt', label: 'Belt' },
  { key: '/equipment_types/back', label: 'Back' },
  { key: '/equipment_types/neck', label: 'Neck' },
  { key: '/equipment_types/earrings', label: 'Earrings' },
  { key: '/equipment_types/ring', label: 'Ring' },
  { key: '/equipment_types/charm', label: 'Charm' },
];

// Paper-doll order: armour down the left, jewellery beside it, weapons last.
const DOLL_ORDER = [
  'head', 'neck', 'earrings',
  'body', 'back', 'ring',
  'legs', 'hands', 'charm',
  'feet', 'pouch', 'belt',
  'main_hand', 'two_hand', 'off_hand'
].map(k => EQUIPMENT_SLOTS.find(s => s.key === `/equipment_types/${k}`));

// Image mode's cells, laid out as the game's own loadout screen. A cell may
// cover several equipment types: the weapon cell holds a one- or a two-hander.
const gearCell = (label, ...types) => ({ label, keys: types.map(t => `/equipment_types/${t}`) });
const ICON_DOLL = [
  gearCell('Back', 'back'), gearCell('Head', 'head'), gearCell('Trinket', 'trinket'), null, gearCell('Neck', 'neck'),
  gearCell('Weapon', 'main_hand', 'two_hand'), gearCell('Body', 'body'), gearCell('Off Hand', 'off_hand'), null, gearCell('Earrings', 'earrings'),
  gearCell('Hands', 'hands'), gearCell('Legs', 'legs'), gearCell('Pouch', 'pouch'), null, gearCell('Ring', 'ring'),
  null, gearCell('Feet', 'feet'), gearCell('Belt', 'belt'), null, gearCell('Charm', 'charm')
];
const wornKey = (equipment, keys) => keys.find(k => equipment[k]?.itemHrid) ?? keys[0];

// How many talismans the worn belt holds (1-3; none without a belt), as the engine reads it.
const talismanSlots = (items, equipment) =>
  items?.[equipment['/equipment_types/belt']?.itemHrid]?.equipmentDetail?.combatStats?.talismanSlots || 0;
const MAX_TALISMAN_LINES = 4; // talismanInfo.maxModifierCount in the game's client data

function gradeText(modifier, grade) {
  const value = modifier?.gradeValues[grade - 1];
  if (value == null) return '';
  const shown = modifier.isPercent ? `${Number((value * 100).toFixed(3))}%` : value;
  return `${value > 0 ? '+' : ''}${shown}`;
}

function talismanSummary(talisman, modifiers) {
  return (talisman?.modifiers || [])
    .map(({ hrid, grade }) => `${modifiers?.[hrid]?.name || hrid.split('/').pop()} ${gradeText(modifiers?.[hrid], grade)}`.trim())
    .join(', ');
}

// One talisman's editor: up to four lines, each a modifier and its grade.
// The lines come from a talisman the character owns, or are set by hand.
function TalismanPicker({ modifiers, talismans, index, owned, label, onChange, onClose }) {
  const lines = talismans?.[index]?.modifiers || [];
  const choices = talismansForSlot(owned, talismans, index)
    .map(m => ({ value: JSON.stringify(m), label: talismanSummary({ modifiers: m }, modifiers) }));
  const current = JSON.stringify(lines);
  const isOwned = choices.some(c => c.value === current);
  const [source, setSource] = useState(isOwned || (!lines.length && choices.length) ? 'inventory' : 'custom');
  const options = useMemo(
    () => getCombatTalismanModifiers(modifiers).map(m => ({ value: m.hrid, label: m.name })),
    [modifiers]
  );
  const setLine = (i, line) => onChange(line ? [...lines.slice(0, i), line, ...lines.slice(i + 1)] : lines.filter((_, j) => j !== i));

  return (
    <div className="gear-picker">
      <SegmentedControl
        size="xs"
        mb={6}
        aria-label={`${label} source`}
        data={[{ value: 'inventory', label: 'Inventory' }, { value: 'custom', label: 'Custom' }]}
        value={source}
        onChange={setSource}
      />
      {source === 'inventory' && (choices.length ? (
        <Select
          label={label}
          data={choices}
          value={isOwned ? current : null}
          onChange={(v) => onChange(v ? JSON.parse(v) : [])}
          searchable
          clearable
          placeholder={lines.length ? 'Custom talisman worn' : 'Pick a talisman you own'}
          size="xs"
        />
      ) : (
        <Text size="xs" c="dimmed">
          {owned
            ? 'No other combat talisman owned as of the last import.'
            : 'Import this character from the game (again) to list its talismans; needs csim import userscript 0.6.0.'}
        </Text>
      ))}
      {source === 'custom' && <Stack gap={6}>
        {Array.from({ length: Math.min(MAX_TALISMAN_LINES, lines.length + 1) }, (_, i) => {
          const line = lines[i];
          return (
            <Group key={i} gap="xs" align="flex-end" wrap="nowrap">
              <Select
                label={i === 0 ? label : undefined}
                aria-label={`${label} line ${i + 1}`}
                data={options}
                value={line?.hrid || null}
                onChange={(v) => setLine(i, v ? { hrid: v, grade: line?.grade || 1 } : null)}
                searchable
                clearable
                placeholder={line ? 'Removed from the game' : 'Add a modifier'}
                size="xs"
                style={{ flex: 1 }}
              />
              {line && (
                <Select
                  label={i === 0 ? 'Grade' : undefined}
                  aria-label={`${label} line ${i + 1} grade`}
                  data={(modifiers?.[line.hrid]?.gradeValues || []).map((_, g) => ({
                    value: String(g + 1),
                    label: `${g + 1} (${gradeText(modifiers[line.hrid], g + 1)})`
                  }))}
                  value={String(line.grade)}
                  onChange={(v) => v && setLine(i, { ...line, grade: Number(v) })}
                  allowDeselect={false}
                  size="xs"
                  w={112}
                />
              )}
            </Group>
          );
        })}
      </Stack>}
      <Group justify="space-between" mt={6}>
        {lines.length ? (
          <Button size="compact-xs" variant="subtle" color="red" onClick={() => onChange([])}>
            Unequip
          </Button>
        ) : <span />}
        <Button size="compact-xs" variant="default" onClick={onClose}>Done</Button>
      </Group>
    </div>
  );
}

// One slot's editor: searchable item list, enhancement level, unequip.
export function GearPicker({ items, equipment, label, keys, onChange, onClose }) {
  const slotKey = wornKey(equipment, keys);
  const selected = equipment[slotKey]?.itemHrid;
  const enhancementLevel = equipment[slotKey]?.enhancementLevel || 0;
  const slotOptions = useMemo(() => Object.values(items || {})
    .filter(item => keys.includes(item.equipmentDetail?.type))
    .sort((a, b) => a.name.localeCompare(b.name))
    .map(item => ({ value: item.hrid, label: item.name })), [items, keys]);

  return (
    <div className="gear-picker">
      <Group gap="xs" align="flex-end" wrap="nowrap">
        <Select
          key={label}
          label={label}
          data={slotOptions}
          value={selected || null}
          onChange={(v) => onChange(v ? items[v].equipmentDetail.type : slotKey, v || null, enhancementLevel)}
          searchable
          clearable
          placeholder="None"
          size="xs"
          style={{ flex: 1 }}
        />
        {selected && (
          <NumberInput
            label="Enhancement"
            value={enhancementLevel}
            onChange={(v) => onChange(slotKey, selected, Math.max(0, Math.min(20, Math.round(Number(v) || 0))))}
            allowDecimal={false}
            min={0}
            max={20}
            size="xs"
            prefix="+"
            w={96}
          />
        )}
      </Group>
      <Group justify="space-between" mt={6}>
        {selected ? (
          <Button size="compact-xs" variant="subtle" color="red" onClick={() => onChange(slotKey, null, 0)}>
            Unequip
          </Button>
        ) : <span />}
        <Button size="compact-xs" variant="default" onClick={onClose}>Done</Button>
      </Group>
    </div>
  );
}

// One slot of a paper doll; `icon` only where image mode draws tiles too.
export function GearTile({ label, item, hrid, enhancementLevel: enh, icon, open, onClick }) {
  const name = hrid ? (item?.name || hrid.split('/').pop()) : null;
  return (
    <UnstyledButton
      className="gear-tile"
      data-empty={!hrid || undefined}
      data-open={open || undefined}
      onClick={onClick}
      aria-pressed={open}
      title={name ? `${name}${enh ? ` +${enh}` : ''}` : `${label}: empty`}
    >
      <Text size="10px" c="dimmed" tt="uppercase" style={{ letterSpacing: '0.06em' }}>{label}</Text>
      <Group gap={4} wrap="nowrap" justify="space-between">
        {icon}
        <Text size="xs" fw={hrid ? 500 : 400} c={hrid ? undefined : 'dimmed'} truncate flex={1}>
          {name || 'empty'}
        </Text>
        {hrid && enh > 0 && (
          <Text size="xs" fw={700} c="moss" style={{ flexShrink: 0 }}>+{enh}</Text>
        )}
      </Group>
    </UnstyledButton>
  );
}

// Text mode's paper doll: a 3-column grid of slot tiles. Clicking a tile selects
// it and opens one picker beneath the grid; clicking it again closes it.
function GearDoll({ items, equipment, onChange, modifiers, talismans, ownedTalismans, onTalismanChange }) {
  const [editing, setEditing] = useState(null);
  const slot = editing ? EQUIPMENT_SLOTS.find(s => s.key === editing) : null;
  const slotKeys = useMemo(() => [editing], [editing]);
  const slotCount = talismanSlots(items, equipment);
  const [talisman, setTalisman] = useState(null);

  return (
    <Stack gap="xs">
      <div className="gear-doll">
        {DOLL_ORDER.map((s) => (
          <GearTile
            key={s.key}
            label={s.label}
            item={items?.[equipment[s.key]?.itemHrid]}
            hrid={equipment[s.key]?.itemHrid}
            enhancementLevel={equipment[s.key]?.enhancementLevel}
            open={editing === s.key}
            onClick={() => setEditing(e => (e === s.key ? null : s.key))}
          />
        ))}
      </div>
      {slot && (
        <GearPicker
          items={items}
          equipment={equipment}
          label={slot.label}
          keys={slotKeys}
          onChange={onChange}
          onClose={() => setEditing(null)}
        />
      )}
      <Text size="sm" fw={600}>Talismans</Text>
      {slotCount === 0 && <Text size="xs" c="dimmed">Equip a belt to use talismans.</Text>}
      <div className="gear-doll">
        {Array.from({ length: slotCount }, (_, i) => {
          const summary = talismanSummary(talismans?.[i], modifiers);
          return (
            <UnstyledButton
              key={i}
              className="gear-tile"
              data-empty={!summary || undefined}
              data-open={talisman === i || undefined}
              onClick={() => setTalisman(t => (t === i ? null : i))}
              aria-pressed={talisman === i}
              title={`Talisman ${i + 1}: ${summary || 'empty'}`}
            >
              <Text size="10px" c="dimmed" tt="uppercase" style={{ letterSpacing: '0.06em' }}>Talisman {i + 1}</Text>
              <Text size="xs" fw={summary ? 500 : 400} c={summary ? undefined : 'dimmed'} truncate>{summary || 'empty'}</Text>
            </UnstyledButton>
          );
        })}
      </div>
      {talisman != null && talisman < slotCount && (
        <TalismanPicker
          key={talisman}
          modifiers={modifiers}
          talismans={talismans}
          index={talisman}
          owned={ownedTalismans}
          label={`Talisman ${talisman + 1}`}
          onChange={(lines) => onTalismanChange(talisman, lines)}
          onClose={() => setTalisman(null)}
        />
      )}
    </Stack>
  );
}

function TriggerToggle({ count, opened, onClick }) {
  return (
    <ActionIcon
      variant={count > 0 ? 'light' : 'subtle'}
      color={count > 0 ? 'yellow' : 'gray'}
      onClick={onClick}
      title={`${count} trigger(s)`}
      aria-pressed={opened}
      size="lg"
    >
      ⚡{count > 0 ? <Text span size="xs">{count}</Text> : null}
    </ActionIcon>
  );
}

function ConsumableSlot({ index, items, selected, triggers, onChange, onTriggersChange, label, triggerData, startOnTriggers = false }) {
  const [showTriggers, setShowTriggers] = useState(startOnTriggers);
  const triggerCount = triggers?.length || 0;

  const options = useMemo(
    () => items.map(item => ({ value: item.hrid, label: item.name })),
    [items]
  );

  return (
    <Stack gap={4}>
      <Group gap={6} wrap="nowrap" align="flex-end">
        <Select
          label={`${label} ${index + 1}`}
          data={options}
          value={selected || null}
          onChange={(v) => onChange(index, v || null)}
          searchable
          clearable
          placeholder="None"
          size="xs"
          style={{ flex: 1 }}
        />
        {selected && (
          <TriggerToggle
            count={triggerCount}
            opened={showTriggers}
            onClick={() => setShowTriggers(!showTriggers)}
          />
        )}
      </Group>
      <Collapse expanded={showTriggers && !!selected}>
        <TriggerEditor
          triggers={triggers || []}
          onChange={(newTriggers) => onTriggersChange(index, newTriggers)}
          triggerData={triggerData}
        />
      </Collapse>
    </Stack>
  );
}

function AbilitySlot({ index, abilities, selected, onChange, onTriggersChange, label, triggerData, onMoveUp, onMoveDown, startOnTriggers = false }) {
  const [showTriggers, setShowTriggers] = useState(startOnTriggers);
  const triggerCount = selected?.triggers?.length || 0;

  const options = useMemo(
    () => abilities.map(a => ({ value: a.hrid, label: a.name })),
    [abilities]
  );

  return (
    <Stack gap={4}>
      <Group gap={6} wrap="nowrap" align="flex-end">
        <Select
          label={label}
          data={options}
          value={selected?.hrid || null}
          onChange={(v) => onChange(index, v || null)}
          searchable
          clearable
          placeholder="None"
          size="xs"
          style={{ flex: 1 }}
        />
        {selected && (
          <>
            <NumberInput
              value={selected.level || 1}
              onChange={(v) => onChange(index, selected.hrid, Math.max(1, Math.min(200, Number(v) || 1)))}
              min={1}
              max={200}
              size="xs"
              w={64}
              aria-label={`${label} level`}
            />
            <TriggerToggle
              count={triggerCount}
              opened={showTriggers}
              onClick={() => setShowTriggers(!showTriggers)}
            />
          </>
        )}
        {/* Rendered whether or not the slot is filled: moving an EMPTY slot is
            how you open a gap where you want one, and a pair of arrows that
            vanished on the blank rows would make that impossible. Kept visually
            quiet so they do not compete with the Select. The Aura passes
            neither handler, so it renders no arrows at all — it is pinned. */}
        {(onMoveUp || onMoveDown) && (
          <>
            <ActionIcon
              variant="subtle"
              color="gray"
              size="sm"
              disabled={!onMoveUp}
              onClick={() => onMoveUp?.(index)}
              aria-label={`Move ${label} up`}
            >
              ▲
            </ActionIcon>
            <ActionIcon
              variant="subtle"
              color="gray"
              size="sm"
              disabled={!onMoveDown}
              onClick={() => onMoveDown?.(index)}
              aria-label={`Move ${label} down`}
            >
              ▼
            </ActionIcon>
          </>
        )}
      </Group>
      <Collapse expanded={showTriggers && !!selected}>
        <TriggerEditor
          triggers={selected?.triggers || []}
          onChange={(newTriggers) => onTriggersChange(index, newTriggers)}
          triggerData={triggerData}
        />
      </Collapse>
    </Stack>
  );
}

// One square of the image-mode loadout: the icon (or the name, for the few
// things the game has no art for), a corner badge, and a cog for its triggers.
// `art` replaces the icon for something that is not a single engine id.
function IconTile({ hrid, art, name, label, badge, badgeSide = 'right', open, onClick, triggerCount, onTriggers }) {
  const text = hrid ? `${label}: ${name}${badge ? ` ${badge}` : ''}` : `${label}: empty`;
  return (
    <div className="icon-slot">
      <UnstyledButton
        className="icon-tile"
        data-empty={!hrid || undefined}
        data-open={open || undefined}
        aria-pressed={open}
        aria-label={text}
        title={text}
        onClick={onClick}
      >
        {art || (iconPath(hrid) ? <EntityIcon hrid={hrid} /> : <Text size="xs" ta="center">{hrid ? name : label}</Text>)}
        {hrid && badge && <span className="icon-tile-badge" data-side={badgeSide}>{badge}</span>}
      </UnstyledButton>
      {hrid && onTriggers && (
        <UnstyledButton
          className="icon-tile-cog"
          data-none={!triggerCount || undefined}
          onClick={onTriggers}
          aria-label={`${label} triggers (${triggerCount})`}
          title={`${triggerCount} trigger(s)`}
        >
          <img src="icons/misc/settings.svg" alt="" width={24} height={24} />
        </UnstyledButton>
      )}
    </div>
  );
}

// Image mode's loadout: equipment, abilities and consumables in one panel, as on
// the game's loadout screen. One editor is open at a time, under its section;
// a cog opens the same editor with the triggers unfolded.
function IconLoadout({ items, abilities, modifiers, player, ownedTalismans, onEquipmentChange, onTalismanChange, renderAbility, renderConsumable, hideConsumables }) {
  const [editing, setEditing] = useState(null); // { kind, index, triggers }
  const close = () => setEditing(null);
  const slotCount = talismanSlots(items, player.equipment);
  const isOpen = (kind, index) => editing?.kind === kind && editing.index === index;
  const toggle = (kind, index, triggers = false) =>
    setEditing(isOpen(kind, index) && editing.triggers === triggers ? null : { kind, index, triggers });

  const consumableRow = (kind, label, slots) => (
    <div className="icon-grid">
      {[0, 1, 2].map(i => (
        <IconTile
          key={i}
          hrid={slots[i]?.itemHrid}
          name={items?.[slots[i]?.itemHrid]?.name}
          label={`${label} ${i + 1}`}
          open={isOpen(kind, i)}
          onClick={() => toggle(kind, i)}
          triggerCount={slots[i]?.triggers?.length || 0}
          onTriggers={() => toggle(kind, i, true)}
        />
      ))}
    </div>
  );
  const editor = (...kinds) => kinds.includes(editing?.kind) && (
    <div className="gear-picker" key={`${editing.kind}-${editing.index}-${editing.triggers}`}>
      {editing.kind === 'ability'
        ? renderAbility(editing.index, editing.triggers, (index) => setEditing({ ...editing, index }))
        : renderConsumable(editing.kind, editing.index, editing.triggers)}
      <Group justify="flex-end" mt={6}>
        <Button size="compact-xs" variant="default" onClick={close}>Done</Button>
      </Group>
    </div>
  );

  return (
    <Stack gap="xs">
      <Text size="sm" fw={600}>Equipment</Text>
      <div className="icon-grid">
        {ICON_DOLL.map((cell, i) => {
          if (!cell) return <div key={i} />;
          const worn = player.equipment[wornKey(player.equipment, cell.keys)];
          return (
            <IconTile
              key={i}
              hrid={worn?.itemHrid}
              name={items?.[worn?.itemHrid]?.name}
              label={cell.label}
              badge={worn?.enhancementLevel > 0 && `+${worn.enhancementLevel}`}
              open={isOpen('gear', i)}
              onClick={() => toggle('gear', i)}
            />
          );
        })}
      </div>
      {editing?.kind === 'gear' && (
        <GearPicker
          items={items}
          equipment={player.equipment}
          {...ICON_DOLL[editing.index]}
          onChange={onEquipmentChange}
          onClose={close}
        />
      )}

      <Text size="sm" fw={600} mt="xs">Talismans</Text>
      {slotCount === 0 && <Text size="xs" c="dimmed">Equip a belt to use talismans.</Text>}
      <div className="icon-grid">
        {Array.from({ length: slotCount }, (_, i) => {
          const talisman = player.talismans?.[i];
          const lineCount = Math.min(MAX_TALISMAN_LINES, talisman?.modifiers.length || 0);
          return (
            <IconTile
              key={i}
              hrid={lineCount ? talisman.modifiers[0].hrid : null}
              name={talismanSummary(talisman, modifiers)}
              label={`Talisman ${i + 1}`}
              art={lineCount > 0 && (
                <span className="talisman-art">
                  <img src={`icons/misc/talisman_${lineCount}.svg`} alt="" />
                  <img src="icons/misc/combat.svg" alt="" />
                </span>
              )}
              open={isOpen('talisman', i)}
              onClick={() => toggle('talisman', i)}
            />
          );
        })}
      </div>
      {editing?.kind === 'talisman' && editing.index < slotCount && (
        <TalismanPicker
          key={editing.index}
          modifiers={modifiers}
          talismans={player.talismans}
          index={editing.index}
          owned={ownedTalismans}
          label={`Talisman ${editing.index + 1}`}
          onChange={(lines) => onTalismanChange(editing.index, lines)}
          onClose={close}
        />
      )}

      <Text size="sm" fw={600} mt="xs">Abilities</Text>
      <div className="icon-grid">
        {[0, 1, 2, 3, 4].map(i => {
          const slot = player.abilities[i];
          return (
            <IconTile
              key={i}
              hrid={slot?.hrid}
              name={abilities?.[slot?.hrid]?.name}
              label={i === 0 ? 'Aura' : `Ability ${i}`}
              badge={`Lv.${slot?.level || 1}`}
              badgeSide="left"
              open={isOpen('ability', i)}
              onClick={() => toggle('ability', i)}
              triggerCount={slot?.triggers?.length || 0}
              onTriggers={() => toggle('ability', i, true)}
            />
          );
        })}
      </div>
      {editor('ability')}

      {!hideConsumables && (
        <>
          <Text size="sm" fw={600} mt="xs">Consumables</Text>
          {consumableRow('food', 'Food', player.food)}
          {consumableRow('drink', 'Drink', player.drinks)}
          {editor('food', 'drink')}
        </>
      )}
    </Stack>
  );
}

export function PlayerConfig({ gameData, player, ownedTalismans, onPlayerChange, hideConsumables = false, hideSeals = false }) {
  const { images } = useImages();
  const items = gameData?.items;
  const abilities = gameData?.abilities;

  const triggerData = useMemo(() => ({
    triggerConditions: gameData?.triggerConditions,
    triggerComparators: gameData?.triggerComparators,
    triggerDependencies: gameData?.triggerDependencies
  }), [gameData]);

  const foodItems = useMemo(() => getFood(items), [items]);
  const drinkItems = useMemo(() => getDrinks(items), [items]);
  const auras = useMemo(() => getAuras(abilities), [abilities]);
  const combatAbilities = useMemo(() => getCombatAbilities(abilities), [abilities]);

  const handleLevelChange = useCallback((skill, value) => {
    onPlayerChange({
      ...player,
      [`${skill}Level`]: value
    });
  }, [player, onPlayerChange]);

  const handleEquipmentChange = useCallback((slotKey, itemHrid, enhancementLevel = 0) => {
    const newEquipment = { ...player.equipment };
    if (itemHrid) {
      newEquipment[slotKey] = {
        itemHrid: itemHrid,
        enhancementLevel: enhancementLevel
      };
      // Handle two-hand vs main-hand/off-hand exclusivity
      if (slotKey === '/equipment_types/two_hand') {
        newEquipment['/equipment_types/main_hand'] = null;
        newEquipment['/equipment_types/off_hand'] = null;
      } else if (slotKey === '/equipment_types/main_hand' || slotKey === '/equipment_types/off_hand') {
        newEquipment['/equipment_types/two_hand'] = null;
      }
    } else {
      newEquipment[slotKey] = null;
    }
    onPlayerChange({
      ...player,
      equipment: newEquipment
    });
  }, [player, onPlayerChange]);

  const handleTalismanChange = useCallback((index, modifiers) => {
    onPlayerChange(withTalisman(player, index, modifiers));
  }, [player, onPlayerChange]);

  const handleFoodChange = useCallback((index, itemHrid) => {
    const newFood = [...player.food];
    if (itemHrid) {
      // Same item keeps its triggers; a new one takes its defaults (an empty list fires on every cooldown).
      newFood[index] = { itemHrid, triggers: newFood[index]?.itemHrid === itemHrid ? newFood[index].triggers
        : (items?.[itemHrid]?.consumableDetail?.defaultCombatTriggers || []).map((t) => ({ ...t })) };
    } else {
      newFood[index] = null;
    }
    onPlayerChange({
      ...player,
      food: newFood
    });
  }, [player, onPlayerChange, items]);

  const handleFoodTriggersChange = useCallback((index, triggers) => {
    const newFood = [...player.food];
    if (newFood[index]) {
      newFood[index] = { ...newFood[index], triggers };
    }
    onPlayerChange({
      ...player,
      food: newFood
    });
  }, [player, onPlayerChange]);

  const handleDrinkChange = useCallback((index, itemHrid) => {
    const newDrinks = [...player.drinks];
    if (itemHrid) {
      newDrinks[index] = { itemHrid, triggers: newDrinks[index]?.itemHrid === itemHrid ? newDrinks[index].triggers
        : (items?.[itemHrid]?.consumableDetail?.defaultCombatTriggers || []).map((t) => ({ ...t })) };
    } else {
      newDrinks[index] = null;
    }
    onPlayerChange({
      ...player,
      drinks: newDrinks
    });
  }, [player, onPlayerChange, items]);

  const handleDrinkTriggersChange = useCallback((index, triggers) => {
    const newDrinks = [...player.drinks];
    if (newDrinks[index]) {
      newDrinks[index] = { ...newDrinks[index], triggers };
    }
    onPlayerChange({
      ...player,
      drinks: newDrinks
    });
  }, [player, onPlayerChange]);

  // ---------------------------------------------------------------------------
  // Abilities: level and triggers stick to the ABILITY, not to the slot.
  // ---------------------------------------------------------------------------
  // `player.abilityMemory` is { [abilityHrid]: { level, triggers } }. Every
  // mutation below goes through this one writer, which refreshes the memory for
  // each filled slot, so the memory is by construction never stale and there is
  // no "capture it on the way out" step to forget.
  //
  // EDGE CASE, accepted deliberately: the same ability slotted twice shares one
  // memory entry, so editing either copy updates both. The alternative — memory
  // keyed per slot — is precisely the behaviour being removed here, where
  // swapping a slot's ability inherited the OUTGOING ability's level and
  // triggers and quietly simulated a build nobody had configured.
  const applyAbilities = useCallback((newAbilities) => {
    onPlayerChange(withAbilities(player, newAbilities));
  }, [player, onPlayerChange]);

  const handleAbilityChange = useCallback((index, abilityHrid, level) => {
    const newAbilities = [...player.abilities];
    if (abilityHrid) {
      if (abilityHrid !== newAbilities[index]?.hrid) {
        // A slot SWAP. Pull back what this ability was last set to for this
        // player; level 1 and the game's default triggers for one never set up
        // in this loadout.
        // Clearing a slot leaves its memory entry behind on purpose — that is
        // what makes A → B → A restore A.
        const remembered = player.abilityMemory?.[abilityHrid];
        newAbilities[index] = {
          hrid: abilityHrid,
          level: remembered?.level ?? level ?? 1,
          triggers: remembered?.triggers ?? (abilities?.[abilityHrid]?.defaultCombatTriggers || []).map((t) => ({ ...t }))
        };
      } else {
        // A level edit on the ability already in the slot.
        newAbilities[index] = {
          ...newAbilities[index],
          level: level ?? newAbilities[index].level ?? 1
        };
      }
    } else {
      newAbilities[index] = null;
    }
    applyAbilities(newAbilities);
  }, [player, applyAbilities, abilities]);

  const handleAbilityTriggersChange = useCallback((index, triggers) => {
    const newAbilities = [...player.abilities];
    if (newAbilities[index]) {
      newAbilities[index] = { ...newAbilities[index], triggers };
    }
    applyAbilities(newAbilities);
  }, [player, applyAbilities]);

  // Re-order by whole slot object, so level and triggers travel with the
  // ability and nothing has to be re-derived.
  //
  // Index 0 is the Aura and is PINNED: it draws from a different option list
  // (getAuras, not getCombatAbilities) and the engine reads slot 0 as the aura,
  // so it must never be swapped into or out of. Hence the [1, 4] clamp, and the
  // arrows disabled at the ends rather than wrapping.
  //
  // KNOCK-ON, and it does NOT fully self-heal. A trigger-optimiser selection is
  // a positional address and nothing more: `triggerKey` is
  // `playerIndex:slotKind:slotIndex:triggerIndex` with no ability hrid in it
  // (utils/triggerOptimizer.js). App's reconcile effect drops entries whose key
  // has VANISHED from the next preview, which covers clearing a slot — but a
  // swap leaves both keys perfectly valid, so nothing is dropped and the ticks
  // silently retarget whichever ability now sits at that index. The user then
  // optimises a threshold they did not choose, reported under the other
  // ability's name.
  //
  // Not fixed here on purpose: the address shape is shared with the API
  // (toAddress posts those same four fields), so narrowing it is a change to
  // the wire format and well outside a re-order button. Worth knowing before
  // anyone treats the reconcile effect as a safety net.
  const handleAbilityMove = useCallback((index, delta) => {
    const target = index + delta;
    if (index < 1 || index > 4 || target < 1 || target > 4) return;
    const newAbilities = [...player.abilities];
    const moved = newAbilities[index];
    newAbilities[index] = newAbilities[target];
    newAbilities[target] = moved;
    applyAbilities(newAbilities);
  }, [player, applyAbilities]);

  // The slot editors, shared by text mode's lists and image mode's pickers.
  // `onMoved` lets an open picker follow its ability to the new slot.
  const renderAbility = (i, startOnTriggers = false, onMoved) => {
    const mover = (delta) => () => { handleAbilityMove(i, delta); onMoved?.(i + delta); };
    return (
      <AbilitySlot
        key={i}
        index={i}
        abilities={i === 0 ? auras : combatAbilities}
        selected={player.abilities[i]}
        onChange={handleAbilityChange}
        onTriggersChange={handleAbilityTriggersChange}
        label={i === 0 ? 'Aura' : `Ability ${i}`}
        triggerData={triggerData}
        onMoveUp={i > 1 ? mover(-1) : undefined}
        onMoveDown={i > 0 && i < 4 ? mover(1) : undefined}
        startOnTriggers={startOnTriggers}
      />
    );
  };
  const renderConsumable = (kind, i, startOnTriggers = false) => {
    const isFood = kind === 'food';
    const slot = (isFood ? player.food : player.drinks)[i];
    return (
      <ConsumableSlot
        key={`${kind}-${i}`}
        index={i}
        items={isFood ? foodItems : drinkItems}
        selected={slot?.itemHrid}
        triggers={slot?.triggers}
        onChange={isFood ? handleFoodChange : handleDrinkChange}
        onTriggersChange={isFood ? handleFoodTriggersChange : handleDrinkTriggersChange}
        label={isFood ? 'Food' : 'Drink'}
        triggerData={triggerData}
        startOnTriggers={startOnTriggers}
      />
    );
  };

  // The open sheet tab is remembered across members, re-runs and reloads. Food
  // is hidden in trial mode; fall back without forgetting the choice.
  const [storedSheetTab, setStoredSheetTab] = usePersistentState(
    'csim_ui_sheet_tab',
    'levels',
    oneOf(['levels', 'equipment', 'abilities', 'houses', 'consumables'])
  );
  // Image mode shows gear, abilities and food as one Loadout tab, under 'equipment'.
  const inLoadout = images && ['abilities', 'consumables'].includes(storedSheetTab);
  const sheetTab = inLoadout ? 'equipment'
    : storedSheetTab === 'consumables' && hideConsumables ? 'levels' : storedSheetTab;

  const equippedCount = Object.values(player.equipment).filter(Boolean).length;
  const consumablesCount =
    player.food.filter(Boolean).length + player.drinks.filter(Boolean).length;
  const abilitiesCount = player.abilities.filter(Boolean).length;
  const housesCount = Object.keys(player.houseRooms || {}).length;
  // The houses badge counts everything in that panel, not just the rooms —
  // shrines and seals live there now too, and a badge that ignored them would
  // hide a switched-on buff behind a closed accordion. The converse matters
  // just as much: when the seals block is hidden its ticks must not be counted,
  // or the badge advertises a buff the run will not apply.
  const shrineCount = Object.values(player.guildShrines || {}).filter(v => v > 0).length;
  const sealCount = hideSeals ? 0 : (player.personalBuffs || []).length;
  const bonusesCount = housesCount + shrineCount + sealCount;

  return (
    <Tabs value={sheetTab} onChange={(v) => v && setStoredSheetTab(v)} keepMounted={false} radius="md" styles={{ list: { flexWrap: "nowrap" }, tab: { paddingInline: 10 } }}>
      <Tabs.List>
        {images && <Tabs.Tab value="equipment">Loadout</Tabs.Tab>}
        <Tabs.Tab value="levels">Levels</Tabs.Tab>
        {!images && (
          <>
            <Tabs.Tab value="equipment" rightSection={equippedCount > 0 ? <Badge variant="default" size="xs">{equippedCount}</Badge> : null}>Gear</Tabs.Tab>
            <Tabs.Tab value="abilities" rightSection={abilitiesCount > 0 ? <Badge variant="default" size="xs">{abilitiesCount}</Badge> : null}>Abilities</Tabs.Tab>
          </>
        )}
        <Tabs.Tab value="houses" rightSection={bonusesCount > 0 ? <Badge variant="default" size="xs">{bonusesCount}</Badge> : null}>Buffs</Tabs.Tab>
        {!images && !hideConsumables && (
          <Tabs.Tab value="consumables" rightSection={consumablesCount > 0 ? <Badge variant="default" size="xs">{consumablesCount}</Badge> : null}>Food</Tabs.Tab>
        )}
      </Tabs.List>
      <Tabs.Panel value="levels" pt="sm">
        <>
          <SimpleGrid cols={2} spacing="xs">
            {SKILL_NAMES.map(skill => (
              <NumberInput
                key={skill}
                label={skill.charAt(0).toUpperCase() + skill.slice(1)}
                value={player[`${skill}Level`]}
                onChange={(v) => handleLevelChange(skill, Math.max(1, Math.min(200, Number(v) || 1)))}
                min={1}
                max={200}
                size="xs"
                leftSection={images && <EntityIcon hrid={`/skills/${skill}`} />}
              />
            ))}
          </SimpleGrid>
        </>
      </Tabs.Panel>

      <Tabs.Panel value="equipment" pt="sm">
        <>
          {images ? (
            <IconLoadout
              items={items}
              abilities={abilities}
              modifiers={gameData?.talismanModifiers}
              player={player}
              ownedTalismans={ownedTalismans}
              onEquipmentChange={handleEquipmentChange}
              onTalismanChange={handleTalismanChange}
              renderAbility={renderAbility}
              renderConsumable={renderConsumable}
              hideConsumables={hideConsumables}
            />
          ) : (
            <GearDoll
              items={items}
              equipment={player.equipment}
              onChange={handleEquipmentChange}
              modifiers={gameData?.talismanModifiers}
              talismans={player.talismans}
              ownedTalismans={ownedTalismans}
              onTalismanChange={handleTalismanChange}
            />
          )}
        </>
      </Tabs.Panel>

      <Tabs.Panel value="abilities" pt="sm">
        <>
          <Stack gap="xs">
            {[0, 1, 2, 3, 4].map(i => renderAbility(i))}
          </Stack>
        </>
      </Tabs.Panel>

      {/* `value="houses"` is deliberately unchanged despite the new label: it
          is the key any persisted accordion state was written under, and
          renaming it would collapse the panel for everyone who had it open. */}
      <Tabs.Panel value="houses" pt="sm">
        <>
          <CharacterBonuses
            gameData={gameData}
            player={player}
            onPlayerChange={onPlayerChange}
            hideSeals={hideSeals}
          />
        </>
      </Tabs.Panel>

      {/* Trials strip every consumable (the engine ignores food/drinks — see
          toPlayerDTO(..., { stripConsumables: true }) in App's trial path), so
          the guild-trial build editor hides this section entirely. */}
      {!hideConsumables && (
      <Tabs.Panel value="consumables" pt="sm">
        <>
          <Stack gap="xs">
            {[0, 1, 2].map(i => renderConsumable('food', i))}
            {[0, 1, 2].map(i => renderConsumable('drink', i))}
          </Stack>
        </>
      </Tabs.Panel>
      )}
    </Tabs>
  );
}
