/**
 * Tests for chatState, the single status every screen renders for a chat.
 *
 * Four screens used to compute "what is this chat doing" four different ways,
 * and one of them showed "working" for a terminal sitting at an empty prompt.
 * These cases check the three separate facts: the current activity, the
 * resting state when there is no activity, and whether an external session has
 * the chat open. The external session never replaces the first two (bw-96is).
 */
import { describe, expect, it } from 'vitest';

import {
  DOING_COUNTS,
  DOING_MARK,
  DOING_WORD,
  CLIENT_LABEL,
  RECORD_QUIET_MS,
  answerOwed,
  chatState,
  counting,
  externalDoing,
  externalSessionLine,
  withoutActivity,
  isWorking,
  tailState,
  whatItIsDoing,
  type Doing,
  type ExternalSession,
} from '@/workbench/chat-state';
import type { SessionState } from '@/workbench/protocol';

/** Every state a chat of ours can be published in, in the protocol's own order. */
const ALL: SessionState[] = [
  'starting',
  'idle',
  'thinking',
  'streaming',
  'running_tool',
  'waiting_for_agents',
  'waiting_permission',
  'stopped',
  'errored',
  'dormant',
];

/** The states in which an agent of ours owes an answer and the mark must move. */
const MOVING: SessionState[] = ['starting', 'thinking', 'streaming', 'running_tool', 'waiting_for_agents'];

function externalSession(over: Partial<ExternalSession> = {}): ExternalSession {
  return { id: 'ef56704b', client: 'terminal', doing: 'working', since: 1_000, ...over };
}

describe('a chat of ours', () => {
  it('moves the mark in exactly the states where an answer is owed', () => {
    for (const state of ALL) {
      expect(chatState({ state }).working, `${state} drew the wrong mark`).toBe(MOVING.includes(state));
    }
  });

  it('says something in every state, and never says two things at once', () => {
    for (const state of ALL) {
      const read = chatState({ state });
      expect(read.word, `${state} said nothing at all`).not.toBe('');
      // Working and waiting are two different marks; a chat is one or neither.
      expect(read.working && read.waiting, `${state} drew both marks`).toBe(false);
      expect(read.external, `${state} reported an external session with none given`).toBeNull();
    }
  });

  it('counts seconds while something is going on, and not once it has stopped', () => {
    for (const state of ALL) {
      const read = chatState({ state, since: 5_000 });
      const shouldCount = MOVING.includes(state) || state === 'waiting_permission';
      expect(read.since, `${state} counted the wrong way`).toBe(shouldCount ? 5_000 : null);
      expect(counting(state), `counting() disagreed about ${state}`).toBe(shouldCount);
    }
  });

  it('prefers the driver’s own words to the table behind them', () => {
    expect(chatState({ state: 'running_tool', label: 'Asking about Edit' }).word).toBe('Asking about Edit');
    // The floor, for a label a dead process left behind or never wrote.
    expect(chatState({ state: 'running_tool', label: '' }).word).toBe('Running');
    expect(chatState({ state: 'dormant', label: null }).word).toBe('Closed');
  });

  it('waiting on the user is its own mark, not working', () => {
    const read = chatState({ state: 'waiting_permission', since: 9 });
    expect([read.working, read.waiting, read.since]).toEqual([false, true, 9]);
  });
});

describe('a chat open in another program', () => {
  it('shows what the external session is doing, whatever our own state says', () => {
    // Our state for an external session is dormant (no agent of ours is
    // attached), and showing "Closed" for a terminal mid-turn is the bug this
    // fixes.
    for (const state of ALL) {
      const read = chatState({ state, label: 'Answering', externalSession: externalSession() });
      expect(read.working, `${state} lost the external session's status`).toBe(true);
      expect(read.word).toBe('Working');
      expect(read.since).toBe(1_000);
    }
  });

  it('draws the badge in every state, and never in place of the doing', () => {
    for (const state of ALL) {
      for (const doing of ['working', 'idle', 'unknown'] as const) {
        const read = chatState({ state, externalSession: externalSession({ doing }) });
        expect(read.external, `${state}/${doing} lost the badge`).toEqual({ client: 'terminal' });
      }
    }
  });

  it('is idle when the external session says so, with no timer', () => {
    const read = chatState({ state: 'dormant', externalSession: externalSession({ doing: 'idle', since: 5 }) });
    expect([read.working, read.word, read.since]).toEqual([false, 'Idle', null]);
  });

  it('claims nothing at all when nothing on the machine will say', () => {
    const read = chatState({ state: 'dormant', externalSession: externalSession({ doing: 'unknown', since: null }) });
    // No word means the chip draws nothing; the badge beside it is the whole
    // of what the screen can honestly say.
    expect([read.working, read.waiting, read.word]).toEqual([false, false, '']);
    expect(read.external).toEqual({ client: 'terminal' });
  });

  it('keeps the external session and drops the activity when the live stream has been removed', () => {
    // The screens keep this value while the stream is disconnected, which is
    // up to half a minute of retrying, and a spinner rendered from it keeps
    // spinning and counting, identical to a chat that is really working
    // (bw-96is.22).
    const read = chatState({ state: 'dormant', externalSession: withoutActivity(externalSession({ doing: 'working', since: 1_000 })) });
    expect(read.external, 'the badge went with it, and who is in there had not changed').toEqual({ client: 'terminal' });
    expect([read.working, read.word, read.since], 'a dead fact was still being drawn as work').toEqual([
      false,
      '',
      null,
    ]);
  });

  it('returns null for a chat with no external session', () => {
    expect(withoutActivity(null)).toBeNull();
    expect(withoutActivity(undefined)).toBeNull();
  });

  it('never confuses one kind of external client for the other', () => {
    expect(chatState({ state: 'dormant', externalSession: externalSession({ client: 'program' }) }).external).toEqual({
      client: 'program',
    });
  });
});

