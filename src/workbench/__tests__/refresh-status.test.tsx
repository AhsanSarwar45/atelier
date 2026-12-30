import { act, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

import { REFRESH_STATUS_DELAY_MS, RefreshStatus } from '@/workbench/refresh-status';

beforeEach(() => { vi.useFakeTimers(); });
afterEach(() => { vi.useRealTimers(); });

it('announces a refresh only when it takes a while, and each one afresh', () => {
  const status = (active: boolean) => <RefreshStatus active={active}>Catching up…</RefreshStatus>;
  const view = render(status(true));
  act(() => { vi.advanceTimersByTime(REFRESH_STATUS_DELAY_MS - 1); });
  expect(screen.queryByRole('status')).toBeNull();
  act(() => { vi.advanceTimersByTime(1); });
  expect(screen.getByRole('status').textContent).toContain('Catching up…');

  view.rerender(status(false));
  expect(screen.queryByRole('status')).toBeNull();
  view.rerender(status(true));
  expect(screen.queryByRole('status')).toBeNull();
});
