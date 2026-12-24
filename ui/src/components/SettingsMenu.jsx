import { Popover, ActionIcon, Stack, Text, SegmentedControl, useMantineColorScheme } from '@mantine/core';

/** The settings cog in the header. */
export function SettingsMenu() {
  const { colorScheme, setColorScheme } = useMantineColorScheme();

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
        </Stack>
      </Popover.Dropdown>
    </Popover>
  );
}
