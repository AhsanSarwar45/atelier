import { render, screen } from '@testing-library/react';
import { describe, expect, it, vi } from 'vitest';

import { foldAll } from '@/workbench/fold';
import { NOTHING_KNOWN, type PlanUsage } from '@/workbench/plan-usage';
import type { WbpEvent } from '@/workbench/protocol';
import { drawnRows } from '@/workbench/system-messages';
import { SystemMessageLine } from '@/workbench/transcript-rows';
import { PlanChip, UsageView } from '@/workbench/usage-view';

const { held } = vi.hoisted(() => ({ held: { usage: null as unknown } }));
vi.mock('@/lib/api', () => ({ request: vi.fn(async () => ({ ok: true, json: async () => held.usage })) }));
vi.mock('@/workbench/live', () => ({ useChatNames: () => new Map(), usePlanUsage: () => held.usage }));

const prepaid = (...balances: PlanUsage['balances']): PlanUsage => ({ ...NOTHING_KNOWN, available: true, balances });

function chips(usage: PlanUsage) {
  const { unmount } = render(<PlanChip usage={usage} onOpen={() => {}} />);
  const drawn = screen.queryAllByTestId('plan-chip').map((chip) => [chip.textContent, chip.getAttribute('data-severity')]);
  unmount();
  return drawn;
}

describe('an account that is paid in advance', () => {
  it('shows what is left in the chat header', () => {
    expect(chips(prepaid({ left: 12.5, currency: 'USD' }))).toEqual([['$12.50', 'normal']]);
    expect(chips(prepaid({ left: 80, currency: 'CNY' }, { left: 1, currency: 'USD' }))).toEqual([['CN¥80.00', 'normal'], ['$1.00', 'normal']]);
  });

  it('shows an empty balance as one, and an unknown one not at all', () => {
    expect(chips(prepaid({ left: 0, currency: 'USD' }))).toEqual([['$0.00', 'critical']]);
    expect(chips({ ...NOTHING_KNOWN })).toEqual([]);
  });

  it('shows the balance in the usage view, and no limits', () => {
    held.usage = prepaid({ left: 12.5, currency: 'USD' });
    render(<UsageView provider="made-up" onClose={() => {}} />);
    expect(screen.getByTestId('usage-balance')).toHaveTextContent('Balance');
    expect(screen.getByTestId('usage-balance')).toHaveTextContent('$12.50');
    expect(screen.queryByText('Plan usage unavailable')).toBeNull();
    expect(screen.queryByRole('link')).toBeNull();
  });

  it('links to the page that adds to the balance', () => {
    held.usage = { ...prepaid({ left: 0, currency: 'USD' }), topUp: 'https://platform.example.com/top_up' };
    render(<UsageView provider="made-up" onClose={() => {}} />);
    expect(screen.getByRole('link', { name: 'Top up' })).toHaveAttribute('href', 'https://platform.example.com/top_up');
  });

  it('says in the chat that the balance is empty, with a link to add to it', () => {
    const event = {
      seq: 1, sessionId: 'chat', at: '2026-12-30T00:00:00Z', type: 'provider.message',
      signal: {
        id: 'condition:insufficient_balance', kind: 'insufficient_balance', phase: 'active', scope: 'account', severity: 'blocking',
        detail: 'Insufficient Balance', action: { label: 'Top up', href: 'https://platform.example.com/top_up' },
      },
    } as WbpEvent;
    for (const row of drawnRows(foldAll([event]).items)) {
      if (row.row === 'machine') render(<SystemMessageLine row={row} />);
    }
    expect(screen.getByTestId('note-row')).toHaveTextContent('Insufficient balance');
    expect(screen.getByRole('link', { name: 'Top up' })).toHaveAttribute('href', 'https://platform.example.com/top_up');
  });
});