describe('what an external session is doing, from the two available signals', () => {
  const now = 1_787_138_400_000;

  it('prefers the external session’s own status, and its timestamp', () => {
    expect(externalDoing({ status: 'busy', statusAt: now - 4_000, recordMovedAt: null, owed: null, burstAt: null, now })).toEqual({
      doing: 'working',
      since: now - 4_000,
      // A busy bit says busy and nothing about steps, so there is no second
      // number to draw beside it.
      turnSince: null,
    });
    // Its word beats the record even when the record disagrees: a chat that
    // has just been told to stop is idle the moment it says so, however
    // recently it was writing.
    expect(externalDoing({ status: 'idle', statusAt: now, recordMovedAt: now, owed: null, burstAt: null, now })).toEqual({
      doing: 'idle',
      since: null,
      turnSince: null,
    });
  });

  it('falls back to the record moving when nothing says a word', () => {
    const moving = externalDoing({ status: null, statusAt: null, recordMovedAt: now - 2_000, owed: null, burstAt: null, now });
    expect(moving).toEqual({ doing: 'working', since: now - 2_000, turnSince: null });

    const quiet = externalDoing({
      status: null,
      statusAt: null,
      recordMovedAt: now - RECORD_QUIET_MS - 1,
      owed: null,
      burstAt: null,
      now,
    });
    expect(quiet).toEqual({ doing: 'idle', since: null, turnSince: null });
  });

  it('counts the step from the last line written and the turn from where it began', () => {
    // Two numbers, because they answer two questions. The record's newest write
    // is where the step the user is watching started; the burst's own start is
    // how long the whole answer has run. One clock reported the second and was
    // read as the first (bw-jaoz.14.4).
    const begun = now - 30_000;
    expect(
      externalDoing({ status: null, statusAt: null, recordMovedAt: now - 1_000, owed: null, burstAt: begun, now }),
    ).toEqual({ doing: 'working', since: now - 1_000, turnSince: begun });
  });

  it('says it does not know rather than guessing idle', () => {
    // A host-driven process writes no status; if its record is not found
    // either, the honest answer is nothing at all — not that it is idle.
    expect(externalDoing({ status: null, statusAt: null, recordMovedAt: null, owed: null, burstAt: null, now })).toEqual({
      doing: 'unknown',
      since: null,
      turnSince: null,
    });
  });

  it('stays working through a long think, which writes nothing at all', () => {
    // The manager's own words: "the working chip only shows when its running
    // some commands or soemthing". A think writes nothing for a minute or two,
    // so the ten-second rule below called it idle and the mark went out — and
    // came back the instant a command finished (bw-jaoz.4).
    const thinking = externalDoing({
      status: null,
      statusAt: null,
      recordMovedAt: now - 100_000,
      owed: true,
      burstAt: now - 100_000,
      now,
    });
    expect(thinking).toEqual({ doing: 'working', since: now - 100_000, turnSince: now - 100_000 });
  });

  it('and the external session’s own status still wins, either way', () => {
    // A chat told to stop mid-command owes an answer that is never coming.
    expect(
      externalDoing({ status: 'idle', statusAt: now, recordMovedAt: now, owed: true, burstAt: null, now }),
    ).toEqual({ doing: 'idle', since: null, turnSince: null });
  });

  it('is silent about when a chat went idle, so nothing counts against it', () => {
    for (const status of ['idle', null]) {
      const read = externalDoing({ status, statusAt: now, recordMovedAt: now - RECORD_QUIET_MS - 1, owed: null, burstAt: now, now });
      expect(read.since, `${status ?? 'no'} status left a count running`).toBeNull();
    }
  });
});

