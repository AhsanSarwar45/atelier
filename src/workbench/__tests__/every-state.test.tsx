/**
 * Every state a chat can be in, against every place it is drawn.
 *
 * The manager's ask, 2026-08-21: "make sure that under every permutation, the
 * status is shown correctly everywhere. that the badge and the message in chat
 * for in progress operations show correctly in all circumstance." So the cases
 * below are the cells of that grid rather than a list of functions — where the
 * chat is open, what it is doing, and for each cell the three things the user
 * sees at once: the mark on the row, the badge beside it, and the line at the
 * foot of the chat.
 *
 * The grid is:
 *
 * - **open in** — only this app (a chat of ours), a terminal, another program.
 * - **doing** — each of our own driver's ten states; and for an external
 *   session, what its client reports and what the end of its transcript says.
 * - **drawn on** — the mark (chat-state.ts, drawn by chat-state-chip.tsx on the
 *   list, in the bar and on a board card), the badge beside it, the line under
 *   the last message (working-line.ts), and the line where the writing box
 *   would be (externalSessionLine).
 *
 * The shapes a record's end can take are ground rather than invention: they
 * were counted over every record on this machine and set against the kit's own
 * reader, and the table of them is docs/agent-workbench.md §6.3.5 (bw-96is.27).
 */
import { cleanup, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it } from 'vitest';

import { withLive } from '@/workbench/chat-sidebar';
import {
  DOING_WORD,
  RECORD_QUIET_MS,
  answerOwed,
  chatState,
  externalDoing,
  externalSessionLine,
  withoutActivity,
  isWorking,
  type ChatState,
  type Doing,
  type ExternalSession,
} from '@/workbench/chat-state';
import { ChatStateChip } from '@/workbench/chat-state-chip';
import { liveState, type LiveSession } from '@/workbench/live';
import type { RestoreRow, SessionState } from '@/workbench/protocol';
import { workingLine } from '@/workbench/working-line';

afterEach(cleanup);

const NOW = 1_787_138_400_000;
/** When the turn on screen began, for every cell that counts seconds. */
const BEGAN = NOW - 42_000;

function openElsewhere(over: Partial<ExternalSession> = {}): ExternalSession {
  return { id: 'ef56704b', client: 'terminal', doing: 'working', since: BEGAN, ...over };
}

/** What the row and the bar draw: the chip, or nothing at all. */
function mark(state: ChatState): { word: string | null; moving: boolean } {
  render(<ChatStateChip state={state} testId="cell" />);
  const chip = screen.queryByTestId('cell');
  if (!chip) return { word: null, moving: false };
  return { word: chip.getAttribute('data-word'), moving: chip.getAttribute('data-working') === 'yes' };
}

/** What the body draws under the last message, in the words of whoever owes it. */
function body(state: ChatState, over: Partial<Parameters<typeof workingLine>[0]> = {}) {
  return workingLine({
    busy: false,
    label: '',
    since: null,
    waiting: false,
    thought: 0,
    state,
    running: null,
    ...over,
  });
}

/** A user line, the way the kit writes one. */
function person(content: unknown, over: Record<string, unknown> = {}) {
  return { type: 'user', message: { role: 'user', content }, ...over };
}

/** An assistant line, the way the kit writes one. */
function agent(content: unknown[]) {
  return { type: 'assistant', message: { role: 'assistant', content } };
}

// ---------------------------------------------------------------------------
// Nobody else holds it: a chat of ours, in each of its ten states.
// ---------------------------------------------------------------------------

