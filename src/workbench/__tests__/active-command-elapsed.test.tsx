/**
 * The elapsed clock beside an active command (such as Compacting) must show
 * real elapsed time (`now - startedAt`) and never reset to 0s when switching
 * away from a chat and back.
 */
import { act, cleanup, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { chatState } from '@/workbench/chat-state';
import { EMPTY, foldAll, reduce, type SessionView } from '@/workbench/fold';
import { countingFrom, type LiveSession } from '@/workbench/live';
import type { WbpEvent } from '@/workbench/protocol';
import { workingLine } from '@/workbench/working-line';

const mockViews = new Map<string, SessionView>();
const mockLives = new Map<string, LiveSession>();

vi.mock('next/navigation', () => ({
  useRouter: () => ({ push: () => {}, replace: () => {}, refresh: () => {} }),
  useSearchParams: () => new URLSearchParams(),
}));

vi.mock('@/workbench/use-session', async (real) => {
  const actual = await real<typeof import('@/workbench/use-session')>();
  return {
    ...actual,
    sendCommand: vi.fn(async () => ({})),
    useSession: (id: string | null) => ({
      ...(id ? (mockViews.get(id) ?? EMPTY) : EMPTY),
      loading: false,
      catchingUp: false,
      snapshotSeq: 1,
      loadOlder: null,
    }),
    useSessionFacts: () => null,
    useSessionFactsRead: () => null,
  };
});

vi.mock('@/workbench/live', async (real) => {
  const actual = await real<typeof import('@/workbench/live')>();
  return {
    ...actual,
    useChatNames: () => new Map(),
    useHeardFromOutside: () => 0,
    useExternalSessionsStale: () => false,
    useExternalSessionMap: () => new Map(),
    useLiveSessions: () => Array.from(mockLives.values()),
    useLiveSessionWhere: (pick: (s: LiveSession) => boolean) => Array.from(mockLives.values()).find(pick),
    usePlanUsage: () => ({ available: false, plan: null, session: null, week: null, opus: null, at: null }),
    useStoppedLevel: () => null,
    useRunningElsewhere: () => new Set<string>(),
    useRunningSaidAt: () => null,
  };
});

vi.mock('@/workbench/chat-sidebar', () => ({ ChatSidebar: () => null }));
vi.mock('@/workbench/chat-right-rail', () => ({
  ChatRightRail: () => null,
  useLeftRail: (): [boolean, () => void] => [true, () => {}],
  useRightRail: (): [boolean, () => void] => [false, () => {}],
  useGitPanel: (): [boolean, () => void] => [false, () => {}],
  useGitDiff: () => ({ diffOpen: false, flipDiff: () => {} }),
}));
vi.mock('@/workbench/paths-on-disk', () => ({
  usePathsOnDisk: () => ({ real: () => false, home: '/home/me', ask: () => {} }),
}));
vi.mock('@/workbench/known-cards', () => ({
  useKnownCards: () => new Set<string>(),
  useKnownCardStatuses: () => new Map<string, string>(),
}));

const { default: ChatTab } = await import('@/workbench/chat-tab');

afterEach(() => {
  cleanup();
  mockViews.clear();
  mockLives.clear();
});

function tab(id: string) {
  return <ChatTab projectId="p1" projectPath="/home/me/project" openSessionId={id} />;
}

describe('active command elapsed time', () => {
  beforeEach(() => window.history.replaceState(null, '', '/project?id=p1&tab=chat&chat=chat-a'));

  it('keeps real elapsed time when switching away from a compacting chat and back', async () => {
    const now = Date.now();
    const turnStartedAt = now - 180_000;
    const compactStartedAt = now - 65_000;

    mockViews.set(
      'chat-a',
      foldAll([
        {
          type: 'session.state',
          sessionId: 'chat-a',
          seq: 1,
          at: new Date(turnStartedAt).toISOString(),
          state: 'thinking',
          label: null,
          detail: null,
        } as WbpEvent,
        {
          type: 'session.state',
          sessionId: 'chat-a',
          seq: 2,
          at: new Date(compactStartedAt).toISOString(),
          state: 'compacting',
          label: null,
          detail: null,
        } as WbpEvent,
      ]),
    );
    mockViews.set(
      'chat-b',
      foldAll([
        {
          type: 'session.state',
          sessionId: 'chat-b',
          seq: 1,
          at: new Date(now - 5_000).toISOString(),
          state: 'idle',
          label: 'Ready',
          detail: null,
        } as WbpEvent,
      ]),
    );
    mockLives.set('chat-a', {
      id: 'chat-a',
      provider: 'claude',
      model: null,
      externalId: null,
      projectId: 'p1',
      projectPath: '/home/me/project',
      cwd: '/home/me/project',
      title: 'Compacting chat',
      state: 'compacting',
      activity: '',
      waitingFor: null,
      busySince: new Date(compactStartedAt).toISOString(),
      lastActiveAt: new Date(compactStartedAt).toISOString(),
      lastSpokeAt: new Date(turnStartedAt).toISOString(),
      startedAt: new Date(turnStartedAt).toISOString(),
    });

    const { rerender } = render(tab('chat-a'));
    await act(async () => {});

    const beforeSwitch = screen.getByTestId('working-line');
    expect(beforeSwitch.textContent).toContain('Compacting');
    expect(Number(beforeSwitch.getAttribute('data-seconds'))).toBeGreaterThanOrEqual(60);

    // Switch to another idle chat, then switch back to the compacting chat.
    window.history.replaceState(null, '', '/project?id=p1&tab=chat&chat=chat-b');
    rerender(tab('chat-b'));
    await act(async () => {});
    expect(screen.queryByTestId('working-line')).toBeNull();

    window.history.replaceState(null, '', '/project?id=p1&tab=chat&chat=chat-a');
    rerender(tab('chat-a'));
    await act(async () => {});

    const afterSwitch = screen.getByTestId('working-line');
    expect(afterSwitch.textContent).toContain('Compacting');
    expect(Number(afterSwitch.getAttribute('data-seconds'))).toBeGreaterThanOrEqual(60);
    expect(Number(afterSwitch.getAttribute('data-turn-seconds'))).toBeGreaterThanOrEqual(175);
  });

  it('does not let a stale running tool override compacting elapsed time', () => {
    const now = 1_787_138_400_000;
    const compactStartedAt = now - 45_000;
    const staleToolStartedAt = now - 300_000;
    const state = chatState({ state: 'compacting', label: '', since: compactStartedAt });
    const line = workingLine({
      busy: true,
      label: '',
      since: compactStartedAt,
      waiting: false,
      thought: 0,
      state,
      running: { title: 'npm test', seconds: 300, startedAt: staleToolStartedAt },
    });

    expect(line?.since).toBe(compactStartedAt);
    expect(line?.reported).toBe(0);
  });

  it('tracks real step and turn start timestamps in fold and live stream', () => {
    const t1 = '2026-08-20T10:00:00.000Z';
    const t2 = '2026-08-20T10:00:20.000Z';
    const t3 = '2026-08-20T10:00:50.000Z';
    const t4 = '2026-08-20T10:01:10.000Z';
    const events: WbpEvent[] = [
      { type: 'session.state', sessionId: 'c1', seq: 1, at: t1, state: 'thinking', label: null, detail: null },
      { type: 'session.state', sessionId: 'c1', seq: 2, at: t2, state: 'running_tool', label: null, detail: 'cargo test' },
      { type: 'session.state', sessionId: 'c1', seq: 3, at: t3, state: 'running_tool', label: null, detail: 'git diff' },
      { type: 'session.state', sessionId: 'c1', seq: 4, at: t4, state: 'compacting', label: null, detail: null },
    ];

    for (const view of [foldAll(events), events.reduce(reduce, EMPTY)]) {
      const timed = view as SessionView & { stateSince?: number | null; turnSince?: number | null };
      expect(timed.stateSince).toBe(Date.parse(t4));
      expect(timed.turnSince).toBe(Date.parse(t1));
    }

    const secondTool = foldAll(events.slice(0, 3)) as SessionView & { stateSince?: number | null; turnSince?: number | null };
    expect(secondTool.stateSince).toBe(Date.parse(t3));
    expect(secondTool.turnSince).toBe(Date.parse(t1));

    // Sidebar/live clock also resets when a different tool starts with label ''.
    const liveSecondTool = countingFrom(
      { state: 'running_tool', activity: '', activityDetail: 'cargo test', busySince: t2 } as Parameters<typeof countingFrom>[0],
      { state: 'running_tool', label: '', detail: 'git diff', at: t3 } as Parameters<typeof countingFrom>[1],
    );
    expect(liveSecondTool).toBe(t3);
  });
});