describe('what the end of a record says about the turn', () => {
  const call = { type: 'tool_use', id: 'toolu_1', name: 'Bash', input: {} };

  it('owes an answer after anything the user said', () => {
    expect(answerOwed({ type: 'user', message: { role: 'user', content: 'run the tests' } })).toBe(true);
  });

  it('owes one after a command’s output comes back, which is written as their line', () => {
    expect(
      answerOwed({
        type: 'user',
        message: { role: 'user', content: [{ type: 'tool_result', tool_use_id: 'toolu_1', content: '282 passed' }] },
      }),
    ).toBe(true);
  });

  it('owes one after the agent asks for a tool', () => {
    expect(answerOwed({ type: 'assistant', message: { role: 'assistant', content: [call] } })).toBe(true);
  });

  it('owes nothing once the agent has said its piece: that is the turn over', () => {
    expect(
      answerOwed({ type: 'assistant', message: { role: 'assistant', content: [{ type: 'text', text: 'Done.' }] } }),
    ).toBe(false);
  });

  it('says nothing rather than idle when there was nothing to read', () => {
    expect(answerOwed(null)).toBe(false);
  });
});

describe('the line shown in place of the message input for an external session', () => {
  /** The chat state for an external session, as the pane computes it. */
  const openElsewhere = (doing: ExternalSession['doing'], client: ExternalSession['client'] = 'terminal') =>
    chatState({ state: 'dormant', externalSession: { id: 'c', client, doing, since: 1_000 } });

  it('claims somebody is working only while the mark beside it says so', () => {
    // The two are close together on the screen. The line used to say somebody
    // was working in the chat whatever the external session was doing, so an
    // idle terminal showed "Idle" next to a line contradicting it (bw-96is.9).
    expect(externalSessionLine(openElsewhere('working'))).toContain('is working in it now');
    for (const doing of ['idle', 'unknown'] as const) {
      expect(externalSessionLine(openElsewhere(doing)), `${doing} was described as working`).not.toContain('working');
    }
  });

  it('says they have it open whatever they are doing, because that is what is true', () => {
    for (const doing of ['working', 'idle', 'unknown'] as const) {
      expect(externalSessionLine(openElsewhere(doing)), `${doing} said nothing about where it is open`).toContain('This chat is open in');
    }
  });

  it('names a terminal as a terminal and anything else as another app', () => {
    expect(externalSessionLine(openElsewhere('idle', 'terminal'))).toContain('in a terminal');
    expect(externalSessionLine(openElsewhere('idle', 'program'))).toContain('another app');
    expect(externalSessionLine(openElsewhere('idle', 'program'))).not.toContain('terminal');
  });

  it('promises the input back when the other session closes the chat, not when it stops working', () => {
    // A terminal that has stopped working still has the conversation open, so
    // "when they stop" promised an input that does not come back.
    const line = externalSessionLine(openElsewhere('idle'));
    expect(line).toContain('returns when the other session closes the chat');
    expect(line).not.toContain('when they stop');
  });

  it('opens with the same sentence the badge’s tooltip is built from', () => {
    // Three places say where the chat is open (this line, the badge on a row,
    // and the sidecar's error when the user types into one anyway), and all
    // three use CLIENT_LABEL. Written separately they had already diverged: two
    // said the client "has this chat open" and the third said it was
    // "working in" it (bw-96is.13).
    for (const client of ['terminal', 'program'] as const) {
      expect(externalSessionLine(openElsewhere('idle', client)).startsWith(CLIENT_LABEL[client])).toBe(true);
    }
  });

  it('the shared sentence says who has it and nothing about work', () => {
    for (const [client, word] of Object.entries(CLIENT_LABEL)) {
      expect(word, `${client} claims activity`).not.toContain('working');
      // The callers punctuate: this line continues the sentence, the tooltip
      // ends it.
      expect(word.endsWith('.'), `${client} punctuates for its callers`).toBe(false);
    }
  });
});