describe('a chat of ours, nobody else in it', () => {
  const cells: Array<[SessionState, string, boolean, boolean]> = [
    // state, word, mark moves, counts seconds
    ['starting', 'Coming back', true, true],
    ['thinking', 'Thinking', true, true],
    ['streaming', 'Answering', true, true],
    ['running_tool', 'Running', true, true],
    ['waiting_permission', 'Waiting for you', false, true],
    ['idle', 'Ready', false, false],
    ['stopped', 'Stopped', false, false],
    ['errored', 'Failed', false, false],
    ['dormant', 'Asleep', false, false],
  ];

  for (const [state, word, moving, counts] of cells) {
    it(`${state}: the mark says "${word}"${moving ? ' and moves' : ''}, and no badge`, () => {
      const read = chatState({ state, since: BEGAN });
      expect(read.word).toBe(word);
      expect(read.working).toBe(moving);
      expect(read.external).toBeNull();
      expect(read.since).toBe(counts ? BEGAN : null);
      expect(mark(read)).toEqual({ word, moving });
    });
  }

  it('starting: a chat nothing has been said in draws no chip clock and no line', () => {
    // The state is published for two different things — a conversation being
    // woken, and a chat made a second ago that has never been asked anything —
    // and only the first is coming back from anywhere. The second drew
    // `Starting 0s` under a blank chat and `Coming back 6s` on the row beside
    // it, counting from the moment the chat came into being.
    const read = chatState({ state: 'starting', label: '', since: BEGAN, spokenIn: false });
    expect(read.word).toBe('Ready');
    expect(read.working).toBe(false);
    expect(read.since, 'the row left a clock running').toBeNull();
    expect(mark(read)).toEqual({ word: 'Ready', moving: false });
    expect(body(read), 'the foot of the chat drew a turn that was never in flight').toBeNull();
  });

  it('thinking: the driver\'s own word beats the state\'s, on the row as in the bar', () => {
    const read = chatState({ state: 'thinking', label: 'Pulling the branch apart', since: BEGAN });
    expect(read.word).toBe('Pulling the branch apart');
    expect(mark(read).word).toBe('Pulling the branch apart');
  });

  it('running_tool: the body draws the driver\'s line while the turn is in flight', () => {
    const read = chatState({ state: 'running_tool', label: 'Reading', since: BEGAN });
    expect(body(read, { busy: true, label: 'Reading', since: BEGAN })).toEqual({
      label: 'Reading',
      // A chat of ours has nothing beyond its own word to add.
      detail: null,
      // Nor a measured compaction length: only a summarising chat carries one.
      typicalMs: null,
      // What it is, as well as what it says it is: the line draws a bar for one
      // of these and a clock for the rest (bw-jaoz.14.5).
      doing: 'running',
      since: BEGAN,
      // Nothing said when the turn began, so there is no second number.
      turn: null,
      reported: 0,
      waiting: false,
      thought: 0,
    });
  });

  it('waiting_permission: the body draws the waiting mark, not the working one', () => {
    const read = chatState({ state: 'waiting_permission', since: BEGAN });
    const line = body(read, { busy: true, label: 'Waiting for you', since: BEGAN, waiting: true });
    expect(line?.waiting).toBe(true);
  });

  it('idle: nothing is drawn under the last message', () => {
    expect(body(chatState({ state: 'idle' }))).toBeNull();
  });

  it('a chat that is asleep: it says Asleep and the body is still', () => {
    // Where a closed chat lands. Closing one is closing the terminal it ran in
    // (the manager, 2026-08-26), so it gets this word and no word of its own.
    const read = chatState({ state: 'dormant' });
    expect(read.word).toBe('Asleep');
    expect(read.working).toBe(false);
    expect(body(read)).toBeNull();
  });
});

// ---------------------------------------------------------------------------
// An external session: the two kinds of client against the three things
// they can be doing.
// ---------------------------------------------------------------------------

