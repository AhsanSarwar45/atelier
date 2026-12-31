/**
 * Every item of a chat has a link, and the link keeps the item when pasted.
 *
 * An item is named by the key it is stored under, `<kind>:<id>`; a message by
 * its id alone, which is what links copied before this already hold.
 */
import { createRef } from 'react';

import { fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import type { Mentions } from '@/components/markdown-body';
import { DrawnTranscript } from '@/workbench/drawn-transcript';
import type { TranscriptItem } from '@/workbench/fold';
import { MessageRepliesContext, type MessageReplies } from '@/workbench/message-menu';
import { chatParts, findAtelierReferences, referenceForPaste } from '@/workbench/references';
import { drawnRows, type DrawnRow } from '@/workbench/system-messages';
import { SystemMessageLine, TranscriptRow } from '@/workbench/transcript-rows';

const CHAT = '76c3ab49-326c-4ba6-a920-52eb0f7863f9';
const PLAINLY: Mentions = { split: (text) => [{ kind: 'text', text }] };
const linkTo = (id: string) => `/project?id=p&tab=chat&chat=${CHAT}&message=${encodeURIComponent(id)}`;
const REPLIES: MessageReplies = { resend: vi.fn(), edit: vi.fn(), quote: vi.fn(), fork: vi.fn(), linkTo };
const pasted = (id: string) => referenceForPaste(`${window.location.origin}${linkTo(id)}`, window.location.origin);

const base = { parentId: null, askedBy: null };
const tool = (id: string, title: string) => ({
  kind: 'tool', id, name: 'Bash', title, status: 'ok', seconds: 1, summary: null, parentId: null, diff: null, input: { command: title }, output: 'ok',
});
const permission = (id: string, chosen: string | null) => ({
  ...base, kind: 'ask', id, toolName: 'Bash', title: 'Run the tests', options: [{ id: 'allow', label: 'Allow', kind: 'allow_once' }], chosen,
});
const note = (id: string, text: string) => ({ kind: 'note', id, rank: 'note', noteKind: 'retry', text, body: `${text} body`, family: 'waiting', audience: 'you' });

/** Each kind of row: the item, and the reference its link must paste as. */
const ROWS: [string, Record<string, unknown>, string][] = [
  ['reply', { kind: 'message', id: 'acp-msg_1', role: 'assistant', text: 'Done.', images: [], done: true, parentId: null }, 'acp-msg_1'],
  ['presented card', {
    kind: 'message', id: 'exec-1:presented', role: 'assistant', text: '', images: [], done: true, parentId: null, presentedBy: 'exec-1',
    widgets: [{ type: 'metrics', items: [{ label: 'Checks', value: '5' }] }],
  }, 'exec-1:presented'],
  ['Atelier message', {
    kind: 'message', id: 'auto-1', role: 'user', text: 'Workflow moved to review', images: [], done: true, parentId: null,
    from: { kind: 'workflow', label: 'Workflow moved to review' },
  }, 'auto-1'],
  ['command', tool('exec-2', 'npm test'), 'tool:exec-2'],
  ['automatic approval', tool('guardian_assessment:0288f92a', 'Guardian Review'), 'tool:guardian_assessment:0288f92a'],
  ['thinking', { kind: 'thinking', id: 'th-1', text: 'Checking the layout', done: true, parentId: null }, 'thinking:th-1'],
  ['open permission request', permission('ask-1', null), 'ask:ask-1'],
  ['answered permission request', permission('ask-2', 'allow'), 'ask:ask-2'],
  ['question', {
    ...base, kind: 'question', id: 'q-1', blocking: true, answers: null,
    questions: [{ id: 'c', header: 'Choice', prompt: 'Pick one', selection: 'single', options: [{ id: 'a', label: 'A', description: 'A' }], allowCustom: false, secret: false }],
  }, 'question:q-1'],
  ['plan', { ...base, kind: 'plan', id: 'p-1', markdown: '1. Fix it', actions: [{ id: 'approve', label: 'Approve' }], status: 'proposed', actionId: null, feedback: null }, 'plan:p-1'],
  ['note', note('n-1', 'Retry 1'), 'note:n-1'],
  ['notice', { kind: 'notice', id: 'notice-9', text: 'Compacted', family: 'memory', audience: 'you' }, 'notice:notice-9'],
  ['provider notice', {
    kind: 'provider_message', id: 'provider-message-8',
    signal: { id: 's', kind: 'rate_limit', scope: 'session', phase: 'active', severity: 'warning', detail: 'Limit' },
  }, 'provider_message:provider-message-8'],
];

let written = vi.fn();
const pointer = (touch: boolean) => vi.stubGlobal('matchMedia', (query: string) => ({
  matches: touch && query.includes('pointer: coarse'), media: query, onchange: null,
  addEventListener: () => {}, removeEventListener: () => {}, addListener: () => {}, removeListener: () => {}, dispatchEvent: () => false,
}));
beforeEach(() => {
  written = vi.fn().mockResolvedValue(undefined);
  Object.defineProperty(navigator, 'clipboard', { value: { writeText: written }, configurable: true });
  pointer(false);
});
afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

/** Draws items the way the chat does, and hands back the last row. */
const draw = (...items: Record<string, unknown>[]): HTMLElement => {
  const { container } = render(
    <MessageRepliesContext.Provider value={REPLIES}>
      {drawnRows(items as unknown as TranscriptItem[]).map((row) =>
        row.row === 'machine'
          ? <SystemMessageLine key={row.id} row={row} />
          : <TranscriptRow key={row.item.id} item={row.item} sessionId="s" mentions={PLAINLY} onLook={() => {}} />)}
    </MessageRepliesContext.Provider>,
  );
  return container.lastElementChild as HTMLElement;
};

const copyLink = async () => {
  await waitFor(() => expect(screen.queryByTestId('message-menu-copy-link'), 'no Copy link in the menu').not.toBeNull());
  fireEvent.click(screen.getByTestId('message-menu-copy-link'));
  await waitFor(() => expect(written).toHaveBeenCalled());
  return referenceForPaste(written.mock.lastCall![0] as string, window.location.origin);
};

/** Somewhere inside the row a person would right-click: its deepest first box. */
const inside = (row: HTMLElement) => {
  let at = row;
  while (at.firstElementChild instanceof HTMLElement) at = at.firstElementChild;
  return at;
};

describe('right-click copies a link that pastes as the item', () => {
  it.each(ROWS)('%s', async (_what, item, key) => {
    fireEvent.contextMenu(inside(draw(item)), { clientX: 20, clientY: 20 });
    expect(await copyLink()).toBe(`@chat:${CHAT}#${key}`);
  });
});

describe('the actions button on a phone copies the same link', () => {
  it.each(ROWS)('%s', async (_what, item, key) => {
    pointer(true);
    draw(item);
    const button = screen.getByRole('button', { name: /actions$/i });
    fireEvent.pointerDown(button, { pointerType: 'touch', button: 0 });
    fireEvent.pointerUp(button, { pointerType: 'touch', button: 0 });
    fireEvent.click(button);
    expect(await copyLink()).toBe(`@chat:${CHAT}#${key}`);
  });
});

it('a line folded into a system row has a link of its own', async () => {
  draw(note('n-1', 'Retry 1'), note('n-2', 'Retry 2'), note('n-3', 'Retry 3'));
  fireEvent.click(screen.getByTestId('note-toggle'));
  fireEvent.contextMenu(screen.getByText(/Retry 2 body/), { clientX: 20, clientY: 20 });
  expect(await copyLink()).toBe(`@chat:${CHAT}#note:n-2`);
});

describe('a pasted link', () => {
  it('is read back whole, without the punctuation after it', () => {
    for (const [, , key] of ROWS) {
      const reference = pasted(key);
      expect(reference).toBe(`@chat:${CHAT}#${key}`);
      for (const after of ['', ' why?', ':', '.', ', and', ': this']) {
        const [found] = findAtelierReferences(`see ${reference}${after}`);
        expect(chatParts(found!.id)).toEqual({ chat: CHAT, message: key });
        expect(found!.end).toBe(4 + reference!.length);
      }
    }
  });

  it('stays a link when its item cannot be written as a reference', () => {
    expect(pasted('one/two three')).toBeNull();
  });
});

describe('opening a link', () => {
  const filler = (many: number, from: string) => Array.from({ length: many }, (_, i) => ({
    kind: 'message', id: `${from}-${i}`, role: 'assistant', text: `message ${i}`, images: [], done: true, parentId: null,
  }));

  /** The first row whose top the chat was asked to stand at. */
  const opensAt = async (items: Record<string, unknown>[], target: string) => {
    vi.spyOn(HTMLElement.prototype, 'offsetHeight', 'get').mockImplementation(function (this: HTMLElement) {
      return this.hasAttribute('data-index') ? 52 : 520;
    });
    vi.spyOn(HTMLElement.prototype, 'offsetWidth', 'get').mockReturnValue(1000);
    vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockReturnValue(520);
    const rows: DrawnRow[] = drawnRows(items as unknown as TranscriptItem[]);
    const pane = createRef<HTMLDivElement>();
    const stand = vi.fn(() => () => {});
    const shown = (
      <div ref={pane}>
        <DrawnTranscript rows={rows} loadedItems={rows.length} sessionId="s" mentions={PLAINLY} onLook={() => {}}
          pane={pane} toTheEnd={() => {}} stand={stand} target={target} used={new Set()} />
      </div>
    );
    const drawn = render(<div ref={pane} />);
    drawn.rerender(shown);
    await waitFor(() => expect(stand, `nothing found for ${target}`).toHaveBeenCalled());
  };

  it.each(ROWS)('finds the %s', async (_what, item, key) => {
    await opensAt([...filler(30, 'a'), item, ...filler(30, 'b')], key);
  });

  it('finds a line folded into a system row', async () => {
    await opensAt([...filler(30, 'a'), note('n-1', 'Retry 1'), note('n-2', 'Retry 2'), ...filler(30, 'b')], 'note:n-2');
  });
});