describe('the whole vocabulary for what a chat is doing', () => {
  /**
   * Every word the reading can draw, and what each one is owed.
   *
   * Written out here rather than read off the tables under test, so a table
   * edited manually cannot quietly agree with itself. The manager's screenshot,
   * 2026-08-22, is why there is more than one row: a two-minute compacting run
   * drawn as `Working 1h 38m`, which is what a reading with a single
   * busy-or-not signal has to say about every one of these.
   */
  const VOCABULARY: {
    doing: Doing;
    word: string;
    mark: string;
    /** Whether seconds are drawn beside the word. */
    counts: boolean;
    /** Whether it means the chat owes an answer — the primary, moving mark. */
    working: boolean;
  }[] = [
    { doing: 'thinking', word: 'Thinking', mark: 'thinking', counts: true, working: true },
    { doing: 'answering', word: 'Answering', mark: 'answering', counts: true, working: true },
    { doing: 'running', word: 'Running', mark: 'running', counts: true, working: true },
    { doing: 'compacting', word: 'Compacting', mark: 'compacting', counts: true, working: true },
    { doing: 'retrying', word: 'Retrying', mark: 'retrying', counts: true, working: true },
    { doing: 'helping', word: 'Running in background', mark: 'helping', counts: true, working: true },
    { doing: 'working', word: 'Working', mark: 'working', counts: true, working: true },
    // Not working: it is the chat asking rather than answering, and the whole
    // point of its own mark is that the two do not look alike.
    { doing: 'waiting', word: 'Needs input', mark: 'waiting', counts: true, working: false },
    { doing: 'idle', word: 'Idle', mark: 'ready', counts: false, working: false },
    // No status is known. A badge beside it may still show that an external
    // session has the chat open; the chip itself renders nothing.
    { doing: 'unknown', word: '', mark: 'ready', counts: false, working: false },
  ];

  it('gives each one its own word, its own mark and its own clock rule', () => {
    for (const { doing, word, mark, counts, working } of VOCABULARY) {
      expect(DOING_WORD[doing], `${doing} drew the wrong word`).toBe(word);
      expect(DOING_MARK[doing], `${doing} drew the wrong mark`).toBe(mark);
      expect(DOING_COUNTS[doing], `${doing} counted the wrong way`).toBe(counts);
      expect(isWorking(doing), `${doing} was owed the wrong mark`).toBe(working);
    }
  });

  it('covers every word the type allows, so a new one cannot be added unread', () => {
    expect(VOCABULARY.map((v) => v.doing).sort()).toEqual(Object.keys(DOING_WORD).sort());
  });

  it('says a different thing for each: no two states read alike', () => {
    // The fault this replaces, stated as a rule. Five of these drew the same
    // word, so the screen could not tell a chat mid-thought from one stopped
    // dead on a permission prompt.
    const said = VOCABULARY.filter((v) => v.doing !== 'unknown').map((v) => `${v.word}/${v.mark}`);
    expect(new Set(said).size).toBe(said.length);
  });

  it('renders it fully for an external session, whatever our own state says', () => {
    for (const { doing, word, mark, counts, working } of VOCABULARY) {
      const read = chatState({ state: 'dormant', externalSession: externalSession({ doing, since: 1_000 }) });
      expect(read.doing, `${doing} was lost on the way through`).toBe(doing);
      expect([read.word, read.mark], `${doing} drew the wrong chip`).toEqual([word, mark]);
      expect(read.since, `${doing} counted the wrong way`).toBe(counts ? 1_000 : null);
      expect(read.working, `${doing} was owed the wrong mark`).toBe(working);
      // Never in place of the doing, in any state.
      expect(read.external, `${doing} lost the badge`).toEqual({ client: 'terminal' });
    }
  });

  it('draws the waiting mark on an external session stopped on a prompt, not a grey one', () => {
    // The prompt is for the external client, not for the user of this screen,
    // but the screen still shows a chat that has stopped and is waiting on a
    // person (bw-jaoz.14.3).
    const read = chatState({ state: 'dormant', externalSession: externalSession({ doing: 'waiting', since: 1_000 }) });
    expect([read.working, read.waiting, read.since]).toEqual([false, true, 1_000]);
  });

  it('gives our own driver’s states the same vocabulary, not a second one', () => {
    const ours: [SessionState, Doing][] = [
      ['thinking', 'thinking'],
      ['streaming', 'answering'],
      ['running_tool', 'running'],
      ['waiting_permission', 'waiting'],
      // Plainly busy, and nothing yet says at what. The honest word, not a guess.
      ['starting', 'working'],
    ];
    for (const [state, doing] of ours) {
      const read = chatState({ state, since: 5_000 });
      expect(read.doing, `${state} read as the wrong thing`).toBe(doing);
      expect(read.mark, `${state} drew a mark of its own`).toBe(DOING_MARK[doing]);
      expect(read.since, `${state} counted the wrong way`).toBe(DOING_COUNTS[doing] ? 5_000 : null);
    }
  });

  it('a chat nothing has been said in yet is standing there, not coming back', () => {
    // `starting` is published for two different things: a conversation being
    // woken with everything already said in it, and a chat made a second ago
    // that has never been asked anything. Only the first is coming back from
    // anywhere. The second drew a spinner reading `Starting 0s` over a blank
    // chat and a row beside it counting up from the moment it was created.
    const read = chatState({ state: 'starting', label: '', since: 5_000, spokenIn: false });
    expect(read.working, 'a chat nobody has spoken in claimed to owe an answer').toBe(false);
    expect(read.doing, 'it claimed to be doing something').toBe('idle');
    expect(read.mark, 'it wore a moving mark').toBe(DOING_MARK.idle);
    expect(read.since, 'it left a clock running').toBeNull();
    expect(read.turnSince, 'it left the quiet clock running too').toBeNull();
    expect(read.word, 'it said it was coming back from somewhere').toBe('Ready');
  });

  it('a chat nothing has been said in yet is at work while its start says how far it is', () => {
    const read = chatState({ state: 'starting', label: 'Downloading Any Harness', detail: '50 of 101 MB', since: 5_000, spokenIn: false });
    expect([read.working, read.since, read.word, read.detail]).toEqual([true, 5_000, 'Downloading Any Harness', '50 of 101 MB']);
  });

  it('a chat being woken with something already in it still says so', () => {
    // The other half of the same word, and the reason the reading is not simply
    // taken off `starting`: this one has a conversation behind it and is worth
    // watching.
    const read = chatState({ state: 'starting', label: '', since: 5_000, spokenIn: true });
    expect([read.working, read.since, read.word]).toEqual([true, 5_000, 'Resuming']);
    // And a caller with no way of knowing reads it exactly as it always did.
    const unasked = chatState({ state: 'starting', label: '', since: 5_000 });
    expect([unasked.working, unasked.since, unasked.word]).toEqual([true, 5_000, 'Resuming']);
  });

  it('every state of ours that is at rest reads as idle, and counts nothing', () => {
    for (const state of ['idle', 'stopped', 'errored', 'dormant'] as const) {
      const read = chatState({ state, since: 5_000 });
      expect(read.doing, `${state} claimed to be doing something`).toBe('idle');
      expect(read.since, `${state} left a clock running`).toBeNull();
    }
  });

  it('says our own driver told us, and a record we read did not', () => {
    // What the difference is for: a word we were told can be trusted to be
    // specific, and one we worked out is only as good as the tail of a file.
    expect(chatState({ state: 'thinking' }).told).toBe(true);
    expect(chatState({ state: 'dormant', externalSession: externalSession({ doing: 'working' }) }).told).toBe(false);
    expect(chatState({ state: 'dormant', externalSession: externalSession({ doing: 'compacting', told: true }) }).told).toBe(true);
  });

  it('passes the external session’s own detail through, and null where there is none', () => {
    expect(chatState({ state: 'dormant', externalSession: externalSession({ detail: 'npm test' }) }).detail).toBe('npm test');
    expect(chatState({ state: 'dormant', externalSession: externalSession() }).detail).toBeNull();
    expect(chatState({ state: 'running_tool', detail: 'Asking about Edit' }).detail).toBe('Asking about Edit');
    expect(chatState({ state: 'running_tool' }).detail).toBeNull();
  });

  it('forgets what a dropped chat was doing, and that it was ever told it', () => {
    const stale = withoutActivity(externalSession({ doing: 'compacting', since: 1_000, detail: 'freeing up room', told: true }));
    expect(stale).toEqual({ ...externalSession(), doing: 'unknown', since: null, turnSince: null, detail: null, told: false });
  });
});

