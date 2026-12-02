/**
 * The chat's setting menus mark the picked row with a check, not bold text
 * alone, and the Workers menu always shows where its model and effort are set.
 */
import { fireEvent, render, screen, within } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';

vi.mock('@/workbench/use-session', async (original) => ({
  ...(await original<typeof import('@/workbench/use-session')>()),
  sendCommand: vi.fn(() => Promise.resolve({ models: [], efforts: [{ value: 'high', displayName: 'High' }] })),
}));

// eslint-disable-next-line import/first
import { Picker, WorkersPicker } from '@/workbench/chat-tab';

function open(testid: string) {
  fireEvent.keyDown(screen.getByTestId(testid), { key: 'Enter' });
}

describe('the picked row in a setting menu', () => {
  it('is checked and carries a check mark; the others are not', () => {
    render(
      <Picker
        icon={null}
        label="Auto-approve"
        testid="auto-approve-picker"
        current="on"
        asleep
        options={[
          { value: 'on', label: 'Auto-approve on' },
          { value: 'off', label: 'Auto-approve off' },
        ]}
        onPick={vi.fn()}
        defaultValue="on"
        onDefault={vi.fn()}
      />,
    );
    open('auto-approve-picker');
    const [picked, other] = screen.getAllByTestId('auto-approve-picker-option');
    expect(picked).toHaveAttribute('aria-checked', 'true');
    expect(within(picked!).getByTestId('auto-approve-picker-picked-mark')).toBeVisible();
    expect(other).toHaveAttribute('aria-checked', 'false');
    expect(within(other!).queryByTestId('auto-approve-picker-picked-mark')).toBeNull();
  });
});

describe('the Workers menu', () => {
  const props = { sessionId: 's1', accounts: {}, providers: [], asleep: true, onError: vi.fn() };

  it('shows worker model and effort when no workers are chosen, unavailable until one is', () => {
    render(<WorkersPicker {...props} choice={null} />);
    open('workers-picker');
    const effort = screen.getByTestId('workers-effort-picker');
    expect(effort).toHaveAttribute('data-disabled');
    expect(screen.getByTestId('workers-model-picker')).toHaveAttribute('data-disabled');
  });

  it('lets the worker effort be changed once workers are chosen', () => {
    render(<WorkersPicker {...props} choice={{ provider: 'claude', profileId: null }} />);
    open('workers-picker');
    expect(screen.getByTestId('workers-effort-picker')).not.toHaveAttribute('data-disabled');
  });
});