describe('the mark beside the word', () => {
  const EVERY: SessionState[] = [
    'starting',
    'idle',
    'thinking',
    'streaming',
    'running_tool',
    'waiting_permission',
    'stopped',
    'errored',
    'dormant',
  ];

  it('stands beside every state and not only the two that move', () => {
    // A chat at rest was a bare word in a pill, on a line where every chip
    // beside it carries a mark. And "Stopped", "Failed" and "Asleep" all
    // looked alike until they were read (bw-ja9l.12).
    const seen = new Set<string>();
    for (const state of EVERY) {
      const read = chatState({ state, since: BEGAN });
      render(<ChatStateChip state={read} testId="cell" />);
      const drawn = screen.getByTestId('cell').querySelector('[data-mark]');
      expect(drawn, `${state} draws a mark`).not.toBeNull();
      expect(drawn?.getAttribute('data-mark'), `${state} names it`).toBe(read.mark);
      seen.add(drawn?.getAttribute('class') ?? '');
      cleanup();
    }

    // Ten states, but not ten marks: the four that are working share one, which
    // is the point of the mark — the standing, not the verb.
    expect(seen.size, 'a state at rest is told from a state that failed').toBeGreaterThan(4);
  });

  it('is the only thing that moves, and only while something is happening', () => {
    const moving = (state: SessionState): boolean => {
      render(<ChatStateChip state={chatState({ state, since: BEGAN })} testId="cell" />);
      const drawn = screen.getByTestId('cell').querySelector('[data-mark]');
      const cls = drawn?.getAttribute('class') ?? '';
      cleanup();
      return /animate-/.test(cls);
    };

    expect(moving('running_tool'), 'a chat mid-turn must not look still').toBe(true);
    expect(moving('waiting_permission'), 'nor one asking him something').toBe(true);
    expect(moving('idle'), 'a chat at rest must not twitch').toBe(false);
    expect(moving('errored')).toBe(false);
    expect(moving('dormant')).toBe(false);
  });
});

describe('a chat open in another program', () => {
  for (const client of ['terminal', 'program'] as const) {
    it(`${client}, working: the mark says Working and counts, and the badge stands beside it`, () => {
      const read = chatState({ state: 'dormant', externalSession: openElsewhere({ client, doing: 'working' }) });
      expect(read).toEqual({
        working: true,
        waiting: false,
        doing: 'working',
        word: 'Working',
        // Plainly busy and nothing on the machine saying at what: the honest
        // word, worked out from the record rather than told to us.
        detail: null,
        told: false,
        mark: 'working',
        since: BEGAN,
        // The client reported one clock and no turn start.
        turnSince: null,
        external: { client },
      });
      expect(mark(read)).toEqual({ word: 'Working', moving: true });
    });

    it(`${client}, idle: the mark says Idle and counts nothing, and the external session is still read`, () => {
      const read = chatState({ state: 'dormant', externalSession: openElsewhere({ client, doing: 'idle', since: null }) });
      expect(read.word).toBe('Idle');
      expect(read.working).toBe(false);
      expect(read.since).toBeNull();
      expect(read.external).toEqual({ client });
      expect(mark(read)).toEqual({ word: 'Idle', moving: false });
    });

    it(`${client}, nothing known: no mark at all, and only the external session to report`, () => {
      const read = chatState({ state: 'dormant', externalSession: openElsewhere({ client, doing: 'unknown', since: null }) });
      expect(read.word).toBe('');
      expect(read.working).toBe(false);
      expect(read.external).toEqual({ client });
      // The chip draws nothing rather than an empty pill. Where it is open is
      // still read off the state — the rail draws that beside the name.
      expect(mark(read).word).toBeNull();
    });
  }

  it('an external session beats our own asleep: a terminal mid-turn is never drawn Asleep', () => {
    const read = chatState({ state: 'dormant', externalSession: openElsewhere({ doing: 'working' }) });
    expect(read.word).toBe('Working');
  });

  it('external and working: the body draws the other session\'s turn, and never the waiting mark', () => {
    const read = chatState({ state: 'dormant', externalSession: openElsewhere({ doing: 'working' }) });
    const line = body(read);
    expect(line).toEqual({
      label: 'Working',
      detail: null,
      typicalMs: null,
      doing: 'working',
      since: BEGAN,
      turn: null,
      reported: 0,
      waiting: false,
      thought: 0,
    });
  });

  it('external and working a command: the body names the command they are running', () => {
    const read = chatState({ state: 'dormant', externalSession: openElsewhere({ doing: 'working' }) });
    expect(body(read, { running: { title: 'rg --files', seconds: 7 } })).toEqual({
      label: 'rg --files',
      detail: null,
      typicalMs: null,
      doing: 'working',
      since: BEGAN,
      turn: null,
      reported: 7,
      waiting: false,
      thought: 0,
    });
  });

  it('external and idle: the body draws nothing at all', () => {
    expect(body(chatState({ state: 'dormant', externalSession: openElsewhere({ doing: 'idle', since: null }) }))).toBeNull();
  });

  it('external: the line in place of the message input says where it is open, and adds working only when it is', () => {
    const busy = chatState({ state: 'dormant', externalSession: openElsewhere({ client: 'terminal', doing: 'working' }) });
    const quiet = chatState({ state: 'dormant', externalSession: openElsewhere({ client: 'terminal', doing: 'idle', since: null }) });
    expect(externalSessionLine(busy)).toContain('terminal, and is working in it now');
    expect(externalSessionLine(quiet)).toContain('terminal.');
    expect(externalSessionLine(quiet)).not.toContain('working');
  });

  it('the facts went stale: the badge survives, the mark and its clock do not', () => {
    const read = chatState({ state: 'dormant', externalSession: withoutActivity(openElsewhere({ doing: 'working' })) });
    expect(read.external).toEqual({ client: 'terminal' });
    expect(read.word).toBe('');
    expect(read.since).toBeNull();
    expect(body(read)).toBeNull();
  });

  it('a client that died mid-turn: no external session, so it is our own chat again', () => {
    // The sidecar drops it from the running set, so no `externalSession` reaches here at
    // all — and the row falls back to what our own side knows, which is asleep.
    const read = chatState({ state: 'dormant', externalSession: null });
    expect(read.word).toBe('Asleep');
    expect(read.external).toBeNull();
  });
});

