/**
 * Topic chips in the chat header (docs/designs/watchers-and-topics.md §9):
 * one chip per topic the chat is attached to; a click opens that ledger.
 */
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';

import { TopicChips } from '@/workbench/topic-chips';

afterEach(cleanup);

it('shows a chip for each topic and opens its ledger on click', () => {
  const onOpen = vi.fn();
  render(<TopicChips topics={[{ slug: 'tiles', name: 'Tile lookup speed' }, { slug: 'uploads', name: 'Upload time' }]} onOpen={onOpen} />);
  expect(screen.getAllByRole('button')).toHaveLength(2);
  fireEvent.click(screen.getByRole('button', { name: 'Open the Upload time ledger' }));
  expect(onOpen).toHaveBeenCalledWith('uploads');
});

it('shows nothing for a chat with no topic', () => {
  const { container } = render(<TopicChips topics={[]} onOpen={vi.fn()} />);
  expect(container.textContent).toBe('');
});

it('keeps a long topic name to one truncated line', () => {
  const name = 'A very long topic name '.repeat(10).trim();
  render(<TopicChips topics={[{ slug: 'long', name }]} onOpen={vi.fn()} />);
  expect(screen.getByRole('button', { name: `Open the ${name} ledger` }).querySelector('[data-truncate]')).not.toBeNull();
});
