/**
 * The watcher tray (docs/designs/watchers-and-topics.md §5): the notes that
 * wait for a chat, each with Dismiss and a reason box.
 */
import { cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';

import { WatcherTray, type TrayNote } from '@/workbench/watcher-tray';

afterEach(cleanup);

const NOTES: TrayNote[] = [
  { id: 4, watcher: 'Verification guard', text: 'The timing compares the build against itself.', quote: 'walk-pass lines: 0', about: 'tiles' },
  { id: 5, watcher: 'Redundancy guard', text: 'Entry #2 already tried a HashMap.', quote: null, about: null },
];

it('shows each waiting note with the watcher that raised it', () => {
  render(<WatcherTray notes={NOTES} onDismiss={vi.fn()} />);
  const first = screen.getByRole('listitem', { name: 'Verification guard' });
  expect(within(first).getByText('The timing compares the build against itself.')).toBeTruthy();
  expect(within(first).getByText('walk-pass lines: 0')).toBeTruthy();
  expect(screen.getAllByRole('listitem')).toHaveLength(2);
});

it('dismisses a note with the reason typed for it', () => {
  const onDismiss = vi.fn();
  render(<WatcherTray notes={NOTES} onDismiss={onDismiss} />);
  const first = screen.getByRole('listitem', { name: 'Verification guard' });
  fireEvent.click(within(first).getByRole('button', { name: 'Dismiss' }));
  const reason = within(first).getByRole('textbox', { name: 'Reason' });
  fireEvent.change(reason, { target: { value: 'The patch did apply.' } });
  fireEvent.click(within(first).getByRole('button', { name: 'Dismiss note' }));
  expect(onDismiss).toHaveBeenCalledWith(4, 'The patch did apply.');
});

it('does not dismiss a note without a reason', () => {
  const onDismiss = vi.fn();
  render(<WatcherTray notes={NOTES} onDismiss={onDismiss} />);
  const first = screen.getByRole('listitem', { name: 'Verification guard' });
  fireEvent.click(within(first).getByRole('button', { name: 'Dismiss' }));
  const confirm = within(first).getByRole('button', { name: 'Dismiss note' }) as HTMLButtonElement;
  expect(confirm.disabled).toBe(true);
  fireEvent.click(confirm);
  expect(onDismiss).not.toHaveBeenCalled();
});

it('shows nothing when no note waits', () => {
  const { container } = render(<WatcherTray notes={[]} onDismiss={vi.fn()} />);
  expect(container.textContent).toBe('');
});
