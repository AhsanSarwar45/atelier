import { describe, expect, it } from 'vitest';

import { EMPTY, foldAll, reduce, type SessionView } from '@/workbench/fold';
import type { WbpEvent } from '@/workbench/protocol';

type Payload<T> = T extends unknown ? Omit<T, 'seq' | 'sessionId' | 'at'> : never;

let nextSeq = 0;
function evt(payload: Payload<WbpEvent>): WbpEvent {
  nextSeq += 1;
  return { ...payload, seq: nextSeq, sessionId: 'chat-char', at: '2026-12-31T00:00:00.000Z' } as WbpEvent;
}

describe('fold characterisation', () => {
  it('leaves the input view and untouched item references unchanged across reduce', () => {
    const start = foldAll([
      evt({ type: 'message.started', messageId: 'm1', role: 'user' }),
      evt({ type: 'text.delta', messageId: 'm1', text: 'hello' }),
      evt({ type: 'message.completed', messageId: 'm1' }),
      evt({ type: 'message.started', messageId: 'm2', role: 'assistant' }),
      evt({ type: 'text.delta', messageId: 'm2', text: 'hi' }),
    ]);

    const firstBefore = start.items[0];
    const itemsBefore = start.items;
    const after = reduce(start, evt({ type: 'text.delta', messageId: 'm2', text: ' there' }));

    expect(after).not.toBe(start);
    expect(after.items).not.toBe(itemsBefore);
    expect(start.items).toBe(itemsBefore);
    expect(after.items[0]).toBe(firstBefore);
    expect(after.items[1]).toMatchObject({ kind: 'message', id: 'm2', text: 'hi there' });
    expect(start.items[1]).toMatchObject({ kind: 'message', id: 'm2', text: 'hi' });
  });

  it('keeps subagent lifecycle, progress, resume, and finish identical between reduce and foldAll', () => {
    const log: WbpEvent[] = [
      evt({
        type: 'agent.started',
        agentId: 'ag-1',
        toolCallId: null,
        kind: 'subagent',
        what: 'search codebase',
        agentType: 'Scout',
        model: null,
      }),
      evt({ type: 'agent.identified', agentId: 'ag-1', agentType: 'Scout', model: 'sonnet', effort: 'high' }),
      evt({ type: 'agent.progress', agentId: 'ag-1', tokens: 120, calls: 2, seconds: 4, doing: 'reading' }),
      evt({ type: 'agent.relayed', agentId: 'ag-1', text: 'check tests' }),
      evt({ type: 'agent.finished', agentId: 'ag-1', state: 'done', result: 'found 3 files', seconds: 5, tokens: 150, calls: 3, model: 'sonnet' }),
      evt({ type: 'agent.resumed', agentId: 'ag-1' }),
      evt({ type: 'agent.progress', agentId: 'ag-1', tokens: 240, calls: 4, seconds: 9, doing: 'verifying' }),
      evt({ type: 'agent.finished', agentId: 'ag-1', state: 'done', result: 'verified', seconds: 10, tokens: 260, calls: 5, model: 'sonnet' }),
    ];

    const viaFoldAll = foldAll(log);
    const viaReduce = log.reduce(reduce, EMPTY);
    expect(viaFoldAll).toEqual(viaReduce);
    expect(viaFoldAll.agents).toHaveLength(1);
    expect(viaFoldAll.agents[0]).toMatchObject({ id: 'ag-1', state: 'done', tokens: 260, calls: 5, result: 'verified' });
  });

  it('keeps images, comparisons, widgets, retractions, and provider messages identical', () => {
    const log: WbpEvent[] = [
      evt({ type: 'message.started', messageId: 'm1', role: 'assistant' }),
      evt({ type: 'image', messageId: 'm1', image: { asset: 'img-1', dataUrl: '', mime: 'image/png', alt: 'shot' } }),
      evt({
        type: 'image.compare',
        messageId: 'm1',
        comparison: {
          mode: 'side_by_side',
          before: { asset: 'b1', dataUrl: '', mime: 'image/png', alt: 'before' },
          after: { asset: 'a1', dataUrl: '', mime: 'image/png', alt: 'after' },
        },
      }),
      evt({
        type: 'widget',
        messageId: 'm1',
        widget: { type: 'metrics', items: [{ label: 'LOC', value: '100' }] },
      }),
      evt({ type: 'message.completed', messageId: 'm1' }),
      evt({ type: 'message.started', messageId: 'm-drop', role: 'assistant' }),
      evt({ type: 'text.delta', messageId: 'm-drop', text: 'retracted' }),
      evt({ type: 'message.retracted', messageId: 'm-drop' }),
      evt({
        type: 'provider.message',
        signal: {
          id: 'rate:session',
          kind: 'rate_limit',
          phase: 'active',
          severity: 'warning',
          scope: 'session',
          detail: 'limit reached',
          retryAt: '2026-12-31T01:00:00.000Z',
        },
      }),
    ];

    const viaFoldAll: SessionView = foldAll(log);
    const viaReduce: SessionView = log.reduce(reduce, EMPTY);
    expect(viaFoldAll).toEqual(viaReduce);
    expect(viaFoldAll.items.some((item) => item.kind === 'message' && item.id === 'm-drop')).toBe(false);
  });
});