// ---------------------------------------------------------------------------
// What an external session is doing, from the two available signals.
// ---------------------------------------------------------------------------

describe('what the machine says an external session is doing', () => {
  const base = { status: null, statusAt: null, recordMovedAt: NOW, owed: false, burstAt: null, now: NOW };

  it('its own process says busy: working, from the moment it said so', () => {
    expect(externalDoing({ ...base, status: 'busy', statusAt: BEGAN })).toEqual({
      doing: 'working',
      since: BEGAN,
      turnSince: null,
    });
  });

  it('its own process says idle: idle, whatever the record looks like', () => {
    expect(externalDoing({ ...base, status: 'idle', owed: true })).toEqual({ doing: 'idle', since: null, turnSince: null });
  });

  it('no word from the process, a turn in flight: working', () => {
    expect(externalDoing({ ...base, owed: true, recordMovedAt: NOW - 600_000 }).doing).toBe('working');
  });

  it('no word, nothing owed, the record just moved: working', () => {
    expect(externalDoing({ ...base, recordMovedAt: NOW - 1_000 }).doing).toBe('working');
  });

  it('no word, nothing owed, the record quiet past the window: idle', () => {
    expect(externalDoing({ ...base, recordMovedAt: NOW - RECORD_QUIET_MS - 1 }).doing).toBe('idle');
  });

  it('no word and no record: nothing is claimed', () => {
    expect(externalDoing({ ...base, recordMovedAt: null })).toEqual({ doing: 'unknown', since: null, turnSince: null });
  });

  it('the turn counts from where the burst began, and the step from the last write', () => {
    const read = externalDoing({ ...base, owed: true, burstAt: BEGAN, recordMovedAt: NOW });
    expect(read.since, 'the step must not carry the whole turn').toBe(NOW);
    expect(read.turnSince, 'the turn must survive the split, only quieter').toBe(BEGAN);
  });
});

