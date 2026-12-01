/**
 * A line Atelier left waiting on its own (a ledger summary, a worker's
 * report) is shown in the queue by who sent it, not by its raw text, which is
 * mostly blocks meant for the agent and drew as "Ledger" and "…".
 */
import { render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';

import { HeldMessages } from '@/workbench/held-messages';
import type { HeldMessage } from '@/workbench/protocol';

function waiting(text: string, from?: HeldMessage['from']): HeldMessage {
  return { id: text.slice(0, 8), sessionId: 's', text, images: [], parts: null, heldAt: '2026-12-01T00:00:00.000Z', from };
}

describe('the queue', () => {
  it('shows a line Atelier sent by its label and the reader’s own by its text', () => {
    const ledger = waiting('Ledger summary: tiles, 2 entries\n\n<atelier_ledger>\n## Ledger: Tiles\n</atelier_ledger>', {
      kind: 'ledger',
      label: 'Ledger summary: tiles, 2 entries',
    });
    const own = waiting('Also check the phone layout');
    render(<HeldMessages held={[ledger, own]} working onPush={() => {}} onEdit={() => {}} onDrop={() => {}} busyId={null} />);
    const shown = screen.getAllByTestId('held-message-text').map((p) => p.textContent);
    expect(shown).toEqual(['Ledger summary: tiles, 2 entries', 'Also check the phone layout']);
  });
});
