/**
 * Each account gets its own stop level: a switch and a slider, with its live usage drawn against the level. Every change saves
 * the whole map back and keeps the auto-resume choice.
 */
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { LimitSettings } from '@/workbench/limit-settings';
import { NOTHING_KNOWN, type PlanUsage } from '@/workbench/plan-usage';

const limitSettings = vi.fn();
const saveLimitSettings = vi.fn();
const request = vi.fn(async () => new Response('{}'));
vi.mock('@/lib/api', async (real) => ({
  ...(await real<typeof import('@/lib/api')>()),
  limitSettings: () => limitSettings(),
  saveLimitSettings: (settings: unknown) => saveLimitSettings(settings),
  request: (...args: unknown[]) => request(...(args as [])),
}));
vi.mock('@/workbench/agent-choice', async (real) => ({
  ...(await real<typeof import('@/workbench/agent-choice')>()),
  useAccounts: () => ({
    claude: [
      { id: 'system', provider: 'claude', name: 'This computer', system: true },
      { id: 'work', provider: 'claude', name: 'Work', system: false },
    ],
    codex: [{ id: 'system', provider: 'codex', name: 'This computer', system: true }],
  }),
}));
const readings: Record<string, PlanUsage> = {};
vi.mock('@/workbench/live', async (real) => ({
  ...(await real<typeof import('@/workbench/live')>()),
  usePlanUsage: (provider: string, profile?: string | null) => readings[`${provider}/${profile ?? 'system'}`] ?? NOTHING_KNOWN,
}));

function reading(session: number, week: number): PlanUsage {
  const window = (key: string, label: string, percent: number) => ({
    key,
    label,
    percent,
    resetsAt: null,
    severity: 'normal' as const,
  });
  return { ...NOTHING_KNOWN, available: true, session: window('session', '5-hour', session), week: window('week', 'Week', week) };
}

afterEach(() => {
  limitSettings.mockReset();
  saveLimitSettings.mockReset();
  request.mockClear();
  for (const key of Object.keys(readings)) delete readings[key];
});

const echo = async (settings: { autoResume: boolean; stopAt: Record<string, number> }) => ({ ...settings, stopped: [] });

describe('a stop level for each account', () => {
  it('lists every account, on with its level where the server says', async () => {
    limitSettings.mockResolvedValue({ autoResume: false, stopAt: { 'claude/work': 90 }, stopped: [] });
    render(<LimitSettings />);
    expect(await screen.findByTestId('limit-stop-claude/work')).toHaveAttribute('aria-checked', 'true');
    expect(screen.getByTestId('limit-stop-claude/system')).toHaveAttribute('aria-checked', 'false');
    expect(screen.getByTestId('limit-stop-codex/system')).toHaveAttribute('aria-checked', 'false');
    expect(screen.getByTestId('limit-stop-level-claude/work')).toHaveValue('90');
    expect(screen.getByTestId('limit-stop-value-claude/work')).toHaveTextContent('90%');
    expect(screen.getByTestId('limit-stop-status-claude/work')).toHaveTextContent('Stops at 90%');
    expect(screen.queryByTestId('limit-stop-level-claude/system')).toBeNull();
  });

  it('switching an account on stops it at 100% and keeps the resume choice', async () => {
    limitSettings.mockResolvedValue({ autoResume: true, stopAt: { 'claude/work': 90 }, stopped: [] });
    saveLimitSettings.mockImplementation(echo);
    render(<LimitSettings />);
    const codex = await screen.findByTestId('limit-stop-codex/system');
    fireEvent.click(codex);
    await waitFor(() => expect(codex).toHaveAttribute('aria-checked', 'true'));
    expect(saveLimitSettings).toHaveBeenCalledWith({ autoResume: true, stopAt: { 'claude/work': 90, 'codex/system': 100 } });
  });

  it('switching an account off removes its level', async () => {
    limitSettings.mockResolvedValue({ autoResume: false, stopAt: { 'claude/work': 90, 'codex/system': 100 }, stopped: [] });
    saveLimitSettings.mockImplementation(echo);
    render(<LimitSettings />);
    const work = await screen.findByTestId('limit-stop-claude/work');
    fireEvent.click(work);
    await waitFor(() => expect(work).toHaveAttribute('aria-checked', 'false'));
    expect(saveLimitSettings).toHaveBeenCalledWith({ autoResume: false, stopAt: { 'codex/system': 100 } });
  });

  it('sliding saves the level once the slider rests', async () => {
    limitSettings.mockResolvedValue({ autoResume: false, stopAt: { 'claude/work': 100 }, stopped: [] });
    saveLimitSettings.mockImplementation(echo);
    render(<LimitSettings />);
    const slider = await screen.findByTestId('limit-stop-level-claude/work');
    for (const value of ['96', '91', '87']) fireEvent.change(slider, { target: { value } });
    expect(screen.getByTestId('limit-stop-value-claude/work')).toHaveTextContent('87%');
    await waitFor(() => expect(saveLimitSettings).toHaveBeenCalledWith({ autoResume: false, stopAt: { 'claude/work': 87 } }));
    expect(saveLimitSettings).toHaveBeenCalledTimes(1);
    expect(slider).toHaveAttribute('min', '10');
    expect(slider).toHaveAttribute('max', '100');
  });

  it('draws the live usage against the level and asks for a reading', async () => {
    readings['claude/work'] = reading(42, 85);
    limitSettings.mockResolvedValue({ autoResume: false, stopAt: { 'claude/work': 90 }, stopped: [] });
    render(<LimitSettings />);
    const account = await screen.findByTestId('limit-stop-account-claude/work');
    const windows = within(account).getAllByTestId('limit-stop-window');
    expect(windows.map((w) => [w.dataset.window, w.dataset.percent, w.dataset.level])).toEqual([
      ['session', '42', '90'],
      ['week', '85', '90'],
    ]);
    expect(within(account).getAllByTestId('limit-stop-marker')[0]).toHaveStyle({ left: '90%' });
    expect(screen.getByTestId('limit-stop-status-claude/work')).toHaveTextContent('Near 90%');
    expect(request).toHaveBeenCalledWith('/api/workbench/usage?provider=claude&profile=work');
  });

  it('says when an account is stopped', async () => {
    limitSettings.mockResolvedValue({ autoResume: false, stopAt: { 'claude/work': 95 }, stopped: ['claude/work'] });
    render(<LimitSettings />);
    const status = await screen.findByTestId('limit-stop-status-claude/work');
    expect(status).toHaveTextContent('Stopped');
    expect(status).toHaveAttribute('data-status', 'stopped');
    await act(async () => {});
  });
});