// ---------------------------------------------------------------------------
// The end of a record, shape by shape. Ground: docs/agent-workbench.md §6.3.5.
// ---------------------------------------------------------------------------

describe('the last thing written in a record', () => {
  it('the person typed something: an answer is owed', () => {
    expect(answerOwed(person('run the tests'))).toBe(true);
  });

  it('the person typed something, in blocks: an answer is owed', () => {
    expect(answerOwed(person([{ type: 'text', text: 'run the tests' }]))).toBe(true);
  });

  it('the person sent a picture and no words: an answer is owed', () => {
    expect(answerOwed(person([{ type: 'image', source: {} }]))).toBe(true);
  });

  it('a tool answered back: the turn goes on', () => {
    expect(answerOwed(person([{ type: 'tool_result', tool_use_id: 'x', content: 'ok' }]))).toBe(true);
  });

  it('a command that was refused: the agent still owes the next word', () => {
    expect(
      answerOwed(
        person([{ type: 'tool_result', tool_use_id: 'x', is_error: true, content: 'The user doesn\'t want to proceed' }]),
      ),
    ).toBe(true);
  });

  it('a turn the person stopped: nothing is owed', () => {
    expect(answerOwed(person([{ type: 'text', text: '[Request interrupted by user]' }]))).toBe(false);
  });

  it('a tool call the person stopped: nothing is owed', () => {
    expect(answerOwed(person([{ type: 'text', text: '[Request interrupted by user for tool use]' }]))).toBe(false);
  });

  it('a slash command the person typed: its echo owes nothing', () => {
    expect(answerOwed(person('<command-name>/compact</command-name>'))).toBe(false);
  });

  it('what that command printed: owes nothing either', () => {
    expect(answerOwed(person('<local-command-stdout>Compacted </local-command-stdout>'))).toBe(false);
  });

  it('a record the tool rewrote under us: the summary it left owes nothing by itself', () => {
    expect(answerOwed(person('This session is being continued…', { isCompactSummary: true }))).toBe(false);
  });

  it('and the prompt after that rewrite is owed as any other', () => {
    expect(answerOwed(person('carry on'))).toBe(true);
  });

  it('a subagent finished and said so: the agent is expected to answer it', () => {
    expect(answerOwed(person('<task-notification> <task-id>b01og</task-id> done'))).toBe(true);
  });

  it('the agent asked for a tool: an answer is owed', () => {
    expect(answerOwed(agent([{ type: 'tool_use', id: 'a', name: 'Bash', input: {} }]))).toBe(true);
  });

  it('the agent said a word and then asked for a tool: an answer is owed', () => {
    expect(
      answerOwed(agent([{ type: 'text', text: 'Reading it now.' }, { type: 'tool_use', id: 'a', name: 'Bash', input: {} }])),
    ).toBe(true);
  });

  it('the agent only thought: the turn is still in flight', () => {
    expect(answerOwed(agent([{ type: 'thinking', thinking: 'the file is…' }]))).toBe(true);
  });

  it('the agent thought and then said its piece: the turn is over', () => {
    expect(answerOwed(agent([{ type: 'thinking', thinking: '…' }, { type: 'text', text: 'Done.' }]))).toBe(false);
  });

  it('the agent said its piece: the turn is over', () => {
    expect(answerOwed(agent([{ type: 'text', text: 'Done.' }]))).toBe(false);
  });

  it('the turn failed and the kit wrote the error as the answer: the turn is over', () => {
    expect(answerOwed({ ...agent([{ type: 'text', text: 'API Error: 500' }]), isApiErrorMessage: true })).toBe(false);
  });

  it('nothing could be read at all: no claim, and the quiet timer decides', () => {
    expect(answerOwed(null)).toBe(false);
  });
});

