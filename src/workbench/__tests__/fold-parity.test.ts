import { describe, expect, it } from 'vitest';

import { EMPTY, foldAll, reduce } from '@/workbench/fold';
import type { WbpEvent } from '@/workbench/protocol';

type Payload<T> = T extends unknown ? Omit<T, 'seq' | 'sessionId' | 'at'> : never;

let nextSeq = 0;
function evt(payload: Payload<WbpEvent>): WbpEvent {
  nextSeq += 1;
  return { ...payload, seq: nextSeq, sessionId: 'chat-parity', at: '2026-12-31T00:00:00.000Z' } as WbpEvent;
}

describe('foldAll and reduce parity on edge cases', () => {
  it('folds prompt.queued and prompt.released identically in foldAll and reduce', () => {
    const log: WbpEvent[] = [
      evt({
        type: 'prompt.queued',
        message: { id: 'q1', sessionId: 'chat-parity', text: 'first', images: [], parts: null, queuedAt: '2026-12-31T00:00:01.000Z' },
      }),
      evt({
        type: 'prompt.queued',
        message: { id: 'q2', sessionId: 'chat-parity', text: 'second', images: [], parts: null, queuedAt: '2026-12-31T00:00:02.000Z' },
      }),
      evt({
        type: 'prompt.queued',
        first: true,
        message: { id: 'q2', sessionId: 'chat-parity', text: 'second urgent', images: [], parts: null, queuedAt: '2026-12-31T00:00:02.000Z' },
      }),
      evt({ type: 'prompt.released', queuedId: 'q1', reason: 'dropped' }),
    ];

    expect(foldAll(log)).toEqual(log.reduce(reduce, EMPTY));
    expect(foldAll(log).queued.map((q) => q.id)).toEqual(['q2']);
  });

  it('deduplicates repeated message.started ids identically in foldAll and reduce', () => {
    const log: WbpEvent[] = [
      evt({ type: 'message.started', messageId: 'm1', role: 'user' }),
      evt({ type: 'text.delta', messageId: 'm1', text: 'first attempt' }),
      evt({ type: 'message.started', messageId: 'm1', role: 'user' }),
      evt({ type: 'text.delta', messageId: 'm1', text: 'second attempt' }),
      evt({ type: 'message.completed', messageId: 'm1' }),
    ];

    expect(foldAll(log)).toEqual(log.reduce(reduce, EMPTY));
    expect(foldAll(log).items.filter((i) => i.kind === 'message' && i.id === 'm1')).toHaveLength(1);
  });

  it('preserves ask.permission execution context and keeps agents attached after dormant transitions', () => {
    const execution = {
      conversationId: 'child-1',
      actorId: 'worker-1',
      actorName: 'Worker',
      parentActorId: 'root',
      operationId: 'op-1',
      parentOperationId: 'op-1',
    };
    const log: WbpEvent[] = [
      evt({ type: 'agent.started', agentId: 'a1', toolCallId: 'op-1', kind: 'subagent', what: 'first run', agentType: 'Scout', model: null }),
      evt({ type: 'session.state', state: 'dormant', label: 'Closed' }),
      evt({ type: 'agent.started', agentId: 'a2', toolCallId: 'op-2', kind: 'subagent', what: 'second run', agentType: 'Scout', model: null }),
      evt({
        type: 'ask.permission',
        askId: 'ask-1',
        toolName: 'Bash',
        input: {},
        title: 'Run tests',
        options: [],
        parentToolCallId: 'op-2',
        execution,
      }),
    ];

    const viaFoldAll = foldAll(log);
    const viaReduce = log.reduce(reduce, EMPTY);
    expect(viaFoldAll).toEqual(viaReduce);
    expect(viaFoldAll.agents.map((a) => a.id)).toEqual(['a1', 'a2']);
    expect(viaFoldAll.items[0]).toMatchObject({ kind: 'ask', id: 'ask-1', execution });
  });
});
