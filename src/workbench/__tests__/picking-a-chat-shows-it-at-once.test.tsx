/**
 * Next applies a changed address as a transition, so the screen heard which
 * chat was open only once the whole of it had been rendered, and until then a
 * click showed nothing.
 */
import { act, fireEvent, render, screen } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

vi.mock('next/navigation', () => ({
  useRouter: () => ({ push: () => {}, replace: () => {}, refresh: () => {} }),
  useSearchParams: () => new URLSearchParams(),
}));

vi.mock('@/workbench/use-session', async (real) => {
  const actual = await real<typeof import('@/workbench/use-session')>();
  const { EMPTY } = await import('@/workbench/fold');
  return {
    ...actual,
    sendCommand: vi.fn(async () => ({})),
    useSession: () => ({
      ...EMPTY,
      loading: false,
      catchingUp: false,
      snapshotSeq: 1,
      loadOlder: null,
    }),
    useSessionFacts: () => null,
    useSessionFactsRead: () => null,
  };
});

vi.mock('@/workbench/live', () => ({
  useChatNames: () => new Map(),
  useHeardFromOutside: () => 0,
  useExternalSessionsStale: () => false,
  useExternalSessionMap: () => new Map(),
  useLiveSessions: () => [],
  useLiveSessionWhere: () => undefined,
  usePlanUsage: () => ({ available: false, plan: null, session: null, week: null, opus: null, at: null }),
  useStoppedLevel: () => null,
  useRunningElsewhere: () => new Set<string>(),
  useRunningSaidAt: () => null,
}));

vi.mock('@/workbench/chat-sidebar', () => ({ ChatSidebar: ({ onOpen }: { onOpen: (id: string) => void }) => <button onClick={() => onOpen('chat-b')}>Open B</button>,
}));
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

const tab = (id: string) => <ChatTab projectId="p1" projectPath="/home/me/project" openSessionId={id} />;
const shown = () => screen.getByTestId('chat-tab').getAttribute('data-session-id');

describe('picking a chat from the list', () => {
  beforeEach(() => window.history.replaceState(null, '', '/project?id=p1&tab=chat&chat=chat-a'));

  it('shows it before the address comes back, and follows the address after', async () => {
    const { rerender } = render(tab('chat-a'));
    await act(async () => {});
    expect(shown()).toBe('chat-a');

    fireEvent.click(screen.getByText('Open B'));
    expect(shown()).toBe('chat-b');
    expect(new URLSearchParams(window.location.search).get('chat')).toBe('chat-b');

    rerender(tab('chat-b'));
    expect(shown()).toBe('chat-b');
    // Back, or a link from elsewhere.
    window.history.replaceState(null, '', '/project?id=p1&tab=chat&chat=chat-a');
    rerender(tab('chat-a'));
    expect(shown()).toBe('chat-a');
    await act(async () => {});
  });
});