// ---------------------------------------------------------------------------
// The two ends joined: what the user sees for an external session whose
// only evidence is the end of its transcript.
// ---------------------------------------------------------------------------

describe('an external session read from its transcript alone', () => {
  // The burst is a separate argument because it is a separate fact: a step
  // that started a minute ago can sit inside a turn that started an hour ago,
  // and a fixture that ties them together cannot show the two clocks apart.
  function readFrom(last: unknown, movedAt: number, burstAt = BEGAN): ChatState {
    const doing = externalDoing({
      status: null,
      statusAt: null,
      recordMovedAt: movedAt,
      owed: answerOwed(last as never),
      burstAt,
      now: NOW,
    });
    return chatState({
      state: 'dormant',
      externalSession: { id: 'ef56704b', client: 'terminal', ...doing },
    });
  }

  it('mid-think, and quiet for a minute: still Working, and the body still moves', () => {
    const read = readFrom(agent([{ type: 'thinking', thinking: '…' }]), NOW - 60_000, NOW - 1_800_000);
    expect(read.working).toBe(true);
    expect(read.word).toBe('Working');
    // The last line written is where the step began; the burst behind it is the
    // quiet number, and it is far enough back to be worth saying.
    expect(read.since).toBe(NOW - 60_000);
    expect(read.turnSince).toBe(NOW - 1_800_000);
    expect(body(read)).not.toBeNull();
  });

  it('a turn the person stopped an hour ago: Idle, and the body is still', () => {
    const read = readFrom(person([{ type: 'text', text: '[Request interrupted by user]' }]), NOW - 3_600_000);
    expect(read.working).toBe(false);
    expect(read.word).toBe('Idle');
    expect(body(read)).toBeNull();
  });

  it('a slash command typed an hour ago: Idle, not Working for ever', () => {
    const read = readFrom(person('<command-name>/compact</command-name>'), NOW - 3_600_000);
    expect(read.word).toBe('Idle');
  });

  it('a slash command typed a moment ago: still Working, because the record just moved', () => {
    const read = readFrom(person('<command-name>/compact</command-name>'), NOW - 1_000);
    expect(read.word).toBe('Working');
  });

  it('an answer finished an hour ago: Idle, and the badge is all that is left', () => {
    const read = readFrom(agent([{ type: 'text', text: 'Done.' }]), NOW - 3_600_000);
    expect(read.word).toBe('Idle');
    expect(read.external).toEqual({ client: 'terminal' });
  });

  it('a command in flight an hour into it: Working, because the tool is still out', () => {
    const read = readFrom(agent([{ type: 'tool_use', id: 'a', name: 'Bash', input: {} }]), NOW - 3_600_000);
    expect(read.word).toBe('Working');
  });
});

// ---------------------------------------------------------------------------
// The same chat, on the row and in the bar above it. The list is fetched once
// and everything after it arrives on the live stream, so the row and the bar
// only agree if that stream's word and clock reach the row (bw-96is.31).
// ---------------------------------------------------------------------------