describe('the order the two signals are combined in', () => {
  const now = 1_787_138_400_000;

  it('takes what the session said about itself over what we read off its record', () => {
    // The one-sided failure this prevents: a compacting chat is silent for two
    // minutes, so the record reads it as a chat somebody walked away from —
    // confidently, and wrongly, exactly when the screen matters most.
    expect(
      whatItIsDoing({
        told: { doing: 'compacting', since: now - 40_000 },
        read: { doing: 'idle', since: null },
      }),
    ).toEqual({ doing: 'compacting', since: now - 40_000, detail: null, told: true });
  });

  it('never lets a guess override a told state, however sure the guess looks', () => {
    for (const guess of Object.keys(DOING_WORD) as Doing[]) {
      const both = whatItIsDoing({
        told: { doing: 'waiting', since: now - 9_000, detail: 'Edit' },
        read: { doing: guess, since: now },
      });
      expect(both, `a read '${guess}' beat what the session said`).toEqual({
        doing: 'waiting',
        since: now - 9_000,
        detail: 'Edit',
        told: true,
      });
    }
  });

  it('falls to the record only where nothing was told, and says which it was', () => {
    expect(whatItIsDoing({ told: null, read: { doing: 'running', since: now } })).toEqual({
      doing: 'running',
      since: now,
      detail: null,
      told: false,
    });
  });

  it('treats “I do not know” as declining to say, not as an answer', () => {
    // Either side may decline. An unwired session tells us nothing while its
    // record still shows it writing; a chat whose record we cannot find is
    // still worth drawing from what it published.
    expect(whatItIsDoing({ told: { doing: 'unknown', since: null }, read: { doing: 'running', since: now } })).toEqual({
      doing: 'running',
      since: now,
      detail: null,
      told: false,
    });
    expect(whatItIsDoing({ told: { doing: 'thinking', since: now }, read: null })).toEqual({
      doing: 'thinking',
      since: now,
      detail: null,
      told: true,
    });
  });

  it('claims nothing at all when neither signal will say', () => {
    expect(whatItIsDoing({ told: null, read: null })).toEqual({
      doing: 'unknown',
      since: null,
      detail: null,
      told: false,
    });
  });

  it('drops a clock the state has no business counting, whichever side sent it', () => {
    // An external session reporting `idle` with the time it went idle is not
    // a timer; shown beside "Idle" it suggests something is running.
    expect(whatItIsDoing({ told: { doing: 'idle', since: now }, read: null }).since).toBeNull();
    expect(whatItIsDoing({ told: null, read: { doing: 'idle', since: now } }).since).toBeNull();
  });
});

