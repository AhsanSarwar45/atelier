import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

import { PHONE_SCREEN } from '@/lib/screen-width';
import { ActiveGuidance } from '@/workbench/active-guidance';
import { MemoryBadge } from '@/workbench/memory-badge';
import { NOTHING_KNOWN } from '@/workbench/plan-usage';
import { ContextChip } from '@/workbench/token-view';
import { PlanChip } from '@/workbench/usage-view';
import { WorktreeBadge } from '@/workbench/worktree-badge';

function badges(phone = false) {
  vi.stubGlobal('matchMedia', (media: string) => ({
    matches: phone && media === PHONE_SCREEN, addEventListener() {}, removeEventListener() {},
  }));
  render(<>
    <ActiveGuidance snapshot={{ revision: 'r1', items: [
      { id: 'rules', name: 'Team rules', kind: 'instruction', source: 'global', state: 'available' },
    ] }} />
    <MemoryBadge />
    <WorktreeBadge sessionId="review" projectPath="/project" cwd="/project">
      <button type="button">Project folder</button>
    </WorktreeBadge>
  </>);
}

beforeEach(() => {
  vi.stubGlobal('fetch', async (url: string) => {
    if (url.includes('/memory')) return Response.json({
      totalBytes: 200 * 1024 ** 2, swapBytes: 0, metric: 'usedPssWithSwap',
      processCount: 1, chats: [], processDetails: [],
    });
    return Response.json({ trees: [{ name: 'main', path: '/project', isMain: true, chats: [] }] });
  });
  // Give the positioning engine enough space below the header.
  vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockReturnValue(900);
  vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockReturnValue(1440);
  vi.spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(function (this: Element) {
    if (this.tagName === 'BUTTON') return new DOMRect(360, 80, 90, 24);
    return new DOMRect(0, 0, 1440, 900);
  });
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

it.each([
  ['Loaded context', 'guidance-popover'],
  [/Atelier RAM usage/, 'memory-popup'],
  ['Project folder', 'worktree-popup'],
] as const)('opens %s below the desktop badge', async (name, id) => {
  badges();
  await waitFor(() => expect(screen.getByRole('button', { name })).toHaveAttribute('aria-haspopup', 'dialog'));
  const button = screen.getByRole('button', { name });
  fireEvent.click(button);
  const popup = await screen.findByTestId(id);
  expect(button).toHaveAttribute('aria-expanded', 'true');
  expect(popup.closest('[data-side]')?.getAttribute('data-side'), 'missing desktop badge anchor').toBe('bottom');
});

it('identifies the context badge and each usage badge as a popup trigger', () => {
  const balances = [{ left: 80, currency: 'CNY' }, { left: 1, currency: 'USD' }];
  render(<>
    <ContextChip used={100} window={300} onOpen={() => {}} />
    <PlanChip usage={{ ...NOTHING_KNOWN, available: true, balances }} onOpen={() => {}} />
  </>);
  const triggers = screen.getAllByRole('button');
  expect(triggers).toHaveLength(3);
  expect(triggers.map(button => button.getAttribute('aria-haspopup')), 'missing usage popup triggers')
    .toEqual(['dialog', 'dialog', 'dialog']);
});

it('restores focus to the exact badge after Escape', async () => {
  badges();
  const button = screen.getByRole('button', { name: 'Loaded context' });
  button.focus();
  fireEvent.click(button);
  const popup = await screen.findByTestId('guidance-popover');
  fireEvent.keyDown(popup, { key: 'Escape' });
  await waitFor(() => expect(button).toHaveFocus());
  expect(button).toHaveAttribute('aria-expanded', 'false');
});

it('keeps the phone dialog and its Close button', async () => {
  badges(true);
  fireEvent.click(screen.getByRole('button', { name: 'Loaded context' }));
  const dialog = await screen.findByRole('dialog', { name: 'Loaded context' });
  expect(dialog.closest('[data-side]')).toBeNull();
  fireEvent.click(within(dialog).getByRole('button', { name: 'Close' }));
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
});