describe('the row and the bar say the same thing', () => {
  const PROJECT = 'p1';

  function live(over: Partial<LiveSession> = {}): LiveSession {
    return {
      id: 's1',
      provider: 'claude',
      model: null,
      externalId: null,
      projectId: PROJECT,
      projectPath: '/home/me/project',
      cwd: '/home/me/project',
      title: 'A chat of ours',
      state: 'running_tool',
      activity: 'Pulling the branch apart',
      waitingFor: null,
      busySince: new Date(BEGAN).toISOString(),
      lastActiveAt: new Date(NOW).toISOString(),
      lastSpokeAt: null,
      startedAt: new Date(BEGAN).toISOString(),
      ...over,
    };
  }

  function listed(over: Partial<RestoreRow> = {}): RestoreRow {
    return {
      sessionId: 's1',
      externalId: null,
      provider: 'claude',
      title: 'A chat of ours',
      // Every row the server sends is named (protocol.ts, RestoreRow.name).
      name: over.name ?? over.title ?? 'A chat of ours',
      lastActiveAt: new Date(BEGAN).toISOString(),
      state: 'dormant',
      origin: 'app',
      projectId: PROJECT,
      cwdHint: '/home/me/project',
      folder: 'project',
      branch: null,
      ...over,
    };
  }

  /** The row's own reading, exactly as the list draws it. */
  function fromRow(row: RestoreRow) {
    return chatState({
      state: row.state,
      label: row.activity,
      since: row.busySince ? Date.parse(row.busySince) : null,
      externalSession: row.externalSession ?? null,
    });
  }

  it('a chat already on the list: the row draws the driver\'s word and its clock, as the bar does', () => {
    const session = live();
    const [row] = withLive([listed()], [session]);
    expect(fromRow(row!)).toEqual(liveState(session));
    expect(fromRow(row!).word).toBe('Pulling the branch apart');
    expect(fromRow(row!).since).toBe(BEGAN);
    expect(mark(fromRow(row!))).toEqual({ word: 'Pulling the branch apart', moving: true });
  });

  for (const state of ['starting', 'thinking', 'streaming', 'running_tool', 'waiting_permission'] as const) {
    it(`${state}: row and bar agree on the word, the clock and whether the mark moves`, () => {
      const session = live({ state, activity: '' });
      const [row] = withLive([listed()], [session]);
      expect(fromRow(row!)).toEqual(liveState(session));
    });
  }

  it('the driver falls quiet: the row stops counting the moment the bar does', () => {
    const session = live({ state: 'idle', activity: '', busySince: null });
    const [row] = withLive([listed({ state: 'running_tool' })], [session]);
    expect(fromRow(row!)).toEqual(liveState(session));
    expect(fromRow(row!).since).toBeNull();
    expect(mark(fromRow(row!))).toEqual({ word: 'Ready', moving: false });
  });

  it('a row the stream has never spoken about: read from its own state, and counting nothing', () => {
    const read = fromRow(listed({ state: 'dormant' }));
    expect(read.word).toBe('Asleep');
    expect(read.since).toBeNull();
  });

  it('open in another program: the row draws the client and not our own stale word', () => {
    const row = listed({
      state: 'dormant',
      externalId: 'ef56704b',
      activity: 'Pulling the branch apart',
      busySince: new Date(BEGAN).toISOString(),
      externalSession: openElsewhere({ client: 'terminal', doing: 'idle', since: null }),
    });
    const read = fromRow(row);
    expect(read.word).toBe('Idle');
    expect(read.external).toEqual({ client: 'terminal' });
    expect(read.since).toBeNull();
  });
});

/**
 * The same chat, drawn on all four screens that say what one is doing
 * (bw-jaoz.14.8).
 *
 * They used to answer the question four ways — the chat's own line drew the
 * driver's label or the word "working", a row drew a pill that was ready or
 * working, and a board card drew an activity — so the same chat read as three
 * different things depending on which screen you were looking at. All four now
 * draw one reading, and these cases hold them to it: the word, the mark, and
 * the thing beside the word that says WHICH retry or WHOSE work.
 */