/**
 * The two states the record itself names, read off lines this machine really
 * wrote (bw-jaoz.14.7).
 *
 * Neither is a question a modified time can answer, and both were being thrown
 * away: a chat blocked by a usage limit showed Idle (77 of the 1,116 records
 * here end on such a line), and a chat blocked on a subagent showed a bare
 * "Working" for up to 616 measured seconds of somebody else's work.
 */
describe('what the end of a record names outright', () => {
  /**
   * A rate-limited turn, whole and verbatim off this disk — every field the SDK
   * wrote, down to the timestamp and the version that wrote it.
   */
  const LIMIT = String.raw`{"parentUuid":"ef400a78-ddbc-4c3b-88a4-00e0079e8cc3","isSidechain":false,"type":"assistant","uuid":"5b8cf753-2bf1-49d9-ae0a-c0f524914b5d","timestamp":"2026-07-27T09:34:40.248Z","message":{"id":"1a6329e6-3cdf-4d38-a2d9-c55822ffa708","container":null,"model":"<synthetic>","role":"assistant","stop_details":null,"stop_reason":"stop_sequence","stop_sequence":"","type":"message","usage":{"input_tokens":0,"output_tokens":0,"cache_creation_input_tokens":0,"cache_read_input_tokens":0,"server_tool_use":{"web_search_requests":0,"web_fetch_requests":0},"service_tier":null,"cache_creation":{"ephemeral_1h_input_tokens":0,"ephemeral_5m_input_tokens":0},"inference_geo":null,"iterations":null,"speed":null},"content":[{"type":"text","text":"You've hit your session limit · resets 4:40pm (Asia/Karachi)"}],"context_management":null},"requestId":"req_011CdSLKM1m8WdMVJ82ChskD","error":"rate_limit","isApiErrorMessage":true,"apiErrorStatus":429,"session_id":"96fb6595-d318-4b42-9637-074a87e40701","userType":"external","entrypoint":"cli","cwd":"/home/ahsan/dev/aspen/services/api/src","sessionId":"96fb6595-d318-4b42-9637-074a87e40701","version":"2.1.220","gitBranch":"staging"}`;

  /**
   * A subagent being started, verbatim but for the brief's own thousand words, which
   * are cut where the quoting shows. Every key, the tool's name and the shape
   * around them are the SDK's.
   */
  const DISPATCH = String.raw`{"parentUuid":"d0f46e0b-aaad-4d37-8510-022647126544","isSidechain":false,"message":{"model":"claude-opus-5","id":"msg_011Cdc2AMuH8HFBoCMykLkR8","type":"message","role":"assistant","content":[{"type":"tool_use","id":"toolu_01XkpAoA87f6uJqFhZCJ5DW8","name":"Agent","input":{"subagent_type":"scout","description":"Locate quiz grade placeholder rendering","prompt":"In /home/ahsan/dev/aspen, find how the ProgramQuiz ${'`'}passCont"},"caller":{"type":"direct"}}],"stop_reason":"tool_use","stop_sequence":null,"stop_details":null,"usage":{"input_tokens":2,"cache_creation_input_tokens":4031,"cache_read_input_tokens":49293,"output_tokens":643,"server_tool_use":{"web_search_requests":0,"web_fetch_requests":0},"service_tier":"standard","cache_creation":{"ephemeral_1h_input_tokens":4031,"ephemeral_5m_input_tokens":0},"inference_geo":"not_available","iterations":[{"input_tokens":2,"output_tokens":643,"cache_read_input_tokens":49293,"cache_creation_input_tokens":4031,"cache_creation":{"ephemeral_5m_input_tokens":0,"ephemeral_1h_input_tokens":4031},"type":"message"}],"speed":"standard"},"diagnostics":null},"requestId":"req_011Cdc2AFwr8tuwtDTL3sYkp","type":"assistant","uuid":"51fc62b4-023c-43c3-9ac5-10a107fe4c79","timestamp":"2026-08-01T12:22:41.776Z","effort":"xhigh","session_id":"fcba6a02-3eca-44e4-b942-3912d37ecaa1","userType":"external","entrypoint":"cli","cwd":"/home/ahsan/dev/aspen","sessionId":"fcba6a02-3eca-44e4-b942-3912d37ecaa1","version":"2.1.220","gitBranch":"staging"}`;

  /** The SDK's own shape for a line it wrote in place of an answer. */
  function apiError(text: string) {
    return {
      type: 'assistant',
      isApiErrorMessage: true,
      message: { role: 'assistant', model: '<synthetic>', content: [{ type: 'text', text }] },
    };
  }

  /** A line starting one subagent, as the SDK writes the call. */
  function sends(name: string, input: Record<string, unknown>) {
    return {
      type: 'assistant',
      message: {
        role: 'assistant',
        content: [{ type: 'tool_use', id: 'toolu_01XkpAoA87f6uJqFhZCJ5DW8', name, input }],
      },
    };
  }

  it('a limit is a chat waiting on a clock, and the clock is what it says', () => {
    expect(tailState(JSON.parse(LIMIT))).toEqual({ doing: 'retrying', detail: 'resets 4:40pm' });
  });

  it('keeps the time and drops what the user already knows', () => {
    // All three wordings are on this disk. The zone is this machine's own — the
    // SDK prints the local one — and "progress saved" is reassurance rather than
    // a time. The date survives, because it is the only sign of a long wait.
    expect(tailState(apiError("You've hit your session limit · resets 5:40pm (Asia/Karachi) · progress saved"))).toEqual(
      { doing: 'retrying', detail: 'resets 5:40pm' },
    );
    expect(tailState(apiError("You've hit your weekly limit · resets 1pm (Asia/Karachi)"))).toEqual({
      doing: 'retrying',
      detail: 'resets 1pm',
    });
    expect(
      tailState(apiError("You've hit your weekly limit · resets Aug 23, 1pm (Asia/Karachi) · progress saved")),
    ).toEqual({ doing: 'retrying', detail: 'resets Aug 23, 1pm' });
  });

  it('claims no retry where the SDK named no moment for one', () => {
    // Every one of these is on this disk too, and not one of them says when
    // anything resumes. Drawing Retrying over them would promise a return that
    // is never coming; they are a turn that ended, which the timers say.
    for (const text of [
      'API Error: 529 Overloaded. This is a server-side issue, usually temporary — try again in a moment. If it persists, check https://status.claude.com.',
      'API Error: Connection lost mid-response. The response above may be incomplete.',
      "You're out of usage credits. /model to switch models.",
      'Not logged in · Please run /login',
      'Your organization has disabled Claude subscription access for Claude Code · Use an Anthropic API key instead, or ask your admin to enable access',
    ]) {
      expect(tailState(apiError(text)), text).toBeNull();
    }
  });

  it('a running subagent is what the chat is doing, in the sender’s own words', () => {
    expect(tailState(JSON.parse(DISPATCH))).toEqual({
      doing: 'helping',
      detail: 'Locate quiz grade placeholder rendering',
    });
  });

  it('several out are a count, because the briefs do not fit beside a word', () => {
    const many = {
      type: 'assistant',
      message: {
        role: 'assistant',
        content: [
          { type: 'tool_use', id: 'toolu_1', name: 'Agent', input: { description: 'Review the driver' } },
          { type: 'tool_use', id: 'toolu_2', name: 'Agent', input: { description: 'Review the rows' } },
          { type: 'tool_use', id: 'toolu_3', name: 'Agent', input: { description: 'Review the spend' } },
        ],
      },
    };
    expect(tailState(many)).toEqual({ doing: 'helping', detail: '3 subagents' });
  });

  it('answers for the call’s older name, whose records are still on the disk', () => {
    expect(tailState(sends('Task', { description: 'Find the callers' }))).toEqual({
      doing: 'helping',
      detail: 'Find the callers',
    });
  });

  it('cuts a brief too long to fit back to a whole word', () => {
    const long = tailState(sends('Agent', { description: 'Work out why the compacting bar holds at the very end' }));
    expect(long?.doing).toBe('helping');
    // Cut on the character it reads as broken — "holds at the ve…" — so the
    // part-word goes too. A brief is a person's sentence, not a field width.
    expect(long?.detail).toBe('Work out why the compacting bar holds at the…');
    expect(long!.detail!.length).toBeLessThanOrEqual(48);
    const another = sends('Agent', { description: 'Reconcile every screen against the one reading of a chat' });
    expect(tailState(another)?.detail).toBe('Reconcile every screen against the one reading…');
  });

  it('falls back when the call carries no brief at all', () => {
    // No brief on the call: the kind of subagent says the most of what is left,
    // and the count is what is left when the call says neither.
    expect(tailState(sends('Agent', { subagent_type: 'screen-check' }))?.detail).toBe('screen-check');
    expect(tailState(sends('Agent', {}))?.detail).toBe('1 subagent');
  });

  it('names nothing at the end of every other kind of line', () => {
    expect(tailState(null)).toBeNull();
    expect(tailState(sends('Bash', { command: 'npm test' }))).toBeNull();
    expect(
      tailState({ type: 'assistant', message: { role: 'assistant', content: [{ type: 'text', text: 'Done.' }] } }),
    ).toBeNull();
    // A user line is not the SDK naming a state, whatever is written on it.
    expect(
      tailState({ type: 'user', message: { role: 'user', content: "You've hit your session limit · resets 4pm" } }),
    ).toBeNull();
  });
});

