/**
 * A new chat's agent names its model once it has started, and the list of
 * models can be there sooner. A message sent in between is sent, unless the
 * agent cannot start without a model.
 */
import { act, fireEvent, render, screen } from '@testing-library/react';
import { beforeEach, expect, it, vi } from 'vitest';

const { sent, provider } = vi.hoisted(() => ({ sent: vi.fn(), provider: { current: '' } }));

vi.mock('next/navigation', () => ({
  useRouter: () => ({ push: () => {}, replace: () => {}, refresh: () => {} }),
  useSearchParams: () => new URLSearchParams(),
}));

vi.mock('@/workbench/use-session', async (real) => {
  const actual = await real<typeof import('@/workbench/use-session')>();
  const { EMPTY } = await import('@/workbench/fold');
  const menu = { ...EMPTY.menu, models: [{ value: 'model-a', displayName: 'Model A' }] };
  const facts = () => ({ provider: provider.current }) as never;
  return {
    ...actual,
    sendCommand: sent,
    useSession: () => ({ ...EMPTY, menu, state: 'idle', model: null, loadOlder: null }),
    useSessionFacts: facts,
    useSessionFactsRead: () => ({ facts: facts() }),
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

const messages = () => sent.mock.calls.map(([command]) => command).filter((command) => command.type === 'prompt.send');

async function sendIn(chatOf: string) {
  provider.current = chatOf;
  render(<ChatTab projectId="p1" projectPath="/home/me/project" openSessionId="s1" />);
  await act(async () => {});
  fireEvent.change(screen.getByTestId('composer'), { target: { value: 'hello' } });
  await act(async () => void fireEvent.keyDown(screen.getByTestId('composer'), { key: 'Enter' }));
}

beforeEach(() => {
  localStorage.clear();
  sent.mockReset();
  sent.mockResolvedValue({});
  vi.stubGlobal('fetch', vi.fn(async () => ({ ok: true, json: async () => [] }) as unknown as Response));
});

it.each(['claude', 'codex', 'antigravity', 'deepseek'])('is sent in a %s chat', async (chatOf) => {
  await sendIn(chatOf);
  expect(messages()).toMatchObject([{ sessionId: 's1', text: 'hello' }]);
  expect(screen.queryByTestId('send-error')).toBeNull();
});

it('is kept in the box where the agent cannot start without one', async () => {
  await sendIn('local');
  expect(messages()).toEqual([]);
  expect(screen.getByTestId('composer')).toHaveValue('hello');
});
