/**
 * A line Atelier left waiting on its own (a ledger summary, a worker's
 * report) is shown in the queue by who sent it, not by its raw text, which is
 * mostly blocks meant for the agent and drew as "Ledger" and "…".
 */
import { render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';

import type { QueuedMessage } from '@/workbench/protocol';
import { QueuedMessages } from '@/workbench/queued-messages';

function waiting(text: string, from?: QueuedMessage['from']): QueuedMessage {
  return { id: text.slice(0, 8), sessionId: 's', text, images: [], parts: null, queuedAt: '2026-12-01T00:00:00.000Z', from };
}

describe('the queue', () => {
  it('shows a line Atelier sent by its label and the reader’s own by its text', () => {
    const ledger = waiting('Ledger summary: tiles, 2 entries\n\n<atelier_ledger>\n## Ledger: Tiles\n</atelier_ledger>', {
      kind: 'ledger',
      label: 'Ledger summary: tiles, 2 entries',
    });
    const own = waiting('Also check the phone layout');
    render(<QueuedMessages messages={[ledger, own]} working onPush={() => {}} onEdit={() => {}} onDrop={() => {}} busyId={null} />);
    const shown = screen.getAllByTestId('queued-message-text').map((p) => p.textContent);
    expect(shown).toEqual(['Ledger summary: tiles, 2 entries', 'Also check the phone layout']);
  });
});