describe('a state the record named, against the timers', () => {
  const now = 1_787_138_400_000;
  const limited = { doing: 'retrying' as const, detail: 'resets 4:40pm' };

  it('beats a record that has gone quiet, and counts from the line itself', () => {
    // The whole point: a chat waiting out a limit writes nothing at all, which
    // is exactly what a chat nobody is sitting at looks like. 77 records on this
    // machine end on one of these lines.
    expect(
      externalDoing({
        status: null,
        statusAt: null,
        recordMovedAt: now - 20 * 60_000,
        owed: false,
        tail: limited,
        burstAt: now - 25 * 60_000,
        now,
      }),
    ).toEqual({ doing: 'retrying', since: now - 20 * 60_000, turnSince: now - 25 * 60_000, detail: 'resets 4:40pm' });
  });

  it('beats a turn in flight, which could only say that one was', () => {
    expect(
      externalDoing({
        status: null,
        statusAt: null,
        recordMovedAt: now - 90_000,
        owed: true,
        tail: { doing: 'helping', detail: 'Locate quiz grade placeholder rendering' },
        burstAt: now - 120_000,
        now,
      }),
    ).toEqual({
      doing: 'helping',
      since: now - 90_000,
      turnSince: now - 120_000,
      detail: 'Locate quiz grade placeholder rendering',
    });
  });

  it('and the external session’s own status still wins over the line', () => {
    // A program driving the chat publishes what it is doing; a line we read is
    // never better than the tool saying so itself.
    expect(
      externalDoing({
        status: 'idle',
        statusAt: now,
        recordMovedAt: now - 60_000,
        owed: false,
        tail: limited,
        burstAt: null,
        now,
      }),
    ).toEqual({ doing: 'idle', since: null, turnSince: null });
  });

  it('draws the subagents still running over a turn of its own that has ended', () => {
    // The ordinary way they run: the call comes back in under two seconds and
    // the subagent keeps working detached, so the chat's own record says nothing more
    // about it. This read drew Idle over three agents mid-flight.
    expect(
      externalDoing({
        status: null,
        statusAt: null,
        recordMovedAt: now - RECORD_QUIET_MS - 1,
        owed: false,
        subagentsOut: () => ({ out: 3, since: now - 200_000 }),
        burstAt: null,
        now,
      }),
    ).toEqual({ doing: 'helping', since: now - 200_000, turnSince: null, detail: '3 subagents' });
  });

  it('is idle when its own turn is over and nobody else is working either', () => {
    expect(
      externalDoing({
        status: null,
        statusAt: null,
        recordMovedAt: now - RECORD_QUIET_MS - 1,
        owed: false,
        subagentsOut: () => ({ out: 0, since: null }),
        burstAt: null,
        now,
      }),
    ).toEqual({ doing: 'idle', since: null, turnSince: null });
  });

  it('never asks the disk about subagents while the chat is answering', () => {
    // The count is a directory listing, and it is wanted in one case only.
    let asked = 0;
    const ask = () => {
      asked += 1;
      return { out: 2, since: now };
    };
    for (const args of [
      { status: 'busy', statusAt: now, recordMovedAt: null, owed: null },
      { status: null, statusAt: null, recordMovedAt: now - 1_000, owed: true },
      { status: null, statusAt: null, recordMovedAt: now - 1_000, owed: false },
      { status: null, statusAt: null, recordMovedAt: null, owed: null },
    ]) {
      externalDoing({ ...args, subagentsOut: ask, burstAt: null, now });
    }
    expect(asked, 'the disk was read for a chat that was plainly busy').toBe(0);
  });
});


