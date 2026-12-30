import { Popover, ActionIcon, Stack, Switch, Text, SegmentedControl, useMantineColorScheme } from '@mantine/core';
import { useImages } from '../hooks/useImages';

/** The settings cog in the header. */
export function SettingsMenu({ autoImport, onAutoImportChange }) {
  const { colorScheme, setColorScheme } = useMantineColorScheme();
  const { images, setImages } = useImages();

  return (
    <Popover width={320} position="bottom-end" shadow="md">
      <Popover.Target>
        <ActionIcon variant="default" size="lg" aria-label="Settings">
          {/* No icon package in this UI — the glyph is the icon. */}
          <span style={{ fontSize: 16, lineHeight: 1 }}>⚙</span>
        </ActionIcon>
      </Popover.Target>
      <Popover.Dropdown>
        <Stack gap="xs">
          <Text size="sm" fw={600}>Appearance</Text>
          <SegmentedControl
            size="xs"
            fullWidth
            value={colorScheme}
            onChange={setColorScheme}
            data={[
              { value: 'auto', label: 'Auto' },
              { value: 'light', label: 'Light' },
              { value: 'dark', label: 'Dark' }
            ]}
          />
          <Text size="xs" c="dimmed">Auto follows your operating system.</Text>
          <Text size="sm" fw={600}>Items and abilities</Text>
          <SegmentedControl
            size="xs"
            fullWidth
            value={images ? 'images' : 'text'}
            onChange={(v) => setImages(v === 'images')}
            data={[
              { value: 'images', label: 'Images' },
              { value: 'text', label: 'Text' }
            ]}
          />
          <Text size="sm" fw={600}>Characters</Text>
          <Switch
            size="xs"
            label="Import characters automatically"
            description="Updates them when the game delivers new data. What you changed here is kept."
            checked={autoImport}
            onChange={(e) => onAutoImportChange(e.currentTarget.checked)}
          />
        </Stack>
      </Popover.Dropdown>
    </Popover>
  );
}
