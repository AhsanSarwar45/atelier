/**
 * Forking a chat, as a screen offers it: from the menu of any message, and from
 * the menu of a chat in the list, with the chat's own provider or another.
 *
 * The providers are the two that only the server's tests know, so nothing here
 * can lean on the name of a real one.
 */
import type { ComponentProps, ComponentType } from 'react';

import { act, cleanup, configure, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import type { TranscriptItem } from '@/workbench/fold';
import type { RestoreRow, SessionState } from '@/workbench/protocol';
import { setProviderList, type ProviderInfo } from '@/workbench/provider-list';

import described from '../../../server/tests/fixtures/made-up/provider.json';

// Loading the whole chat screen takes seconds on a busy machine.
vi.setConfig({ testTimeout: 60_000 });
configure({ asyncUtilTimeout: 10_000 });

const { chat } = vi.hoisted(() => ({
  chat: { items: [] as unknown[], state: 'idle' as string },
}));

vi.mock('next/navigation', () => ({
  useRouter: () => ({ push: () => {}, replace: () => {}, refresh: () => {}, back: () => {} }),
  useSearchParams: () => new URLSearchParams('id=p1&tab=chat&chat=s1'),
}));
vi.mock('@/workbench/use-session', async (real) => {
  const actual = await real<typeof import('@/workbench/use-session')>();
  const { EMPTY } = await import('@/workbench/fold');
  const read = { facts: { provider: 'made-up', profile: 'system' }, at: 0 };
  return {
    ...actual,
    useSession: () => ({ ...EMPTY, state: chat.state as SessionState, items: chat.items as TranscriptItem[], loadOlder: null, loading: false }),
    useSessionFacts: () => read.facts,
    useSessionFactsRead: () => read,
  };
});

const said = (id: string, role: 'user' | 'assistant', text: string, extra: object = {}): TranscriptItem =>
  ({ kind: 'message', id, role, text, images: [], done: true, parentId: null, ...extra }) as TranscriptItem;

const row: RestoreRow = {
  sessionId: 's1',
  externalId: 'provider-session-1',
  provider: 'made-up' as RestoreRow['provider'],
  title: 'Garden plans',
  name: 'Garden plans',
  lastActiveAt: '2026-09-14T10:00:00.000Z',
  state: 'idle',
  origin: 'app',
  projectId: 'p1',
  cwdHint: '/project',
  folder: 'project',
  branch: 'main',
};

let commands: Record<string, unknown>[];
let refusal: string | null;

class FakeStream {
  onmessage: ((event: { data: string }) => void) | null = null;
  onerror: (() => void) | null = null;
  close(): void {}
}

beforeEach(() => {
  localStorage.clear();
  setProviderList({ providers: Object.values(described) as unknown as ProviderInfo[], makers: [], programs: [], read: 'ready' });
  commands = [];
  refusal = null;
  chat.state = 'idle';
  chat.items = [said('ask-1', 'user', 'Plan the garden'), said('reply-1', 'assistant', 'Three beds.')];
  // The transcript draws only the rows its pane has room for, and jsdom has no layout.
  vi.spyOn(HTMLElement.prototype, 'offsetHeight', 'get').mockImplementation(function (this: HTMLElement) {
    return this.hasAttribute('data-index') ? 52 : 520;
  });
  vi.spyOn(HTMLElement.prototype, 'offsetWidth', 'get').mockReturnValue(1000);
  vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockReturnValue(520);
  vi.stubGlobal('WebSocket', FakeStream);
  vi.stubGlobal('matchMedia', (query: string) => ({ matches: false, media: query, addEventListener() {}, removeEventListener() {} }));
  vi.stubGlobal('IntersectionObserver', class {
    observe(): void {}
    unobserve(): void {}
    disconnect(): void {}
  });
  vi.stubGlobal('fetch', vi.fn(async (_url: string, init?: { method?: string; body?: string }) => {
    if (init?.method !== 'POST') return Response.json([row]);
    const command = JSON.parse(init.body ?? '{}') as Record<string, unknown>;
    commands.push(command);
    if (command.type === 'providers.list') return Response.json({ providers: Object.values(described) });
    if (command.type === 'profiles.list') {
      return Response.json({ profiles: [{ id: 'system', provider: command.provider, name: 'This computer', system: true }] });
    }
    if (command.type === 'session.fork') {
      return refusal ? Response.json({ error: refusal }, { status: 400 }) : Response.json({ id: 'forked-1' });
    }
    return Response.json({});
  }));
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const forks = () => commands.filter((command) => command.type === 'session.fork');

/** The chat screen, and every address it goes to. */
async function openChat(): Promise<string[]> {
  const went: string[] = [];
  vi.spyOn(window.history, 'pushState').mockImplementation((_state, _title, url) => void went.push(String(url)));
  const { default: ChatTab } = await import('@/workbench/chat-tab');
  render(<ChatTab projectId="p1" projectPath="/project" openSessionId="s1" />);
  await act(async () => {});
  return went;
}

async function messageMenu(testId: 'user-message' | 'assistant-message') {
  fireEvent.contextMenu(await screen.findByTestId(testId), { clientX: 20, clientY: 20 });
  return within(await screen.findByTestId('message-menu'));
}

describe('from a message', () => {
  it('forks at a reply and opens the new chat', async () => {
    const went = await openChat();
    fireEvent.click((await messageMenu('assistant-message')).getByRole('menuitem', { name: 'Fork in new chat' }));
    await waitFor(() => expect(forks()).toEqual([{ type: 'session.fork', sessionId: 's1', at: 'reply-1' }]));
    await waitFor(() => expect(went.at(-1)).toContain('chat=forked-1'));
  });

  it('puts the user’s own message in the new chat’s message input', async () => {
    chat.items = [said('ask-1', 'user', 'Plan the garden', { images: [{ mime: 'image/png', dataUrl: '', alt: 'bed.png', asset: 'bed.png', at: 0 }] })];
    const went = await openChat();
    fireEvent.click((await messageMenu('user-message')).getByRole('menuitem', { name: 'Fork in new chat' }));
    await waitFor(() => expect(went.at(-1)).toContain('chat=forked-1'));
    expect(forks()).toEqual([{ type: 'session.fork', sessionId: 's1', at: 'ask-1' }]);
    const { readUnsentLine } = await import('@/workbench/drafts');
    expect(readUnsentLine('forked-1')).toContain('Plan the garden');
    expect(readUnsentLine('forked-1')).not.toBe('Plan the garden');
    expect(readUnsentLine('s1')).toBe('');
  });

  it('is offered while the chat is working', async () => {
    chat.state = 'thinking';
    await openChat();
    fireEvent.click((await messageMenu('assistant-message')).getByRole('menuitem', { name: 'Fork in new chat' }));
    await waitFor(() => expect(forks()).toHaveLength(1));
    expect(commands.some((command) => command.type === 'session.stop')).toBe(false);
  });

  it('is not offered on a message of a subagent', async () => {
    const { MessageRepliesContext } = await import('@/workbench/message-menu');
    const { TranscriptRow } = await import('@/workbench/transcript-rows');
    const replies = { resend: vi.fn(), edit: vi.fn(), quote: vi.fn(), fork: vi.fn(), linkTo: () => '/' };
    const draw = (parentId: string | null) => render(
      <MessageRepliesContext.Provider value={replies}>
        <TranscriptRow item={said('one', 'assistant', 'Done.', { parentId })} sessionId="s1" mentions={{ split: (text) => [{ kind: 'text', text }] }} onLook={() => {}} />
      </MessageRepliesContext.Provider>,
    );
    draw(null);
    expect((await messageMenu('assistant-message')).getByRole('menuitem', { name: 'Fork in new chat' })).toBeVisible();
    cleanup();
    draw('agent-1');
    expect((await messageMenu('assistant-message')).queryByRole('menuitem', { name: /Fork/ })).toBeNull();
  });

  it('forks with the keyboard', async () => {
    await openChat();
    const item = (await messageMenu('assistant-message')).getByRole('menuitem', { name: 'Fork in new chat' });
    item.focus();
    fireEvent.keyDown(item, { key: 'Enter' });
    await waitFor(() => expect(forks()).toHaveLength(1));
  });

  it('says why a fork failed and stays in the chat', async () => {
    refusal = 'The disk is full';
    const went = await openChat();
    fireEvent.click((await messageMenu('assistant-message')).getByRole('menuitem', { name: 'Fork in new chat' }));
    expect(await screen.findByText(/The disk is full/)).toBeVisible();
    expect(went.filter((address) => address.includes('forked-1'))).toEqual([]);
  });
});

describe('with another provider', () => {
  const askForProvider = async () => {
    const went = await openChat();
    fireEvent.click((await messageMenu('assistant-message')).getByRole('menuitem', { name: 'Fork with another provider…' }));
    return { went, dialog: within(await screen.findByRole('dialog', { name: 'Fork chat' })) };
  };

  it('opens on another provider, also one that has no accounts', async () => {
    const { went, dialog } = await askForProvider();
    expect(dialog.getByRole('radio', { name: /Bare/ })).toBeChecked();
    expect(dialog.getByRole('radio', { name: /Made Up/ })).toBeEnabled();
    fireEvent.click(dialog.getByRole('button', { name: 'Fork' }));
    await waitFor(() => expect(forks()).toEqual([expect.objectContaining({ sessionId: 's1', at: 'reply-1', provider: 'bare' })]));
    await waitFor(() => expect(went.at(-1)).toContain('chat=forked-1'));
    expect(screen.queryByRole('dialog')).toBeNull();
  });

  it('is the same choice of agent as a new chat, without a worktree', async () => {
    const { dialog } = await askForProvider();
    expect(dialog.getByTestId('new-chat-agents')).toBeVisible();
    expect(dialog.queryByRole('button', { name: 'Start chat' })).toBeNull();
    expect(dialog.queryByText(/worktree/i, { ignore: '.sr-only' })).toBeNull();
  });

  it('keeps the dialog open with the error', async () => {
    refusal = 'Bare is not installed.';
    const { dialog } = await askForProvider();
    fireEvent.click(dialog.getByRole('button', { name: 'Fork' }));
    expect(await dialog.findByText('Bare is not installed.')).toBeVisible();
  });
});

describe('from the chat list', () => {
  type OnFork = (chat: { sessionId: string; provider: string }, choose: boolean) => void;
  const chatMenu = async (onFork: OnFork) => {
    const { ChatSidebar } = await import('@/workbench/chat-sidebar');
    const Sidebar = ChatSidebar as ComponentType<Omit<ComponentProps<typeof ChatSidebar>, 'onFork'> & { onFork: OnFork }>;
    render(<Sidebar projectId="p1" projectPath="/project" openSessionId={null} onOpen={() => {}} onFork={onFork} />);
    fireEvent.contextMenu(await screen.findByTestId('restore-row'), { clientX: 80, clientY: 120 });
    return within(await screen.findByTestId('chat-context-menu'));
  };

  it('forks the whole chat, with its provider or another', async () => {
    const onFork = vi.fn();
    const menu = await chatMenu(onFork);
    expect(menu.getByRole('menuitem', { name: 'Fork with another provider…' })).toBeVisible();
    fireEvent.click(menu.getByRole('menuitem', { name: 'Fork in new chat' }));
    expect(onFork).toHaveBeenCalledWith({ sessionId: 's1', provider: 'made-up' }, false);
  });
});
