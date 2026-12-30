/**
 * The restore rail's row, at the width it is actually drawn at.
 *
 * The manager, reading the list on the running copy 2026-08-23: three lines per
 * chat, the middle one a chip naming the folder — which the chat's own bar names
 * again, with its branch, the moment the row is clicked. And the chip on the
 * bottom line arrived truncated, "Compacting · au…", because 288px minus a
 * badge saying somebody else is in there does not hold a word, a clause and a
 * clock.
 *
 * So: two lines, and the folder carried rather than drawn.
 *
 * The clause went with them, and came back. Dropping it was right only while
 * the one cut available was the browser's, at the end; the manager's own
 * screenshot of 2026-08-25 shows what that width does to a long one — "ing for
 * NothingShowing|KindFilter in workbench/chat-", with both ends gone. It is cut
 * in the middle now, so 288px carries what it is on and what it is on is worth
 * reading (bw-gnzl).
 */
import { act, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { ChatStateChip } from '@/workbench/chat-state-chip';
import type { RestoreRow } from '@/workbench/protocol';
import { providerList } from '@/workbench/provider-list';

import { tagged } from './tagged';

const PROJECT = 'p1';
const PATH = '/home/me/project';
/** The tool's own id for the conversation a terminal is working in. */
const EXTERNAL_ID = 'open-in-a-terminal';

let opened: FakeStream[] = [];

/** The browser's WebSocket, as much of it as the live store touches. */
class FakeStream {
  onmessage: ((e: { data: string }) => void) | null = null;
  onerror: (() => void) | null = null;

  constructor(readonly url: string) {
    opened.push(this);
  }

  close(): void {}


  /** The server naming who is in a chat, and what that chat is doing. */
  saysWhoIsWorking(holds: { id: string; doing: string; detail?: string; since?: number }[]): void {
    this.onmessage?.(tagged('workbench', JSON.stringify({
        kind: 'running',
        sessions: holds.map((h) => ({
          id: h.id,
          client: 'terminal',
          doing: h.doing,
          since: h.since ?? null,
          detail: h.detail ?? null,
        })),
      })));
  }
}

/** jsdom has no layout; the foot of the list is never reached here. */
class FakeFoot {
  observe(): void {}
  disconnect(): void {}
}

let list: RestoreRow[] = [];

const rows = () => screen.queryAllByTestId('restore-row');
const external = () => rows().find((r) => r.getAttribute('data-external-id') === EXTERNAL_ID)!;

function row(over: Partial<RestoreRow> = {}): RestoreRow {
  return {
    sessionId: 's1',
    externalId: null,
    provider: 'claude',
    title: 'A chat',
    lastActiveAt: '2026-08-16T10:00:00.000Z',
    state: 'dormant',
    origin: 'app',
    projectId: PROJECT,
    cwdHint: PATH,
    folder: 'project',
    branch: 'main',
    ...over,
    // Every row the server sends is named (protocol.ts, RestoreRow.name).
    name: over.name ?? over.title ?? 'A chat',
  };
}

async function freshSidebar() {
  // The new modules start with no providers; a page has read them by now.
  const known = providerList();
  vi.resetModules();
  (await import('@/workbench/provider-list')).setProviderList(known);
  return (await import('@/workbench/chat-sidebar')).ChatSidebar;
}

async function railWithAWorkingChat(on: { detail?: string; since?: number } = {}) {
  const ChatSidebar = await freshSidebar();
  render(<ChatSidebar projectId={PROJECT} projectPath={PATH} openSessionId={null} onOpen={() => {}} />);
  await waitFor(() => expect(rows()).toHaveLength(2));
  act(() =>
    opened[0].saysWhoIsWorking([
      { id: EXTERNAL_ID, doing: 'compacting', detail: on.detail ?? 'auto', since: on.since },
    ]),
  );
  await waitFor(() => expect(screen.queryByTestId('row-pill')).not.toBeNull());
}

beforeEach(() => {
  opened = [];
  list = [
    row({ sessionId: 'in-a-terminal', externalId: EXTERNAL_ID, origin: 'terminal', title: 'Worked in a terminal' }),
    row({ sessionId: 'asleep', title: 'Nobody is in this one' }),
  ];
  vi.stubGlobal('WebSocket', FakeStream);
  vi.stubGlobal('IntersectionObserver', FakeFoot);
  vi.stubGlobal(
    'fetch',
    vi.fn(async () => ({ ok: true, json: async () => list }) as unknown as Response),
  );
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('a row on the restore rail', () => {
  it('draws two lines and no more, whatever the chat is doing', async () => {
    await railWithAWorkingChat();

    // The busiest row there is: worked in from a terminal, a badge saying so,
    // and a state chip. If any row grows a third line it is this one.
    expect(
      external().children.length,
      'the row the manager was reading grew back its third line',
    ).toBe(2);

    // And the quiet one, which says nothing at all below its name. Its second
    // line is the phone's clock and only that — kept off a desktop, where the
    // clock is up on the name's line and this one would be empty (bw-8kk4.1).
    const asleep = rows().find((r) => r !== external())!;
    expect(asleep.children.length, 'a sleeping chat grew a line beyond its clock').toBe(2);
    const under = asleep.children[1] as HTMLElement;
    expect(under.className, 'the empty line a desktop was spared came back').toContain('md:hidden');
    expect(under.children.length, 'a sleeping chat drew something beside its clock').toBe(1);
    expect(under.textContent, 'the second line of a sleeping chat was not its time').toMatch(
      /^\d{1,2}:\d{2}/,
    );
  });

  it('carries the folder without drawing it, because the chat itself names it', async () => {
    await railWithAWorkingChat();

    expect(
      screen.queryByTestId('row-folder-chip'),
      'the rail drew the folder again under the name, which the chat bar draws with its branch',
    ).toBeNull();

    // Not lost — carried, the same way the cards this chat worked on are. Which
    // checkout a row belongs to is still readable off the row itself.
    expect(external().getAttribute('data-folder')).toBe('project');
  });

  it('keeps the coding-agent provider visible on every session row', async () => {
    list = [row({ sessionId: 'codex-chat', provider: 'codex', title: 'Codex work' })];
    const ChatSidebar = await freshSidebar();
    render(<ChatSidebar projectId={PROJECT} projectPath={PATH} openSessionId={null} onOpen={() => {}} />);
    await waitFor(() => expect(rows()).toHaveLength(1));

    expect(rows()[0].getAttribute('data-provider')).toBe('codex');
    expect(rows()[0].querySelector('[aria-label="ChatGPT"]')).not.toBeNull();
  });

  it('says the word, what it is on and the clock, and cuts only the middle', async () => {
    // The manager's own line, off the running copy: a search worth reading at
    // both ends, in a rail 288px wide (bw-gnzl).
    await railWithAWorkingChat({
      detail: 'for NothingShowing|KindFilter in workbench/chat-sidebar.tsx',
      since: Date.now() - 74_000,
    });

    const pill = screen.getByTestId('row-pill');
    expect(pill.getAttribute('data-word')).toBe('Compacting');

    const clause = pill.querySelector('[data-testid="chat-state-detail"]');
    expect(clause, 'the rail stopped saying what the chat is on at all').not.toBeNull();

    // Two pieces, and the pinned one carries the end of the path. What the
    // browser cuts is between them.
    const pieces = Array.from(clause!.children).map((c) => c.textContent);
    expect(pieces).toHaveLength(2);
    expect(pieces[0]).toMatch(/^· for NothingShowing/);
    expect(pieces[1], 'the end of the path went over the edge again').toBe('/chat-sidebar.tsx');

    // And the three that never give way are all still on the line.
    expect(pill.querySelector('[data-testid="chat-state-mark"]'), 'the mark was pushed off the front').not.toBeNull();
    expect(pill.textContent).toMatch(/Compacting/);
    expect(
      pill.querySelector('[data-testid="chat-state-count"]'),
      'how long it has been at it was pushed off the end',
    ).not.toBeNull();
  });

  it('draws the same clause on the chat own bar, from the same chip', () => {
    // Same size of chip, same reading — only the caller differs. Neither screen
    // has a switch for this any more: the cut is in the chip, so a rail and a
    // bar cannot drift apart over it.
    render(
      <ChatStateChip
        state={{
          word: 'Compacting',
          working: true,
          waiting: false,
          doing: 'compacting',
          detail: 'auto',
          told: true,
          mark: 'compacting',
          since: null,
          turnSince: null,
          external: null,
        }}
        testId="session-state-chip"
      />,
    );

    expect(
      screen.getByTestId('session-state-chip').querySelector('[data-testid="chat-state-detail"]'),
      'which compaction it is stopped being said anywhere at all',
    ).not.toBeNull();
    // Short enough to stand whole: nothing is split that did not need splitting.
    expect(screen.getByTestId('session-state-chip').textContent).toContain('· auto');
  });
});