/**
 * One event, one reading, whoever is driving.
 *
 * A compacting chat used to be drawn three ways: Claude typed
 * "Compacting..." into the middle of its own answer, Codex's own
 * compaction_update drew an "unrecognized update" note, and only a chat open
 * in an external session got the label, the mark and the bar. The normalizer
 * now publishes one state for all of them, and this is the screen's half of
 * that: a chat of ours in that state reads exactly as an external session does
 * (bw-ryh3.2).
 */
describe('a compacting chat started in the app', () => {
  it('reads the same as one somebody else holds', () => {
    const ours = chatState({ state: 'compacting', label: '', since: 1_000, turnSince: 1_000 });
    const theirs = chatState({
      state: 'dormant',
      label: '',
      externalSession: { id: 'x', client: 'program', doing: 'compacting', since: 1_000 },
    });
    expect(ours.doing).toBe('compacting');
    expect(ours.word).toBe(theirs.word);
    expect(ours.mark).toBe(theirs.mark);
    expect(ours.working).toBe(theirs.working);
    expect(ours.working).toBe(true);
  });

  it('counts the seconds it has been compacting', () => {
    const state = chatState({ state: 'compacting', label: '', since: 1_000, turnSince: 1_000 });
    expect(counting('compacting')).toBe(true);
    expect(state.since).toBe(1_000);
  });

  /**
   * The driver's own word is deliberately not drawn over it. The adapters
   * disagree about what to call this — "Compacting" from one, nothing at all
   * from another — and the screen has had one word for it all along.
   */
  it('says Compacting whatever the adapter calls it', () => {
    expect(chatState({ state: 'compacting', label: 'Compacting', since: null }).doing).toBe(
      'compacting',
    );
    expect(chatState({ state: 'compacting', label: '', since: null }).word).toBe('Compacting');
  });
});
