/**
 * A command row can name a provider's own program, in the words that provider's
 * adapter sends with the list of providers. A row drawn before the list arrived
 * is drawn again when it does.
 */
import { act, render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';

import { providerList, setProviderList } from '@/workbench/provider-list';
import { ToolRow } from '@/workbench/transcript-rows';
import type { TranscriptItem } from '@/workbench/use-session';

vi.mock('@/workbench/use-session', async (real) => ({
  ...(await real<typeof import('@/workbench/use-session')>()),
  sendCommand: () => new Promise(() => {}),
}));

const command = (line: string): Extract<TranscriptItem, { kind: 'tool' }> => ({
  kind: 'tool', id: 't1', name: 'Bash', title: line, status: 'ok', seconds: 0, summary: null,
  parentId: null, diff: null, input: { command: line }, output: null,
});

it('rewords the row when the list of providers arrives', () => {
  const known = providerList();
  setProviderList({ ...known, programs: [] });
  render(<ToolRow item={command('madeup serve')} nested={false} />);
  const row = screen.getByTestId('tool-row');
  expect(row).not.toHaveTextContent('Started the Made-up server');

  act(() => {
    setProviderList({
      ...known,
      programs: [{ program: 'madeup', name: 'Made-up', kind: 'run', says: [{ with: ['serve'], said: 'Started the Made-up server' }] }],
    });
  });
  expect(row).toHaveTextContent('Started the Made-up server');
});
