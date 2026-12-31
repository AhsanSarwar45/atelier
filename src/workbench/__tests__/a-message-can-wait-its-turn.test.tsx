/**
 * A message written while the agent is working (bw-r54j.4, bw-r54j.5).
 *
 * Before this, the only thing on the row while a chat worked was Stop, and the
 * only way to say anything was Enter — which interrupted the running turn, in
 * silence, with nothing on the screen to say that was what would happen. A
 * reader who wanted to add a thought had no way to see either choice, and a
 * reader on a phone had no way to make the second one at all.
 *
 * So the row now says what can be done: stop it, queue the message, or
 * push it through now. Enter is the safe one and Cmd/Ctrl+Enter is the
 * deliberate one, and neither is needed, because both are buttons.
 *
 * The chat around them is stood in for down to what this is about: that the
 * chat is working, what it has queued, and what the server was asked for.
 */
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import type { QueuedMessage, SessionState } from '@/workbench/protocol';

const { answering, queued, chatState } = vi.hoisted(() => ({
  answering: vi.fn(),
  queued: { current: [] as QueuedMessage[] },
  chatState: { current: 'thinking' as SessionState },
}));

vi.mock('next/navigation', () => ({
  useRouter: () => ({ push: () => {}, replace: () => {}, refresh: () => {} }),
  useSearchParams: () => new URLSearchParams(),
}));

