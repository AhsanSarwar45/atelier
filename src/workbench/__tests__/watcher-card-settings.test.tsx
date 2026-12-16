/**
 * A chat's own watcher is changed from its card: Settings opens the same
 * fields a preset has, filled with this watcher's settings, and Save sends
 * them for this watcher only.
 */
import { cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';

import { WatchersList, type WatcherRow } from '@/workbench/watchers-section';

vi.mock('next/navigation', () => ({ useSearchParams: () => new URLSearchParams() }));

afterEach(cleanup);

const WATCHER = {
  id: 'verification',
  name: 'Verification guard',
  status: 'idle',
  lastRun: null,
  warnings: 0,
  paused: false,
  provider: 'claude',
  profile: null,
  model: null,
  effort: null,
  kind: 'guard',
  triggers: { events: ['turn-end', 'worker-report'], intervalSeconds: 300, toolCalls: 0, cooldownSeconds: 120, reportWaitSeconds: 180 },
} as WatcherRow;

it("a watcher's settings are changed from its card for that watcher", async () => {
  const onSettings = vi.fn(async () => undefined);
  render(
    <WatchersList
      watchers={[WATCHER]}
      onPause={vi.fn()}
      onResume={vi.fn()}
      onRun={vi.fn()}
      onStop={vi.fn()}
      onDelete={vi.fn()}
      onConfigure={vi.fn()}
      onSettings={onSettings}
      accounts={{}}
      providers={[]}
    />,
  );
  fireEvent.click(within(screen.getByTestId('agent-card')).getByRole('button', { name: 'Settings' }));
  const dialog = await screen.findByRole('dialog');
  expect((within(dialog).getByLabelText('Every') as HTMLInputElement).value).toBe('5');
  fireEvent.change(within(dialog).getByLabelText('After'), { target: { value: '20' } });
  fireEvent.click(within(dialog).getByRole('button', { name: 'Save' }));
  expect(onSettings).toHaveBeenCalledWith('verification', expect.objectContaining({
    triggers: expect.objectContaining({ intervalSeconds: 300, toolCalls: 20 }),
  }));
});
