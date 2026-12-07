/**
 * The message box's Where to work chip, shown while a message starts with
 * @task: it picks where the task is worked on and the choice is sent with
 * the message.
 */
import { EditorView } from '@codemirror/view';
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { beforeEach, describe, expect, it, vi } from 'vitest';

const { answering, worktrees } = vi.hoisted(() => ({ answering: vi.fn(), worktrees: vi.fn() }));

vi.mock('@/lib/api', async (original) => {
  const real = await original<typeof import('@/lib/api')>();
  return { ...real, tasks: { ...real.tasks, worktrees: (...args: unknown[]) => worktrees(...args) } };
});

vi.mock('next/navigation', () => ({
  useRouter: () => ({ push: () => {}, replace: () => {}, refresh: () => {} }),
  useSearchParams: () => new URLSearchParams(),
}));

vi.mock('@/workbench/use-session', async (real) => {
  const actual = await real<typeof import('@/workbench/use-session')>();
  const { EMPTY } = await import('@/workbench/fold');
  return {
    ...actual,
    sendCommand: answering,
    useSession: () => ({ ...EMPTY, state: 'idle' as const, stateLabel: 'Idle', loadOlder: null }),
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

vi.mock('@/workbench/chat-sidebar', () => ({ ChatSidebar: () => null }));
vi.mock('@/workbench/chat-right-rail', () => ({
  ChatRightRail: () => null,
  useLeftRail: (): [boolean, () => void] => [true, () => {}],
  useRightRail: (): [boolean, () => void] => [false, () => {}],
  useGitPanel: (): [boolean, () => void] => [false, () => {}],
  useGitDiff: () => ({ diffOpen: false, flipDiff: () => {} }),
}));
// Every file the line names is on disk, so each is drawn as a badge.
vi.mock('@/workbench/paths-on-disk', () => ({
  usePathsOnDisk: () => ({ real: () => true, home: '/home/me', ask: () => {} }),
  knownReal: () => {},
}));
vi.mock('@/workbench/known-cards', () => ({
  useKnownCards: () => new Set<string>(),
  useKnownCardStatuses: () => new Map<string, string>(),
}));

const { default: ChatTab } = await import('@/workbench/chat-tab');

const MAIN = '/home/me/project';
const BADGE = '/home/me/project/worktrees/fix-badge';
const trees = (here: string) => [
  { path: MAIN, name: 'project', branch: 'main', isMain: true, dirty: false, bytes: 0, chats: here === MAIN ? [{ sessionId: 's1', title: 'T', state: 'idle' }] : [] },
  { path: BADGE, name: 'fix-badge', branch: 'fix/badge', isMain: false, dirty: false, bytes: 0, chats: here === BADGE ? [{ sessionId: 's1', title: 'T', state: 'idle' }] : [] },
];

beforeEach(() => {
  answering.mockReset();
  answering.mockImplementation(async () => ({ messageId: 'm1' }));
  worktrees.mockReset();
  localStorage.clear();
  vi.stubGlobal('WebSocket', class {
    onmessage: ((e: { data: string }) => void) | null = null;
    onerror: (() => void) | null = null;
    close(): void {}
  });
  vi.stubGlobal('fetch', vi.fn(async () => ({ ok: true, json: async () => [] }) as unknown as Response));
});

/** Writes `line` into the chat's message box and returns the editor. */
async function write(line: string) {
  const { container } = render(<ChatTab projectId="p1" projectPath={MAIN} openSessionId="s1" />);
  await act(async () => {});
  const editor = EditorView.findFromDOM(container.querySelector('.cm-editor') as HTMLElement)!;
  await act(async () => { editor.dispatch({ changes: { from: 0, insert: line } }); });
  return editor;
}

async function send(editor: EditorView) {
  await act(async () => { fireEvent.keyDown(editor.contentDOM, { key: 'Enter' }); });
  const sent = answering.mock.calls.map(([c]) => c).find((c: { type: string }) => c.type === 'prompt.send');
  expect(sent, 'the chat sent a prompt').toBeTruthy();
  return sent as { text: string; workIn?: unknown };
}

describe('where an @task message is worked on', () => {
  it('from the project folder, @task goes to a new worktree by default', async () => {
    worktrees.mockResolvedValue(trees(MAIN));
    const editor = await write('@task fix the export order');
    const chip = await screen.findByRole('button', { name: /^Where to work/ });
    expect(chip).toHaveTextContent('New worktree');
    const sent = await send(editor);
    expect(sent.workIn).toEqual({ new: true });
  });

  it('an existing worktree picked from the chip is sent with the message', async () => {
    worktrees.mockResolvedValue(trees(MAIN));
    const editor = await write('@task fix the export order');
    const chip = await screen.findByRole('button', { name: /^Where to work/ });
    chip.focus();
    await act(async () => { fireEvent.keyDown(chip, { key: 'Enter' }); });
    const menu = await screen.findByRole('menu');
    await act(async () => { fireEvent.click(within(menu).getByRole('menuitemradio', { name: /fix-badge/ })); });
    await waitFor(() => expect(screen.getByRole('button', { name: /^Where to work/ })).toHaveTextContent('fix-badge'));
    const sent = await send(editor);
    expect(sent.workIn).toEqual({ path: BADGE });
  });

  it('in a worktree, @task stays there by default', async () => {
    worktrees.mockResolvedValue(trees(BADGE));
    const editor = await write('@task fix the export order');
    const chip = await screen.findByRole('button', { name: /^Where to work/ });
    expect(chip).toHaveTextContent('fix-badge');
    const sent = await send(editor);
    expect(sent.workIn).toBeUndefined();
  });

  it('a message without @task shows no chip and sends no place', async () => {
    worktrees.mockResolvedValue(trees(MAIN));
    const editor = await write('fix the export order');
    await act(async () => {});
    expect(screen.queryByRole('button', { name: /^Where to work/ })).toBeNull();
    const sent = await send(editor);
    expect(sent.workIn).toBeUndefined();
  });
});