describe('the four screens that say what a chat is doing', () => {
  /**
   * What one screen ends up drawing about a chat.
   *
   * The reading, not the rail's own trimming of it: the list asks its chip to
   * leave the clause off because 288px does not hold one, and that choice is
   * measured where it is made (rail-row.test.tsx). What these cases hold is
   * that the four screens are handed the same words to begin with.
   */
  function drawn(state: ChatState, testId: string, size: 'chip' | 'inline' = 'chip') {
    render(<ChatStateChip state={state} size={size} testId={testId} />);
    const chip = screen.queryByTestId(testId);
    if (!chip) return { word: null, detail: null, moving: false };
    return {
      word: chip.getAttribute('data-word'),
      detail: chip.querySelector('[data-testid="chat-state-detail"]')?.textContent?.trim() ?? null,
      moving: chip.getAttribute('data-working') === 'yes',
    };
  }

  /** The row in the list, built the way the sidebar builds it (chat-sidebar.tsx). */
  const onTheList = (h: ExternalSession): ChatState =>
    chatState({ state: 'dormant', label: 'Pulling the branch apart', since: BEGAN, externalSession: h });

  /** The chat's own pane: the same reading, with our own side of it asleep. */
  const inThePane = (h: ExternalSession): ChatState => chatState({ state: 'dormant', externalSession: h });

  it('a chat waiting out a usage limit says when it comes back, on every one of them', () => {
    const waiting = openElsewhere({ doing: 'retrying', detail: 'resets 4:40pm' });
    // The row, the pane and the board card's smaller chip: one word, one time.
    for (const [where, state, size] of [
      ['row', onTheList(waiting), 'chip'],
      ['pane', inThePane(waiting), 'chip'],
      ['card', inThePane(waiting), 'inline'],
    ] as const) {
      expect(drawn(state, `four-${where}`, size), where).toEqual({
        word: 'Retrying',
        detail: '· resets 4:40pm',
        moving: true,
      });
    }
    // And the foot of the chat, which is the one a reader watches while waiting.
    expect(body(inThePane(waiting))).toMatchObject({ label: 'Retrying', detail: 'resets 4:40pm' });
  });

  it('a chat blocked on its subagents says how many, on every one of them', () => {
    const helping = openElsewhere({ doing: 'helping', detail: '3 subagents' });
    expect(drawn(onTheList(helping), 'four-row-helping')).toEqual({
      word: 'Background working',
      detail: '· 3 subagents',
      moving: true,
    });
    expect(drawn(inThePane(helping), 'four-card-helping', 'inline').detail).toBe('· 3 subagents');
    expect(body(inThePane(helping))).toMatchObject({ label: 'Background working', detail: '3 subagents' });
  });

  it('the command in flight beats the count at the foot, and is not said twice', () => {
    // A running subagent IS a call in flight, so the foot has both to draw. The
    // call is the more specific of the two and takes the line; the detail only
    // stands where it adds something the label does not already say.
    const line = body(inThePane(openElsewhere({ doing: 'helping', detail: 'Locate the placeholder' })), {
      running: { title: 'Agent(scout)', seconds: 4 },
    });
    expect(line).toMatchObject({ label: 'Agent(scout)', detail: 'Locate the placeholder' });
    const same = body(inThePane(openElsewhere({ doing: 'working', detail: 'rg --files' })), {
      running: { title: 'rg --files', seconds: 4 },
    });
    expect(same?.label).toBe('rg --files');
    expect(same?.detail).toBe('rg --files');
  });

  for (const doing of Object.keys(DOING_WORD) as Doing[]) {
    it(`${doing}: all four draw the one word for it, or none of them draws anything`, () => {
      const h = openElsewhere({ doing, since: isWorking(doing) ? BEGAN : null });
      const word = DOING_WORD[doing] || null;
      // The row and the pane read the same chat: the row carries our own stale
      // word and clock as well, and neither may reach the screen while
      // somebody else is in there.
      expect(onTheList(h)).toEqual(inThePane(h));
      expect(drawn(onTheList(h), `all-row-${doing}`).word, 'row').toBe(word);
      expect(drawn(inThePane(h), `all-pane-${doing}`).word, 'pane').toBe(word);
      expect(drawn(inThePane(h), `all-card-${doing}`, 'inline').word, 'card').toBe(word);
      // The foot draws a line exactly while somebody owes an answer, and in the
      // same words as the chip above it.
      const line = body(inThePane(h));
      if (isWorking(doing)) expect(line?.label, 'foot').toBe(word);
      else expect(line, 'foot').toBeNull();
    });
  }
});
