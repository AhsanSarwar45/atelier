/**
 * Every item in the chat transcript shows a subtle timestamp on desktop and
 * mobile, with full date and time on hover and in the message context menu.
 */
import { fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';

import type { Mentions } from '@/components/markdown-body';
import { foldAll, type TranscriptItem } from '@/workbench/fold';
import { linesInFlight } from '@/workbench/pending-sends';
import { withPresented } from '@/workbench/presented';
import type { WbpEvent } from '@/workbench/protocol';
import { drawnRows } from '@/workbench/system-messages';
import { SystemMessageLine, TranscriptRow } from '@/workbench/transcript-rows';
import { whenItAppeared } from '@/workbench/when';

const MENTIONS: Mentions = { split: (text) => [{ kind: 'text', text }] };
const LOOK = () => {};

function setTouchScreen(touch: boolean) {
  vi.stubGlobal('matchMedia', (query: string) => ({
    matches: touch && query.includes('pointer: coarse'),
    media: query,
    onchange: null,
    addEventListener: () => {},
    removeEventListener: () => {},
    addListener: () => {},
    removeListener: () => {},
    dispatchEvent: () => false,
  }));
}

afterEach(() => {
  vi.unstubAllGlobals();
});

const todayIso = () => {
  const d = new Date();
  d.setHours(9, 42, 15, 0);
  return d.toISOString();
};

const earlierDayIso = () => {
  const d = new Date();
  d.setDate(d.getDate() - 5);
  d.setHours(14, 15, 0, 0);
  return d.toISOString();
};

describe('records item timestamps', () => {
  it('stamps at on every transcript item kind during fold', () => {
    const events: WbpEvent[] = [
      { type: 'message.started', sessionId: 's', seq: 1, at: '2026-12-29T10:00:01.000Z', messageId: 'm1', role: 'user' },
      { type: 'thinking.delta', sessionId: 's', seq: 2, at: '2026-12-29T10:00:02.000Z', messageId: 'th1', text: 'Plan' },
      { type: 'tool.started', sessionId: 's', seq: 3, at: '2026-12-29T10:00:03.000Z', toolCallId: 't1', name: 'Read', title: 'Read a.ts', input: {}, parentToolCallId: null },
      { type: 'note', sessionId: 's', seq: 4, at: '2026-12-29T10:00:04.000Z', noteId: 'n1', rank: 'note', kind: 'retry', text: 'Retrying', body: null, family: 'waiting', audience: 'you' },
      { type: 'ask.permission', sessionId: 's', seq: 5, at: '2026-12-29T10:00:05.000Z', askId: 'a1', toolName: 'Bash', input: {}, title: 'Run tests', options: [] },
      { type: 'question.requested', sessionId: 's', seq: 6, at: '2026-12-29T10:00:06.000Z', requestId: 'q1', blocking: true, questions: [] },
      { type: 'plan.proposed', sessionId: 's', seq: 7, at: '2026-12-29T10:00:07.000Z', proposalId: 'p1', markdown: 'Steps', actions: [] },
      {
        type: 'provider.message',
        sessionId: 's',
        seq: 8,
        at: '2026-12-29T10:00:08.000Z',
        signal: { id: 'sig-1', kind: 'rate_limit', scope: 'session', phase: 'active', severity: 'warning', detail: 'Limit' },
      },
      { type: 'notice', sessionId: 's', seq: 9, at: '2026-12-29T10:00:09.000Z', text: 'Compacted', family: 'memory', audience: 'you' },
    ];

    const view = foldAll(events);
    const expected: Array<[string, string, string]> = [
      ['message', 'm1', '2026-12-29T10:00:01.000Z'],
      ['thinking', 'th1', '2026-12-29T10:00:02.000Z'],
      ['tool', 't1', '2026-12-29T10:00:03.000Z'],
      ['note', 'n1', '2026-12-29T10:00:04.000Z'],
      ['ask', 'a1', '2026-12-29T10:00:05.000Z'],
      ['question', 'q1', '2026-12-29T10:00:06.000Z'],
      ['plan', 'p1', '2026-12-29T10:00:07.000Z'],
      ['provider_message', 'provider-message-8', '2026-12-29T10:00:08.000Z'],
      ['notice', 'notice-9', '2026-12-29T10:00:09.000Z'],
    ];

    for (const [kind, id, iso] of expected) {
      const item = view.items.find((it) => it.kind === kind && it.id === id) as (TranscriptItem & { at?: number }) | undefined;
      expect(item, `missing ${kind}:${id}`).toBeDefined();
      expect(item?.at, `timestamp on ${kind}:${id}`).toBe(Date.parse(iso));
    }
  });

  it('carries timestamps onto presented rows, pending sends, and folded system rows', () => {
    const toolAt = Date.parse('2026-12-29T10:05:00.000Z');
    const presented = withPresented([
      {
        kind: 'tool',
        id: 'call-present',
        name: 'Bash',
        title: 'atelier tool present widget',
        status: 'ok',
        seconds: 1,
        startedAt: toolAt - 1000,
        endedAt: toolAt,
        summary: null,
        parentId: null,
        diff: null,
        input: { command: 'atelier tool present widget' },
        output: '',
        presented: [{ type: 'metrics', items: [{ label: 'Latency', value: '12ms' }] }],
      },
    ]);
    const synthetic = presented.find((it) => it.id === 'call-present:presented') as (TranscriptItem & { at?: number }) | undefined;
    expect(synthetic?.at).toBe(toolAt);

    const queuedAt = '2026-12-29T10:06:00.000Z';
    const inFlight = linesInFlight(
      [{ id: 'pending-1', text: 'hello', images: [], at: Date.parse('2026-12-29T10:05:30.000Z') }],
      [],
      [{ id: 'queued-1', sessionId: 's', text: 'next', images: [], parts: null, queuedAt, pushed: true }],
    );
    expect((inFlight.sent[0] as { at?: number }).at).toBe(Date.parse('2026-12-29T10:05:30.000Z'));
    expect((inFlight.sent[1] as { at?: number }).at).toBe(Date.parse(queuedAt));

    const rows = drawnRows([
      { kind: 'note', id: 'n1', rank: 'note', noteKind: 'retry', text: 'Retry 1', body: 'first', family: 'waiting', audience: 'you', at: Date.parse('2026-12-29T10:07:00.000Z') } as TranscriptItem,
      { kind: 'note', id: 'n2', rank: 'note', noteKind: 'retry', text: 'Retry 2', body: 'second', family: 'waiting', audience: 'you', at: Date.parse('2026-12-29T10:08:00.000Z') } as TranscriptItem,
    ]);
    expect(rows).toHaveLength(1);
    const machine = rows[0]!;
    expect(machine.row).toBe('machine');
    if (machine.row === 'machine') {
      expect((machine.lines[0] as { at?: number }).at).toBe(Date.parse('2026-12-29T10:07:00.000Z'));
      expect((machine.lines[1] as { at?: number }).at).toBe(Date.parse('2026-12-29T10:08:00.000Z'));
    }
  });
});

describe('renders timestamps on every transcript item', () => {
  it('draws a formatted time element for messages, widgets, automated rows, tools, thoughts, system rows, and decision cards', async () => {
    setTouchScreen(false);
    const iso = todayIso();
    const at = Date.parse(iso);
    const expectedText = whenItAppeared(iso);

    const items: TranscriptItem[] = [
      { kind: 'message', id: 'u1', role: 'user', text: 'Hello', images: [], done: true, parentId: null, at } as TranscriptItem,
      { kind: 'message', id: 'a1', role: 'assistant', text: 'Hi there', images: [], done: true, parentId: null, at } as TranscriptItem,
      {
        kind: 'message',
        id: 'w1:presented',
        role: 'assistant',
        text: '```atelier-widget\n{"type":"metrics","items":[{"label":"Checks","value":"5"}]}\n```',
        images: [],
        widgets: [{ type: 'metrics', items: [{ label: 'Checks', value: '5' }] }],
        done: true,
        parentId: null,
        presentedBy: 'w1',
        at,
      } as TranscriptItem,
      {
        kind: 'message',
        id: 'auto1',
        role: 'user',
        text: 'Workflow moved to review',
        images: [],
        done: true,
        parentId: null,
        from: { kind: 'workflow', label: 'Workflow moved to review' },
        at,
      } as TranscriptItem,
      {
        kind: 'tool',
        id: 'tool1',
        name: 'Read',
        title: 'Read README.md',
        status: 'ok',
        seconds: 1,
        startedAt: at,
        endedAt: at + 1500,
        summary: null,
        parentId: null,
        diff: null,
        input: {},
        output: 'ok',
      },
      { kind: 'thinking', id: 'th1', text: 'Checking layout', done: true, parentId: null, at } as TranscriptItem,
      {
        kind: 'ask',
        id: 'ask-open',
        toolName: 'Bash',
        title: 'Run tests',
        options: [{ id: 'allow', label: 'Allow', kind: 'allow_once' }],
        chosen: null,
        parentId: null,
        askedBy: null,
        at,
      } as TranscriptItem,
      {
        kind: 'ask',
        id: 'ask-done',
        toolName: 'Bash',
        title: 'Run lint',
        options: [{ id: 'allow', label: 'Allow', kind: 'allow_once' }],
        chosen: 'allow',
        parentId: null,
        askedBy: null,
        at,
      } as TranscriptItem,
      {
        kind: 'question',
        id: 'q1',
        blocking: true,
        questions: [{
          id: 'choice',
          header: 'Choice',
          prompt: 'Pick one',
          selection: 'single',
          options: [{ id: 'opt-a', label: 'A', description: 'Option A' }],
          allowCustom: false,
          secret: false,
        }],
        answers: null,
        parentId: null,
        askedBy: null,
        at,
      },
      {
        kind: 'plan',
        id: 'p1',
        markdown: '1. Add timestamps',
        actions: [{ id: 'approve', label: 'Approve' }],
        status: 'proposed',
        actionId: null,
        feedback: null,
        parentId: null,
        askedBy: null,
        at,
      } as TranscriptItem,
    ];

    for (const item of items) {
      const { unmount } = render(<TranscriptRow item={item} sessionId="s" mentions={MENTIONS} onLook={LOOK} />);
      const time = screen.getByTestId('item-time');
      expect(time.tagName, `item ${item.kind}:${item.id}`).toBe('TIME');
      expect(time.getAttribute('dateTime'), `dateTime on ${item.kind}:${item.id}`).toBe(iso);
      expect(time.textContent, `text on ${item.kind}:${item.id}`).toBe(expectedText);
      unmount();
    }

    // Folded system message shows the newest line's time in the header and each line's time when opened.
    const t1 = new Date(at - 60_000).toISOString();
    const t2 = iso;
    const [machine] = drawnRows([
      { kind: 'note', id: 'n1', rank: 'note', noteKind: 'retry', text: 'Retry 1', body: 'first attempt', family: 'waiting', audience: 'you', at: Date.parse(t1) } as TranscriptItem,
      { kind: 'note', id: 'n2', rank: 'note', noteKind: 'retry', text: 'Retry 2', body: 'second attempt', family: 'waiting', audience: 'you', at: Date.parse(t2) } as TranscriptItem,
    ]);
    if (machine?.row !== 'machine') throw new Error('expected machine row');
    render(<SystemMessageLine row={machine} />);
    expect(screen.getByTestId('item-time').textContent).toBe(whenItAppeared(t2));
    fireEvent.click(screen.getByTestId('note-toggle'));
    expect(screen.getByText(new RegExp(whenItAppeared(t1)))).toBeTruthy();
    expect(screen.getAllByText(new RegExp(whenItAppeared(t2))).length).toBeGreaterThanOrEqual(2);
  });

  it('shows full localized date and time in the message context menu on desktop and touch', async () => {
    const iso = earlierDayIso();
    const at = Date.parse(iso);
    const full = new Date(at).toLocaleString();
    const message = { kind: 'message', id: 'm-menu', role: 'assistant', text: 'Hello world', images: [], done: true, parentId: null, at } as TranscriptItem;

    setTouchScreen(false);
    const { unmount } = render(<TranscriptRow item={message} sessionId="s" mentions={MENTIONS} onLook={LOOK} />);
    fireEvent.contextMenu(screen.getByTestId('assistant-message'), { clientX: 20, clientY: 20 });
    const desktopMenuTime = await screen.findByTestId('message-menu-time');
    expect(desktopMenuTime.textContent).toContain(full);
    unmount();

    setTouchScreen(true);
    render(<TranscriptRow item={message} sessionId="s" mentions={MENTIONS} onLook={LOOK} />);
    const button = screen.getByRole('button', { name: 'Message actions' });
    fireEvent.pointerDown(button, { pointerType: 'touch', button: 0 });
    fireEvent.click(button);
    const touchMenuTime = await screen.findByTestId('message-menu-time');
    expect(touchMenuTime.textContent).toContain(full);
  });
});

describe('keeps compact layout on desktop and touch', () => {
  it('shares the message footer row with Message actions on touch and keeps timestamps non-shrinking', () => {
    const iso = todayIso();
    const at = Date.parse(iso);
    setTouchScreen(true);
    render(
      <TranscriptRow
        item={{ kind: 'message', id: 'm-touch', role: 'assistant', text: 'Reply', images: [], done: true, parentId: null, at } as TranscriptItem}
        sessionId="s"
        mentions={MENTIONS}
        onLook={LOOK}
      />,
    );
    const footer = screen.getByTestId('message-footer');
    const time = within(footer).getByTestId('item-time');
    const actions = within(footer).getByRole('button', { name: 'Message actions' });
    expect(time.className).toContain('shrink-0');
    expect(time.className).toContain('tabular-nums');
    expect(actions).toBeTruthy();
  });
});

describe('handles missing, invalid, and earlier-day timestamps', () => {
  it('omits time for legacy items without timestamps and formats earlier days with the date', () => {
    setTouchScreen(false);
    const { unmount } = render(
      <TranscriptRow
        item={{ kind: 'message', id: 'm-legacy', role: 'assistant', text: 'Legacy', images: [], done: true, parentId: null } as TranscriptItem}
        sessionId="s"
        mentions={MENTIONS}
        onLook={LOOK}
      />,
    );
    expect(screen.queryByTestId('item-time')).toBeNull();
    unmount();

    const { unmount: unmountZero } = render(
      <TranscriptRow
        item={{ kind: 'thinking', id: 'th-zero', text: 'Old thought', done: true, parentId: null, at: 0 } as TranscriptItem}
        sessionId="s"
        mentions={MENTIONS}
        onLook={LOOK}
      />,
    );
    expect(screen.queryByTestId('item-time')).toBeNull();
    unmountZero();

    const oldIso = earlierDayIso();
    const oldAt = Date.parse(oldIso);
    render(
      <TranscriptRow
        item={{
          kind: 'tool',
          id: 't-long',
          name: 'Bash',
          title: 'x'.repeat(300),
          status: 'ok',
          seconds: 0,
          startedAt: oldAt,
          endedAt: oldAt,
          summary: null,
          parentId: null,
          diff: null,
          input: {},
          output: null,
        }}
        sessionId="s"
        mentions={MENTIONS}
        onLook={LOOK}
      />,
    );
    const time = screen.getByTestId('item-time');
    expect(time.textContent).toBe(whenItAppeared(oldIso));
    expect(time.className).toContain('shrink-0');
  });
});

describe('uses semantic time elements without breaking keyboard controls', () => {
  it('renders semantic time without nesting interactive buttons inside row toggles', () => {
    const iso = todayIso();
    const at = Date.parse(iso);
    setTouchScreen(false);
    render(
      <>
        <TranscriptRow
          item={{
            kind: 'tool',
            id: 't-kb',
            name: 'Read',
            title: 'Read file.ts',
            status: 'ok',
            seconds: 0,
            startedAt: at,
            endedAt: at + 500,
            summary: null,
            parentId: null,
            diff: null,
            input: { file_path: 'file.ts' },
            output: 'contents',
          }}
          sessionId="s"
          mentions={MENTIONS}
          onLook={LOOK}
        />
        <TranscriptRow
          item={{ kind: 'thinking', id: 'th-kb', text: 'Reasoning', done: true, parentId: null, at } as TranscriptItem}
          sessionId="s"
          mentions={MENTIONS}
          onLook={LOOK}
        />
      </>,
    );
    const toolToggle = screen.getByTestId('tool-toggle');
    expect(toolToggle.querySelector('button')).toBeNull();
    const thinkingToggle = screen.getByTestId('thinking-toggle');
    expect(thinkingToggle.querySelector('button')).toBeNull();
    const times = screen.getAllByTestId('item-time');
    expect(times).toHaveLength(2);
    for (const time of times) {
      expect(time.tagName).toBe('TIME');
      expect(time.getAttribute('dateTime')).toBe(iso);
    }
  });
});
