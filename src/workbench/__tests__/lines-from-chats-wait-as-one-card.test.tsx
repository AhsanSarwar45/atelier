/**
 * Lines other chats and Atelier left waiting next to each other show as one
 * card, as they go to the agent as one message when the turn ends. The card
 * unfolds to each line, which keeps its own actions, and the user's own
 * waiting message stays a card of its own.
 */
import { fireEvent, render, screen, within } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';

import type { QueuedMessage } from '@/workbench/protocol';
import { QueuedMessages } from '@/workbench/queued-messages';

let next = 0;
function waiting(text: string, from?: QueuedMessage['from']): QueuedMessage {
  next += 1;
  return { id: `q-${next}`, sessionId: 's', text, images: [], parts: null, queuedAt: '2026-12-01T00:00:00.000Z', from };
}

const fromChat = { kind: 'chat', label: 'Message from chat "Corsetta"' };
const report = { kind: 'worker', label: 'Worker "tiles" finished' };

function draw(onDrop = vi.fn()) {
  const lines = [
    ...Array.from({ length: 6 }, (_, n) => waiting(`chat says ${n}`, fromChat)),
    waiting('tiles report', report),
    waiting('Also check the phone layout'),
  ];
  render(<QueuedMessages messages={lines} working onPush={() => {}} onEdit={() => {}} onDrop={onDrop} busyId={null} />);
  return { lines, onDrop };
}

describe('lines from other chats in the queue', () => {
  it('wait as one card that names them, next to the user’s own message', () => {
    draw();
    const cards = screen.getAllByTestId('queued-message');
    expect(cards).toHaveLength(2);
    expect(within(cards[0]).getByTestId('queued-message-standing')).toHaveTextContent('Up next');
    expect(within(cards[0]).getByTestId('queued-message-text')).toHaveTextContent(
      '7 messages: Message from chat "Corsetta" (×6), Worker "tiles" finished',
    );
    expect(within(cards[1]).getByTestId('queued-message-text')).toHaveTextContent('Also check the phone layout');
    expect(within(cards[1]).getByTestId('queued-message-standing')).toHaveTextContent('Queued · #2');
  });

  it('unfold to each line, each with its own delete', () => {
    const { lines, onDrop } = draw();
    fireEvent.click(screen.getByRole('button', { name: 'Show the 7 messages' }));
    const parts = screen.getAllByTestId('queued-message-part');
    expect(parts).toHaveLength(7);
    fireEvent.click(within(parts[6]).getByRole('button', { name: 'Delete queued message' }));
    expect(onDrop).toHaveBeenCalledWith(lines[6]);
  });

  it('are deleted together from the card', () => {
    const { lines, onDrop } = draw();
    fireEvent.click(screen.getByRole('button', { name: 'Delete the 7 messages' }));
    expect(onDrop.mock.calls.map(([line]) => line)).toEqual(lines.slice(0, 7));
  });
});