/** A chat mid-reply, with the queued messages each test sets. */
vi.mock('@/workbench/use-session', async (real) => {
  const actual = await real<typeof import('@/workbench/use-session')>();
  const { EMPTY } = await import('@/workbench/fold');
  return {
    ...actual,
    sendCommand: answering,
    useSession: () => ({
      ...EMPTY,
      state: chatState.current,
      stateLabel: chatState.current === 'thinking' ? 'Thinking' : null,
      queued: queued.current,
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

const PROJECT = 'p1';
const PATH = '/home/me/project';

function aWaitingMessage(text: string, id = 'queued-1'): QueuedMessage {
  return { id, sessionId: 's1', text, images: [], parts: null, queuedAt: '2026-09-19T00:00:00.000Z' };
}

/** The working chat on screen, with whatever was typed into its box. */
async function aWorkingChat(typed = ''): Promise<HTMLTextAreaElement> {
  render(<ChatTab projectId={PROJECT} projectPath={PATH} openSessionId="s1" />);
  await act(async () => {});
  const box = screen.getByTestId('composer') as HTMLTextAreaElement;
  if (typed) fireEvent.change(box, { target: { value: typed } });
  return box;
}

/** Every command of one kind the screen asked the server for. */
function asked(type: string): Record<string, unknown>[] {
  return answering.mock.calls
    .map(([command]) => command as Record<string, unknown>)
    .filter((command) => command.type === type);
}

beforeEach(() => {
  // An unsent line is kept for the user between visits, which would carry
  // one case's typing into the next one's empty box.
  localStorage.clear();
  queued.current = [];
  chatState.current = 'thinking';
  answering.mockReset();
  answering.mockImplementation(async () => ({ model: null, effort: null }));
  vi.stubGlobal('WebSocket', class {
    onmessage: ((e: { data: string }) => void) | null = null;
    onerror: (() => void) | null = null;
    close(): void {}
  });
  vi.stubGlobal('fetch', vi.fn(async () => ({ ok: true, json: async () => [] }) as unknown as Response));
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('a chat that is working, with something written in the box', () => {
  it('offers all three: stop it, hold it, or send it now', async () => {
    await aWorkingChat('one more thing');

    expect(screen.getByTestId('stop-button')).toBeInTheDocument();
    expect(screen.getByTestId('queue-button')).toBeInTheDocument();
    expect(screen.getByTestId('send-now-button')).toBeInTheDocument();
  });

  it('and nothing to send or hold until something is written', async () => {
    await aWorkingChat();

    expect(screen.getByTestId('stop-button')).toBeInTheDocument();
    expect(screen.queryByTestId('queue-button')).toBeNull();
    expect(screen.queryByTestId('send-now-button')).toBeNull();
  });

  it('holds what was written when the hold button is pressed, and empties the box', async () => {
    const box = await aWorkingChat('one more thing');

    fireEvent.click(screen.getByTestId('queue-button'));
    await act(async () => {});

    expect(asked('prompt.queue')).toEqual([
      { type: 'prompt.queue', sessionId: 's1', messageId: expect.any(String), text: 'one more thing', images: [] },
    ]);
    expect(asked('prompt.send')).toEqual([]);
    expect(box.value).toBe('');
  });

  it('pushes it into the running turn when the other button is pressed', async () => {
    await aWorkingChat('say this now');

    fireEvent.click(screen.getByTestId('send-now-button'));
    await act(async () => {});

    expect(asked('prompt.send')).toHaveLength(1);
    expect(asked('prompt.queue')).toEqual([]);
  });

  it('holds on Enter and pushes on Cmd or Ctrl with Enter', async () => {
    const box = await aWorkingChat('a thought');

    fireEvent.keyDown(box, { key: 'Enter' });
    await act(async () => {});
    expect(asked('prompt.queue')).toHaveLength(1);
    expect(asked('prompt.send')).toEqual([]);

    fireEvent.change(box, { target: { value: 'and this one now' } });
    fireEvent.keyDown(box, { key: 'Enter', metaKey: true });
    await act(async () => {});
    expect(asked('prompt.send')).toHaveLength(1);
    expect(asked('prompt.queue')).toHaveLength(1);
  });
});

describe('a message that is waiting', () => {
  it('is drawn, in the order it will go, with what can be done to it', async () => {
    queued.current = [aWaitingMessage('first thing'), aWaitingMessage('second thing', 'queued-2')];

    await aWorkingChat();

    const waiting = screen.getAllByTestId('queued-message');
    expect(waiting).toHaveLength(2);
    expect(waiting[0]).toHaveTextContent('first thing');
    expect(waiting[0]).toHaveTextContent('Up next');
    expect(waiting[1]).toHaveTextContent('Queued · #2');
    expect(screen.getAllByTestId('queued-message-push')).toHaveLength(2);
  });

  it('goes through now when pushed', async () => {
    queued.current = [aWaitingMessage('first thing')];
    await aWorkingChat();

    fireEvent.click(screen.getAllByTestId('queued-message-push')[0]!);
    await act(async () => {});

    expect(asked('prompt.push')).toEqual([
      { type: 'prompt.push', sessionId: 's1', queuedId: 'queued-1', takeover: false },
    ]);
  });

  it('is dropped when dropped', async () => {
    queued.current = [aWaitingMessage('first thing')];
    await aWorkingChat();

    fireEvent.click(screen.getAllByTestId('queued-message-drop')[0]!);
    await act(async () => {});

    expect(asked('prompt.drop')).toEqual([{ type: 'prompt.drop', sessionId: 's1', queuedId: 'queued-1' }]);
  });

  it('comes back into the message input to be edited, and leaves the queue doing it', async () => {
    queued.current = [aWaitingMessage('first thing')];
    const box = await aWorkingChat();

    fireEvent.click(screen.getAllByTestId('queued-message-edit')[0]!);
    await act(async () => {});

    expect(asked('prompt.drop')).toEqual([{ type: 'prompt.drop', sessionId: 's1', queuedId: 'queued-1' }]);
    expect(box.value).toBe('first thing');
  });

  it('comes back to be edited with its attachments, each where it sat, and goes out with them again', async () => {
    const shot = { mime: 'image/png', dataUrl: '', alt: 'shot.png', asset: 'abc.png', at: 6 };
    queued.current = [{ ...aWaitingMessage('check  this'), images: [shot] }];
    const box = await aWorkingChat();

    fireEvent.click(screen.getAllByTestId('queued-message-edit')[0]!);
    await act(async () => {});

    expect(box.value).toMatch(/^check \[\[atelier-image:[\w-]+\]\] this$/);

    fireEvent.click(screen.getByTestId('queue-button'));
    await act(async () => {});
    const [again] = asked('prompt.queue');
    expect(again?.text).toBe('check  this');
    expect(again?.images).toEqual([expect.objectContaining({ asset: 'abc.png', alt: 'shot.png', at: 6 })]);
  });

  it('keeps an attachment that has no place in the words, with a badge to show it', async () => {
    const old = { mime: 'image/png', dataUrl: '', alt: 'old.png', asset: 'old.png' };
    queued.current = [{ ...aWaitingMessage('look'), images: [old] }];
    const box = await aWorkingChat();

    fireEvent.click(screen.getAllByTestId('queued-message-edit')[0]!);
    await act(async () => {});

    expect(box.value).toMatch(/^\[\[atelier-image:[\w-]+\]\]look$/);
  });
});

describe('the queue a chat is opened on', () => {
  it('comes back from the server, and follows what happens to it after', async () => {
    const { asView, reduce } = await import('@/workbench/fold');
    // Opened on a chat that already had a queued message: the queue is in the
    // snapshot, not folded out of the history, so a reload finds it.
    const opened = asView({ queued: [aWaitingMessage('written before the reload')] });
    expect(opened.queued).toHaveLength(1);

    const withAnother = reduce(opened, {
      type: 'prompt.queued',
      seq: 2,
      sessionId: 's1',
      at: '2026-09-19T00:00:01.000Z',
      message: aWaitingMessage('written just now', 'queued-2'),
    });
    expect(withAnother.queued.map((message) => message.id)).toEqual(['queued-1', 'queued-2']);

    // The same message arriving twice (a live event behind a snapshot that
    // already had it) is one queued message, not two.
    const again = reduce(withAnother, {
      type: 'prompt.queued',
      seq: 3,
      sessionId: 's1',
      at: '2026-09-19T00:00:02.000Z',
      message: aWaitingMessage('written just now', 'queued-2'),
    });
    expect(again.queued).toHaveLength(2);

    const sent = reduce(again, {
      type: 'prompt.released',
      seq: 4,
      sessionId: 's1',
      at: '2026-09-19T00:00:03.000Z',
      queuedId: 'queued-1',
      reason: 'sent',
    });
    expect(sent.queued.map((message) => message.id)).toEqual(['queued-2']);
  });
});

/**
 * A message sent now, into a turn (bw-fhyi).
 *
 * The server keeps it and ends the turn for it, so it is the next thing the
 * chat reads: the queue draws it at the front, ahead of what waited longer.
 */
describe('a message sent now while the chat works', () => {
  it('leads the queue until the turn it ended is over', async () => {
    const { asView, reduce } = await import('@/workbench/fold');
    const opened = asView({ queued: [aWaitingMessage('written first'), aWaitingMessage('sent now', 'queued-2')] });
    const pushed = reduce(opened, {
      type: 'prompt.queued',
      seq: 2,
      sessionId: 's1',
      at: '2026-09-19T00:00:01.000Z',
      message: aWaitingMessage('sent now', 'queued-2'),
      first: true,
    });
    expect(pushed.queued.map((message) => message.id)).toEqual(['queued-2', 'queued-1']);
  });
});

/**
 * The reply is over and only a background task the agent started is still going
 * (bw-ekpt.1).
 *
 * The chat is not mid-turn here, so there is nothing for a message to be
 * thrown into and nothing for it to wait behind: the box takes it as it would
 * at rest. Stop stays, because the task that is still going can be stopped.
 * Before this, the one word "busy" covered both this state and a reply being
 * written, so typing here queued the message behind work nobody was waiting on.
 */
describe('a chat whose reply is done, with a task of its own still running', () => {
  it('offers Send, not Queue and Send now, and still offers Stop', async () => {
    chatState.current = 'waiting_for_agents';

    await aWorkingChat('one more thing');

    expect(screen.getByTestId('send-button')).toBeInTheDocument();
    expect(screen.getByTestId('stop-button')).toBeInTheDocument();
    expect(screen.queryByTestId('queue-button')).toBeNull();
    expect(screen.queryByTestId('send-now-button')).toBeNull();
  });

  it('sends on Enter instead of queueing', async () => {
    chatState.current = 'waiting_for_agents';

    const box = await aWorkingChat('one more thing');
    fireEvent.keyDown(box, { key: 'Enter' });
    await act(async () => {});

    expect(asked('prompt.send')).toHaveLength(1);
    expect(asked('prompt.queue')).toEqual([]);
  });

  it('tells a message already waiting that it is going now, not when the turn ends', async () => {
    chatState.current = 'waiting_for_agents';
    queued.current = [aWaitingMessage('first thing')];

    await aWorkingChat();

    expect(screen.getAllByTestId('queued-message')[0]).toHaveTextContent('Sending…');
  });
});

describe('a stopped chat with a message still waiting', () => {
  it('says the message is queued, not that it is sending', async () => {
    chatState.current = 'stopped';
    queued.current = [aWaitingMessage('first thing')];

    await aWorkingChat();

    const row = screen.getAllByTestId('queued-message')[0];
    expect(row).toHaveTextContent('Queued (chat stopped)');
    expect(row).not.toHaveTextContent('Sending…');
  });
});

/**
 * A queue row shows two lines of a message. Clicking it opens the message in
 * full in a dialog, with its attachments and the row's own actions.
 */
describe('a queued message opened in full', () => {
  const PIXEL =
    'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==';
  const image = { mime: 'image/png', dataUrl: PIXEL, alt: 'shot.png' };
  const file = { mime: 'application/pdf', dataUrl: 'data:application/pdf;base64,JVBERg==', alt: 'brief.pdf' };

  async function open(at = 0) {
    const row = screen.getAllByTestId('queued-message')[at]!;
    fireEvent.click(within(row).getByRole('button', { name: 'Show full message' }));
    return screen.findByRole('dialog', { name: 'Queued message' });
  }

  it('shows the whole text, formatted as it will be in the transcript', async () => {
    const last = 'the very last line';
    const text = `Steps:\n\n${Array.from({ length: 40 }, (_, n) => `- step ${n}`).join('\n')}\n\n**${last}**`;
    queued.current = [aWaitingMessage(text)];
    await aWorkingChat();

    const dialog = await open();
    expect(within(dialog).getAllByRole('listitem')).toHaveLength(40);
    expect(within(dialog).getByText(last).tagName).toBe('STRONG');
  });

  it('shows every attachment, and opens an image full size over it', async () => {
    queued.current = [{ ...aWaitingMessage('look at these'), images: [image, file] }];
    await aWorkingChat();

    const dialog = await open();
    expect(within(dialog).getByRole('img', { name: 'shot.png' })).toBeInTheDocument();
    expect(within(dialog).getByRole('button', { name: 'brief.pdf' })).toBeInTheDocument();

    fireEvent.click(within(dialog).getByTestId('message-image-open'));
    expect(await screen.findByTestId('image-viewer')).toBeInTheDocument();
    fireEvent.click(screen.getByTestId('image-viewer-close'));
    await waitFor(() => expect(screen.queryByTestId('image-viewer')).toBeNull());
    expect(screen.getByRole('dialog', { name: 'Queued message' })).toBeInTheDocument();
  });

  it('opens a message that is only an attachment', async () => {
    queued.current = [{ ...aWaitingMessage(''), images: [image] }];
    await aWorkingChat();

    const dialog = await open();
    expect(within(dialog).getByRole('img', { name: 'shot.png' })).toBeInTheDocument();
  });

  it('sends or deletes that message from the dialog, and closes', async () => {
    queued.current = [aWaitingMessage('first thing'), aWaitingMessage('second thing', 'queued-2')];
    await aWorkingChat();

    fireEvent.click(within(await open(1)).getByRole('button', { name: 'Send now' }));
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(asked('prompt.push')).toEqual([
      { type: 'prompt.push', sessionId: 's1', queuedId: 'queued-2', takeover: false },
    ]);

    fireEvent.click(within(await open(0)).getByRole('button', { name: 'Delete' }));
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(asked('prompt.drop')).toEqual([{ type: 'prompt.drop', sessionId: 's1', queuedId: 'queued-1' }]);
  });

  it('moves to the message input with focus when edited from the dialog', async () => {
    queued.current = [aWaitingMessage('first thing')];
    const box = await aWorkingChat();

    fireEvent.click(within(await open()).getByRole('button', { name: 'Edit' }));
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    expect(box.value).toBe('first thing');
    // The visible editor; `box` is its hidden mirror.
    await waitFor(() => expect(screen.getByRole('textbox', { name: 'Message' })).toHaveFocus());
  });

  it('closes on Escape and returns focus to the row', async () => {
    queued.current = [aWaitingMessage('first thing')];
    await aWorkingChat();

    const trigger = within(screen.getByTestId('queued-message')).getByRole('button', { name: 'Show full message' });
    trigger.focus();
    const dialog = await open();
    fireEvent.keyDown(dialog, { key: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
    await waitFor(() => expect(trigger).toHaveFocus());
  });

  it('closes when the message leaves the queue', async () => {
    const { QueuedMessages } = await import('@/workbench/queued-messages');
    const none = () => {};
    const queue = (messages: QueuedMessage[]) => (
      <QueuedMessages messages={messages} working onPush={none} onEdit={none} onDrop={none} busyId={null} />
    );
    const { rerender } = render(queue([aWaitingMessage('first thing'), aWaitingMessage('second thing', 'queued-2')]));
    await open(0);
    rerender(queue([aWaitingMessage('second thing', 'queued-2')]));
    await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  });

  it('shows the full text of a message from another chat, alone or in a group', async () => {
    const from = { kind: 'chat', label: 'Message from chat "Tiles"' };
    queued.current = [
      { ...aWaitingMessage('the first full report'), from },
      { ...aWaitingMessage('the second full report', 'queued-2'), from },
    ];
    await aWorkingChat();

    // Clicking the group's text expands it, as its chevron does.
    fireEvent.click(screen.getByTestId('queued-message-text'));
    const part = screen.getAllByTestId('queued-message-part')[1]!;
    fireEvent.click(within(part).getByRole('button', { name: 'Show full message' }));
    const dialog = await screen.findByRole('dialog', { name: 'Queued message' });
    expect(dialog).toHaveTextContent('Message from chat "Tiles"');
    expect(dialog).toHaveTextContent('the second full report');
  });
});
