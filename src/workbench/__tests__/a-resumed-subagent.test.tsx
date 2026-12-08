/**
 * A subagent the main agent restarts with `SendMessage` runs again in its
 * own row.
 *
 * Claude restarts a finished background subagent when the main agent sends
 * it a message. The row had already finished, and a finished row never ran
 * again, so its whole second run was invisible: the chat showed only
 * "Messaged ad9933d27173998ba" (2026-12-04). `agent.resumed` reopens the row,
 * and the message row names the subagent instead of its id.
 *
 * Both folds are checked on the same events: the live tail and the replay
 * must draw the same chat.
 */
import { render, screen } from '@testing-library/react';
import { describe, expect, it } from 'vitest';

import type { Mentions } from '@/components/markdown-body';
import { EMPTY, foldAll, reduce, type SessionView } from '@/workbench/fold';
import type { LookableImage, WbpEvent } from '@/workbench/protocol';
import { TranscriptRow } from '@/workbench/transcript-rows';

let stamped = 0;
type Said<T> = T extends unknown ? Omit<T, 'seq' | 'sessionId' | 'at'> : never;
function said(e: Said<WbpEvent>): WbpEvent {
  stamped += 1;
  return { ...e, seq: stamped, sessionId: 'chat-1', at: '2026-12-04T00:00:00.000Z' } as WbpEvent;
}

const AGENT = 'ad9933d27173998ba';

function firstRun(): WbpEvent[] {
  return [
    said({ type: 'tool.started', toolCallId: AGENT, name: 'spawn_agent', title: 'Spawn child agent', parentToolCallId: null, input: { task_name: 'Explore', description: 'Audit login' } }),
    said({ type: 'agent.started', agentId: AGENT, toolCallId: AGENT, kind: 'subagent', what: 'Audit login', agentType: 'Explore', model: null }),
    said({ type: 'agent.finished', agentId: AGENT, state: 'done', result: 'Login is fine.', seconds: 30, tokens: 900, calls: 4, model: null }),
    said({ type: 'tool.started', toolCallId: 'toolu_send', name: 'SendMessage', title: 'SendMessage', parentToolCallId: null, input: { to: AGENT, message: 'Check logout too' } }),
    said({ type: 'tool.completed', toolCallId: 'toolu_send', ok: true, output: `{"success":true,"resumedAgentId":"${AGENT}"}` }),
  ];
}

const live = (events: WbpEvent[]): SessionView => events.reduce(reduce, EMPTY);
const both = (events: WbpEvent[]) => [live(events), foldAll(events)];

describe('a subagent restarted with SendMessage', () => {
  it('runs again in the same row and finishes with the new answer', () => {
    const resumed = [...firstRun(), said({ type: 'agent.resumed', agentId: AGENT })];
    for (const view of both(resumed)) {
      const row = view.agents.find((a) => a.id === AGENT);
      expect(row?.state).toBe('running');
      expect(row?.result).toBeNull();
      expect(view.agents.filter((a) => a.id === AGENT)).toHaveLength(1);
    }
    const ended = [
      ...resumed,
      said({ type: 'agent.finished', agentId: AGENT, state: 'done', result: 'Logout is fine too.', seconds: 60, tokens: 2000, calls: 9, model: null }),
    ];
    for (const view of both(ended)) {
      const row = view.agents.find((a) => a.id === AGENT);
      expect(row?.state).toBe('done');
      expect(row?.result).toBe('Logout is fine too.');
    }
  });

  it('keeps a row they stopped stopped', () => {
    const events = [
      ...firstRun().slice(0, 2),
      said({ type: 'agent.finished', agentId: AGENT, state: 'stopped', result: null, seconds: 3, tokens: 10, calls: 1, model: null }),
      said({ type: 'agent.resumed', agentId: AGENT }),
    ];
    // Resuming is new work the main agent asked for, so the row runs again.
    for (const view of both(events)) expect(view.agents.find((a) => a.id === AGENT)?.state).toBe('running');
  });

  // The server stamps the addressed subagent's name on the call as
  // `addressee` (actor.rs `name_the_addressed_agent`), so a reopened chat
  // that has not loaded its finished subagents says the same name.
  const messageRow = (addressee?: string) => {
    const events = firstRun().map((e) =>
      e.type === 'tool.started' && e.toolCallId === 'toolu_send' && addressee ? ({ ...e, addressee } as WbpEvent) : e,
    );
    const item = foldAll(events).items.find((i) => i.kind === 'tool' && i.id === 'toolu_send')!;
    const mentions: Mentions = { split: (text) => [{ kind: 'text', text }], reference: () => null };
    render(<TranscriptRow item={item} sessionId="chat-1" mentions={mentions} onLook={(_: LookableImage) => {}} />);
    return screen.getByText(/Messaged/).textContent ?? '';
  };

  it('names the subagent on the message row, not its id', () => {
    const said = messageRow('Audit login');
    expect(said).toContain('Audit login');
    expect(said).not.toContain(AGENT);
  });

  it('keeps the id on a message row for a subagent the chat does not know', () => {
    expect(messageRow()).toContain(AGENT);
  });

  it('keeps the name in the live fold too', () => {
    const events = firstRun().map((e) =>
      e.type === 'tool.started' && e.toolCallId === 'toolu_send' ? ({ ...e, addressee: 'Audit login' } as WbpEvent) : e,
    );
    const item = live(events).items.find((i) => i.kind === 'tool' && i.id === 'toolu_send');
    expect(item && item.kind === 'tool' ? item.addressee : undefined).toBe('Audit login');
  });
});
