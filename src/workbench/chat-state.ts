/**
 * What a chat is, in the three facts a reader actually asks for.
 *
 * Until this, every screen answered the question its own way and none of them
 * answered all of it. The chat's own line drew one word that was either the
 * driver's label or the word "working"; a row in the list drew a pill that was
 * either "ready" or "working"; a board card drew an activity; and the word
 * "working" — the loudest of them — meant only that a live process had the
 * conversation open, which a terminal sitting at an empty prompt does all night.
 * The manager's reading of it, 2026-08-21: "just make sure everything about the
 * state of chat is intuitive. currently its awful."
 *
 * So there is one reading, and it separates three facts that were tangled into
 * one word:
 *
 * - **what it is doing this second** — working or not, in its own verb, with
 *   the seconds it has been at it. This is the moving mark, and it is the same
 *   mark whether an agent of ours is driving or a terminal is (§8.2.2).
 * - **where it stands when it is not working** — Ready, Stopped, Closed,
 *   Failed. One word, and never at the same time as the mark, because a chat
 *   that is working is not also closed.
 * - **where it is open** — only here, or in another program (an external
 *   session). This never stands in place of the other two: it is a badge beside
 *   them, so an external session that is working shows both (bw-96is).
 *
 * Pure, and here rather than in a component, because four screens draw it and
 * the whole point is that they cannot disagree.
 */
import type { SubagentRow, TranscriptItem } from '@/workbench/fold';
import type { AgentState, RanCall, SessionState } from '@/workbench/protocol';
import { whatItRan, whileItRuns } from '@/workbench/tool-call-summary';

// Spelled the long way on purpose: this file is one the chat's own server
// reads, and Node has no aliases (bw-jaoz.5). A type import beside it may keep
// the short spelling — it is erased before Node ever sees it.
import { isOver } from './protocol.ts';

/** Which kind of program has an external session open. */
export type ExternalClient = 'terminal' | 'program';

/**
 * What an external session is doing, as far as the machine can tell.
 *
 * The same vocabulary a chat of ours is drawn from, and not a shorter one:
 * a terminal compacting itself is doing the same thing ours does, and the
 * reader is owed the same word for it. What differs between the two is only
 * how much of it the machine can see, which {@link ChatState.told} carries.
 */
export type ExternalDoing = Doing;

/**
 * A conversation another program holds, as the sidecar reports it.
 *
 * `doing` is `unknown` when nothing on the machine will say: a host-driven
 * process writes no status, and if its record has not moved either then the
 * honest answer is that we do not know, not that it is idle. The badge says
 * somebody is in there; nothing pretends to know what they are up to.
 */
export interface ExternalSession {
  /** The tool's own id for the conversation — the id the running set is keyed by. */
  id: string;
  client: ExternalClient;
  doing: ExternalDoing;
  /** When it started doing THAT — the current step — or null when unknown. */
  since: number | null;
  /**
   * When the turn it is part of began, ms since the epoch, or null when
   * unknown. Absent reads as unknown, which is what every client reported
   * before the turn clock was added.
   */
  turnSince?: number | null;
  /**
   * What it is doing, in its own words — the command in flight, the reason a
   * retry is waiting, how many subagents are running. Absent when the state carries
   * nothing beyond itself.
   */
  detail?: string | null;
  /**
   * Whether the client reported this itself or it was inferred from the
   * transcript. Absent means inferred, which is how every external session was
   * read before clients reported their status.
   */
  told?: boolean;
  /**
   * How long a compacting run usually takes in THIS project, measured from the
   * runs the app has watched begin and end — or null until it has watched
   * enough of them, and on every state that is not compacting, which has
   * nothing to fill a bar with (bw-jaoz.14.9).
   */
  typicalMs?: number | null;
}

/**
 * The same external session with its activity cleared.
 *
 * Used when the live stream that keeps this current has disconnected, so the
 * last reported activity is stale. The client is kept — a terminal does not
 * close the chat because the browser lost its connection — but the activity
 * is dropped, because it changes second by second. The state then shows the
 * badge and no mark, rather than a timer still counting on stale data
 * (bw-96is.22).
 */
export function withoutActivity(session: ExternalSession | null | undefined): ExternalSession | null {
  return session ? { ...session, doing: 'unknown', since: null, turnSince: null, detail: null, told: false } : null;
}

/**
 * Which mark stands beside the word.
 *
 * A chat that is doing something and one waiting on the user each had one;
 * every other standing had a bare word, on a line where every neighbour is a
 * chip with a mark of its own (bw-ja9l.12). The kind is decided here, with the
 * word, because it is the same reading — the chip only knows how to draw it.
 */
export type StateMark =
  | 'thinking'
  | 'answering'
  | 'running'
  | 'compacting'
  | 'retrying'
  | 'helping'
  | 'working'
  | 'waiting'
  | 'ready'
  | 'closed'
  | 'stopped'
  | 'failed';

/**
 * The whole vocabulary for what a chat is doing this second, and the only list
 * any screen draws from.
 *
 * There used to be one word for all of it. A chat compacting itself, one
 * thinking, one stopped dead on a permission prompt, one retrying after the
 * model refused and one whose subagent is doing the work all drew "Working",
 * because the only signal read off a running session was a single yes-or-no.
 * The manager's screenshot, 2026-08-22: a two-minute compacting run drawn as
 * `Working 1h 38m` beside a command card that had already finished.
 *
 * `working` survives as its own member and is not a failure of this list: it is
 * what an honest reading says when the session is plainly busy and nothing on
 * the machine says at what. Guessing which of the seven it is would be worse
 * than the word it replaces.
 */
export type Doing =
  | 'thinking'
  | 'answering'
  | 'running'
  | 'waiting'
  | 'compacting'
  | 'retrying'
  | 'helping'
  | 'working'
  | 'idle'
  | 'unknown';

/**
 * The word each one draws. Empty for `unknown`, which is the reading declining
 * to claim anything — a badge may still say who holds the chat.
 */
export const DOING_WORD: Record<Doing, string> = {
  thinking: 'Thinking',
  answering: 'Answering',
  running: 'Running',
  waiting: 'Needs input',
  compacting: 'Compacting',
  retrying: 'Retrying',
  helping: 'Running in background',
  working: 'Working',
  idle: 'Idle',
  unknown: '',
};

/** The mark each one wears, per {@link StateMark}. */
export const DOING_MARK: Record<Doing, StateMark> = {
  thinking: 'thinking',
  answering: 'answering',
  running: 'running',
  waiting: 'waiting',
  compacting: 'compacting',
  retrying: 'retrying',
  helping: 'helping',
  working: 'working',
  idle: 'ready',
  unknown: 'ready',
};

/**
 * Whether seconds are counted beside the word.
 *
 * Everything happening counts, including the wait on the user — a permission
 * prompt that has been up for four minutes is the one number that says so.
 * Nothing at rest counts: a clock ticking beside "Idle" is a claim that
 * something is going on.
 */
export const DOING_COUNTS: Record<Doing, boolean> = {
  thinking: true,
  answering: true,
  running: true,
  waiting: true,
  compacting: true,
  retrying: true,
  helping: true,
  working: true,
  idle: false,
  unknown: false,
};

/**
 * Which of them mean the chat owes an answer.
 *
 * The wait on the user is deliberately not one: it is the chat asking rather
 * than working, and it has always drawn its own mark for exactly that reason.
 */
const DOING_WORKING: ReadonlySet<Doing> = new Set<Doing>([
  'thinking',
  'answering',
  'running',
  'compacting',
  'retrying',
  'helping',
  'working',
]);

/** Whether this is the chat doing something, as opposed to asking or resting. */
export function isWorking(doing: Doing): boolean {
  return DOING_WORKING.has(doing);
}

/** The three facts, as every screen draws them. */
export interface ChatState {
  /** Draw the moving mark: something is happening and the screen must not look still. */
  working: boolean;
  /** It is not working because it is waiting on the user — a different mark. */
  waiting: boolean;
  /** Which of the vocabulary this is, for a screen that draws more than a word. */
  doing: Doing;
  /** Its own verb while working, where it stands otherwise, empty when unknown. */
  word: string;
  /**
   * What this particular one is doing, in its own words — the command being
   * run, the reason a retry is waiting, how many subagents are running. Null when
   * the state carries nothing beyond itself.
   */
  detail: string | null;
  /**
   * Whether the session said this itself, or we worked it out from its record.
   * Kept because the two tiers are combined by rule and the rule is worth
   * proving; a screen may also choose to be quieter about a guess.
   */
  told: boolean;
  /** Which mark goes beside that word. */
  mark: StateMark;
  /**
   * Where the loud seconds count from — the start of THIS step, ms since the
   * epoch, or null for no count.
   *
   * The step and not the turn. One clock counted the whole answer, so the
   * manager's screenshot said `1h 38m` beside a compacting run forty seconds
   * old: a number that cannot say whether anything is stuck, which is the one
   * question it is watched for (bw-jaoz.14.4).
   */
  since: number | null;
  /**
   * Where the quiet second number counts from — the start of the whole turn.
   *
   * Null when there is nothing more to say than the step already says, which
   * {@link turnWorthSaying} decides. The turn total is not deleted, only moved
   * off the loud number: how long this has been going on overall is worth
   * knowing, and it is not what the user is asking when they look at a
   * spinner.
   */
  turnSince: number | null;
  /** Set only when another program holds it. */
  external: { client: ExternalClient } | null;
}

/**
 * How much longer the turn must have run than the step before it is worth a
 * second number.
 *
 * Below this the two numbers are the same fact printed twice — `40s · 41s` —
 * and a reader who has to compare two clocks to learn nothing is worse off than
 * one reading a single number. Above it the turn total says the thing the step
 * clock cannot: that this has been going on far longer than the piece of it you
 * can see. A legibility threshold, not a measurement.
 */
export const TURN_WORTH_SAYING_MS = 30_000;

/**
 * The turn's start, or null when the step already tells the whole story.
 *
 * One place, because the chip, the foot line and a board card must not disagree
 * about whether there is a second number at all.
 */
export function turnWorthSaying(step: number | null, turn: number | null): number | null {
  if (step === null || turn === null) return null;
  return step - turn >= TURN_WORTH_SAYING_MS ? turn : null;
}

/**
 * What each of our own states is, when the driver sent no word of its own.
 *
 * The driver names every state it publishes, so this is a floor rather than the
 * usual answer: a chat whose label came from a log line written by a process
 * that has since died would otherwise draw that dead process's last word.
 */
const OWN_WORD: Record<SessionState, string> = {
  // Read only for a chat that has something to come back to; one nobody has
  // spoken in yet never reaches this row ({@link standing}).
  starting: 'Resuming',
  idle: 'Ready',
  thinking: 'Thinking',
  streaming: 'Answering',
  running_tool: 'Running',
  waiting_for_agents: 'Running in background',
  waiting_permission: 'Needs input',
  // The same word a chat somebody else holds has always drawn for this, and
  // deliberately not the adapter's own ("Compacting"): one event, one word,
  // whoever is driving (bw-ryh3).
  compacting: 'Compacting',
  stopped: 'Stopped',
  errored: 'Failed',
  dormant: 'Closed',
};

/** Which mark each of our own states wears, per {@link StateMark}. */
const OWN_MARK: Record<SessionState, StateMark> = {
  starting: 'working',
  idle: 'ready',
  thinking: 'thinking',
  streaming: 'answering',
  running_tool: 'running',
  waiting_for_agents: 'helping',
  waiting_permission: 'waiting',
  compacting: 'compacting',
  stopped: 'stopped',
  errored: 'failed',
  dormant: 'closed',
};

/**
 * Which of the vocabulary each of our own states is.
 *
 * Our own driver has always published a state per second; what it never had was
 * a shared word for it, so the three busy ones all drew one mark and a chat of
 * ours read no better than a terminal's. They map straight across — the
 * vocabulary was built to hold both — and the states that are not the chat
 * doing something map to `idle`, because where it stands is the other half of
 * the reading and is drawn from {@link OWN_WORD} rather than from here.
 */
const OWN_DOING: Record<SessionState, Doing> = {
  starting: 'working',
  idle: 'idle',
  thinking: 'thinking',
  streaming: 'answering',
  running_tool: 'running',
  waiting_for_agents: 'helping',
  waiting_permission: 'waiting',
  compacting: 'compacting',
  stopped: 'idle',
  errored: 'idle',
  dormant: 'idle',
};

/** The states in which an agent of ours owes an answer. */
const OWN_WORKING: ReadonlySet<SessionState> = new Set<SessionState>([
  'starting',
  'thinking',
  'streaming',
  'running_tool',
  'waiting_for_agents',
  'compacting',
]);

/**
 * Whether one of our own states counts seconds beside its word.
 *
 * Working, or waiting on them — the two things that are still going on while they
 * reads them. Exported because the live store stamps the moment they begin and
 * needs the same list the reading uses (live.ts).
 */
export function counting(state: SessionState): boolean {
  return OWN_WORKING.has(state) || state === 'waiting_permission';
}

/**
 * A chat's state with every working step counted as one: `working`.
 *
 * A chat at work moves between thinking, writing and running a tool many times
 * a second, and nothing read from the server about a chat (its row in a list,
 * what it owes the user) changes between those steps. Anything that asks the
 * server again when a chat's state changes keys on this, not on the state, or
 * it asks on every step, in every open window.
 */
export function workingAsOne(state: SessionState): SessionState | 'working' {
  return OWN_WORKING.has(state) ? 'working' : state;
}

export interface ChatStateInput {
  /** The state our own driver last published for this chat. */
  state: SessionState;
  /**
   * Whether anything has ever been said in this chat.
   *
   * Only `starting` needs it, and {@link standing} says why. Absent reads as
   * yes, so a caller that has no way of knowing — and every caller written
   * before the question was asked — reads a chat exactly as it always did.
   */
  spokenIn?: boolean;
  /** The word it published with it, if any. */
  label?: string | null;
  /** When that state began, ms since the epoch, for the loud seconds count. */
  since?: number | null;
  /**
   * When the turn that state is part of began — the quiet second number. Our
   * own driver restarts `since` on every change of words, which is what makes
   * it a step clock and this the only place the whole answer's length lives.
   */
  turnSince?: number | null;
  /** The external session the sidecar reports for this chat, if it is open in another program. */
  externalSession?: ExternalSession | null;
  /**
   * What this one is doing, in its own words — the command being run, why a
   * retry is waiting. Drawn beside the word, never in place of it.
   */
  detail?: string | null;
  /**
   * The call in flight, when the driver named one, said here in the app's own
   * words rather than the wire's.
   *
   * The transcript draws every call as a card, and the card's sentence comes
   * from one classifier (`tool-call-summary.ts`): "Running Python: import time;
   * time.sleep(45)". The status under that card was drawn from the command
   * itself, so the two said the same call in two vocabularies an inch apart —
   * the manager: "the status message doesn't use the same classifer that the
   * cards use" (bw-gci9). It is read here, once, so the foot of a chat and its
   * row in the rail cannot disagree either.
   */
  call?: RanCall | null;
}

/**
 * The call in flight in the app's own words, or nothing to say about it.
 *
 * The same sentence the call's own card in the transcript draws, put in the
 * present because this is read while the call is still running (bw-gci9). A
 * call the classifier does not place falls through to the driver's `detail`,
 * which says something true either way.
 */
function saidOfCall(input: ChatStateInput): [string, string | null] | null {
  const call = input.call ?? null;
  if (!call) return null;
  const said = whatItRan(call.name, call.input, call)?.said;
  if (!said) return null;
  const now = whileItRuns(said);
  // Where the card's own sentence already breaks: "Running Python: import
  // time; time.sleep(45)" is a name and then the thing it was given, and the
  // chip is built out of exactly those two halves — a head that never gives
  // way and a clause that is truncated on a narrow rail. Split anywhere else
  // and the head is a path; not split at all and the rail loses its counter to
  // a sentence that cannot shrink (chat-state-chip.tsx).
  const at = now.indexOf(': ');
  return at > 0 ? [now.slice(0, at), now.slice(at + 2)] : [now, null];
}

/**
 * Which of our own states a chat is really in.
 *
 * One word, `starting`, is published for two different things: a conversation
 * being woken with everything already said in it, and a chat that has just been
 * made and never asked anything. Only the first is coming back from somewhere.
 * The second has no turn to watch, so its clock counted from the moment it was
 * created — a spinner reading `Starting 0s` over a blank chat, and a row beside
 * it saying `Resuming 6s` from a chat that had never been anywhere.
 *
 * So a chat nothing has been said in stands where it is, and the word, the
 * mark, whether the mark moves and both clocks all follow from that. Unless its
 * agent says how far the start is, such as a download: that is work to watch.
 * Decided here for the reason everything else is: four screens draw this and
 * they must not disagree about which of the two a chat is.
 */
function standing(input: ChatStateInput): SessionState {
  return input.state === 'starting' && input.spokenIn === false && !input.detail ? 'idle' : input.state;
}

/**
 * The one reading. Every screen draws this and nothing else.
 *
 * An external session is read from what its client reports, not from our own
 * last state: our state for such a chat is `dormant` — no agent of ours is
 * attached — and showing "Closed" for a terminal in the middle of a turn would
 * be wrong. The reverse also applies: a chat of ours that is responding is
 * never an external session, because the server removes provider processes
 * owned by our driver before publishing the external session set. A read-only
 * follower may itself be awake while it tails an external transcript.
 */
export function chatState(input: ChatStateInput): ChatState {
  const session = input.externalSession ?? null;
  if (session) {
    const doing = session.doing;
    return {
      working: isWorking(doing),
      // An external session can be stopped on a permission prompt too, and it
      // shows the same warning mark ours does. This used to be `false` because
      // the prompt is answered in the other program, not here; but the screen
      // still has to show that the chat is waiting for input (bw-jaoz.14.3).
      waiting: doing === 'waiting',
      doing,
      word: DOING_WORD[doing],
      detail: session.detail ?? null,
      told: session.told ?? false,
      // An external session that is doing nothing is "Idle"; the badge beside
      // it shows which program has it open.
      mark: DOING_MARK[doing],
      since: DOING_COUNTS[doing] ? session.since : null,
      turnSince: DOING_COUNTS[doing] ? turnWorthSaying(session.since, session.turnSince ?? null) : null,
      external: { client: session.client },
    };
  }

  const state = standing(input);
  // The call's own sentence stands IN PLACE OF the word, not beside it: it is
  // already a verb phrase in the present — "Running Python: import time;
  // time.sleep(45)" — and drawn as a clause after the standing's word the line
  // read "Running · Running Python: …", the same verb twice in eight
  // characters (bw-gci9).
  const said = state === 'running_tool' ? saidOfCall(input) : null;
  const word = said?.[0] ?? (input.label && input.label.length > 0 ? input.label : OWN_WORD[state]);
  const working = OWN_WORKING.has(state);
  return {
    working,
    waiting: state === 'waiting_permission',
    doing: OWN_DOING[state],
    word: word ?? '',
    detail: counting(state) ? (said ? said[1] : input.detail ?? null) : null,
    // Our own driver publishes its state every second; nothing here is inferred.
    told: true,
    // Off the state and never off the word: the driver names its own states, so
    // the word can be anything it likes while the standing behind it is one of
    // ten we know (bw-ja9l.12).
    mark: OWN_MARK[state],
    since: working || state === 'waiting_permission' ? (input.since ?? null) : null,
    turnSince:
      working || state === 'waiting_permission'
        ? turnWorthSaying(input.since ?? null, input.turnSince ?? null)
        : null,
    external: null,
  };
}

/**
 * Where a subagent stands, in the chat's own state words.
 *
 * A subagent has states of its own — running, waiting, parked, done,
 * failed, stopped — and the user should not have to learn a second set. Each is mapped
 * here to a chat state, so the mark on a subagent's card is the mark the user already
 * knows from the chat's own line and from the row in the list.
 *
 * `parked` is the only one that needs a word of its own: it is still running,
 * so it wears the running mark, and "Working" would not say the thing that is
 * true about it.
 */
const SUBAGENT_STATES: Record<AgentState, { state: SessionState; label: string | null }> = {
  running: { state: 'running_tool', label: null },
  waiting: { state: 'waiting_permission', label: null },
  parked: { state: 'running_tool', label: 'In background' },
  done: { state: 'idle', label: 'Done' },
  failed: { state: 'errored', label: null },
  stopped: { state: 'stopped', label: null },
};

/** The last thing this subagent produced, or null before it has produced one. */
function itsLastRow(row: SubagentRow, items: readonly TranscriptItem[]): TranscriptItem | null {
  // The call that started it is the join key everywhere, not the id the SDK
  // gave the agent: that is what its rows carry (fold.ts, `parentId`).
  const key = row.toolCallId ?? row.id;
  for (let i = items.length - 1; i >= 0; i--) {
    const item = items[i]!;
    if ('parentId' in item && item.parentId === key) return item;
  }
  return null;
}

/**
 * What one subagent is doing this second, for the card that stands in for it.
 *
 * Read from the subagent's own rows rather than from the progress the SDK sends
 * about it. The SDK reports about twice a minute, so a card drawn from
 * {@link SubagentRow.doing} alone goes on saying "Reading the router" for half a
 * minute after the router was read. Its rows arrive as they happen, and now
 * that they are no longer drawn in the manager's transcript they are exactly
 * what the card is for.
 *
 * No seconds: `since` is left null on purpose, because the card counts its own
 * clock beside this, and two counts of one thing that disagree by a second is
 * a fault this app has already fixed once (bw-jaoz.6).
 *
 * A subagent that has finished settles rather than going blank — Done, Failed,
 * Stopped — because a card whose line empties reads as a card that has lost
 * track of its own work.
 */
export function subagentState(row: SubagentRow, items: readonly TranscriptItem[]): ChatState {
  const { state, label } = SUBAGENT_STATES[row.state];
  // Over is over, and waiting is the user's turn: neither reading is improved by
  // whatever row happened to arrive last.
  if (isOver(row.state)) return chatState({ state, label, since: null });
  if (row.state === 'waiting') return chatState({ state, label, since: null, detail: row.doing });

  const last = itsLastRow(row, items);
  if (last?.kind === 'tool' && last.status === 'running') {
    // Its own present-tense line where the SDK has sent one for this call, the
    // call's own title otherwise. Never the bare name of the tool: the title is
    // what the transcript would have drawn, and this card stands in for it.
    return chatState({ state: 'running_tool', label, since: null, detail: last.summary ?? last.title });
  }
  if (last?.kind === 'thinking' && !last.done) return chatState({ state: 'thinking', label, since: null });
  if (last?.kind === 'message' && last.role === 'assistant' && !last.done) {
    return chatState({ state: 'streaming', label, since: null });
  }
  // Nothing of its own to read yet, or a moment between rows: the SDK's last word.
  return chatState({ state, label, since: null, detail: row.doing });
}

/**
 * The two tiers of truth, in the one order they are ever combined.
 *
 * **Told** is a signal the session emitted about itself — our own driver's
 * published state, or a hook the session fired as it began compacting or put a
 * permission prompt up. It is exact.
 *
 * **Read** is what we worked out from the tail of its record. It is a good
 * guess and it is never better than a fact, so it never wins.
 *
 * The order is a rule rather than a preference, because the failure it prevents
 * is one-sided: a read that overrides a told signal draws a confident wrong
 * word (a compacting chat, silent for two minutes, reads as a chat somebody
 * walked away from), while a told signal that overrides a read one is only ever
 * more specific than what it replaced.
 *
 * `unknown` on either side is that side declining to say, not an answer, so it
 * never displaces the other.
 */
export function whatItIsDoing(now: {
  told: { doing: Doing; since: number | null; detail?: string | null } | null;
  read: { doing: Doing; since: number | null; detail?: string | null } | null;
}): { doing: Doing; since: number | null; detail: string | null; told: boolean } {
  const said = now.told && now.told.doing !== 'unknown' ? now.told : null;
  const seen = said ?? now.read;
  if (!seen) return { doing: 'unknown', since: null, detail: null, told: false };
  return {
    doing: seen.doing,
    since: DOING_COUNTS[seen.doing] ? seen.since : null,
    detail: seen.detail ?? null,
    told: said !== null,
  };
}

/**
 * How long a record must have been quiet before a chat nothing else will speak
 * for is called idle.
 *
 * A host-driven process writes no status, so the only sign of life left is its
 * own record growing. Ten seconds is long enough to cover the gap between two
 * lines of one answer — a tool call that takes a while writes nothing while it
 * runs — and short enough that a chat somebody walked away from stops claiming
 * to be working while the user watches it.
 */
export const RECORD_QUIET_MS = 10_000;

/**
 * What an external session is doing, from the two available signals.
 *
 * The client's own status wins whenever it reports one: it is the tool saying what
 * it is doing rather than us inferring it from a file. Failing that, the record
 * moving is the only evidence on the machine — measured wrong for liveness
 * (a working chat was silent for 488 seconds, §6.3.4) but right for this, which
 * is the opposite question: a record that grew a moment ago is a chat producing
 * something now. And failing both, `unknown`, which draws no claim at all.
 *
 * Two of the vocabulary's words are not answers to "is anything happening" at
 * all, and neither the status bit nor a modified time will ever reach them: a
 * chat blocked by a usage limit, and one whose work is being done by subagents.
 * Both are read off the record instead — the words on its last line, and the
 * files of the subagents it started ({@link tailState}) — and both are preferred
 * to the timers, which cannot contradict them because they are answering a
 * narrower question.
 *
 * `burstAt` is when this chat was first seen working in the current burst, kept
 * by the caller across beats, so the turn counted is the turn's and not the
 * beat's. It comes back as `turnSince`, the quiet number; `since` is the start
 * of the step, which for a record we are only reading is its last write.
 */
export function externalDoing(args: {
  status: string | null;
  statusAt: number | null;
  recordMovedAt: number | null;
  /**
   * Whether the end of the record leaves an answer owed, or null when nothing
   * could be read. {@link answerOwed}.
   */
  owed: boolean | null;
  /**
   * What that same last line named outright, where it named one of the two
   * states a modified time cannot reach. {@link tailState}.
   */
  tail?: TailState | null;
  /**
   * How many subagents this chat has started that are still working, and when the oldest
   * started — asked as a question rather than passed as a number, because the
   * answer is a directory listing and it is wanted in one case only: a turn of
   * its own that is over while theirs are not. Every other reading below is
   * settled without touching the disk again, and this is not asked at all.
   */
  subagentsOut?: () => { out: number; since: number | null };
  burstAt: number | null;
  now: number;
}): { doing: ExternalDoing; since: number | null; turnSince: number | null; detail?: string | null } {
  // The status bit says busy and nothing about steps: one clock, and no second
  // number to draw beside it.
  if (args.status === 'busy') return { doing: 'working', since: args.statusAt, turnSince: null };
  if (args.status === 'idle') return { doing: 'idle', since: null, turnSince: null };
  // A turn in flight, whether or not anything has been written this minute.
  //
  // The last line written is where the current step began: a command is issued,
  // the record moves, and then it runs silently for as long as it runs. That is
  // the number the user is watching. The burst's own start is the turn behind
  // it, and it goes in the quiet second place rather than over the top of the
  // step (bw-jaoz.14.4).
  // What the last line SAID, before what its date implies. The two readings are
  // of the same line, so this costs nothing extra and is strictly more specific:
  // it names the step where the timers can only say that there is one.
  if (args.tail) {
    return {
      doing: args.tail.doing,
      since: args.recordMovedAt ?? args.burstAt ?? args.now,
      turnSince: args.burstAt,
      detail: args.tail.detail,
    };
  }
  if (args.owed === true) {
    return { doing: 'working', since: args.recordMovedAt ?? args.burstAt ?? args.now, turnSince: args.burstAt };
  }
  if (args.recordMovedAt === null) return { doing: 'unknown', since: null, turnSince: null };
  const moving = args.now - args.recordMovedAt < RECORD_QUIET_MS;
  if (!moving) {
    // Its own turn is over and a subagent's is not. A subagent's turns are in
    // a file of its own and the chat's record says nothing more about it once
    // it has been started, so a chat with three subagents mid-flight drew Idle —
    // and it is the ordinary way they run: of the 1,445 dispatches on this
    // machine, 1,344 were answered within two seconds and left the subagent
    // working detached behind them (2026-08-22).
    const subagents = args.subagentsOut?.() ?? { out: 0, since: null };
    if (subagents.out > 0) {
      return {
        doing: 'helping',
        since: subagents.since,
        // The chat's own turn ended, so there is no turn of its own left to
        // count: the subagents' own start is the only clock this state has.
        turnSince: null,
        detail: subagentCount(subagents.out),
      };
    }
    return { doing: 'idle', since: null, turnSince: null };
  }
  return { doing: 'working', since: args.recordMovedAt, turnSince: args.burstAt };
}

/**
 * Does the end of a chat's record leave an answer owed?
 *
 * The question the ten-second rule below could not answer. A think writes
 * nothing at all — a minute of it, two minutes of it — so a chat in the middle
 * of one looked exactly like a chat somebody had walked away from, and the mark
 * on it went out and came back with every command it ran: the manager's "the
 * working chip only shows when its running some commands" (bw-jaoz.4).
 *
 * The last thing written says it — but only once the SDK's own lines are told
 * from the user's. The SDK writes into the user's half of a record: the
 * marker it leaves when a turn is stopped, and the echo of every slash command
 * typed. Read as prompts, those left a chat drawing Working for ever, because
 * no answer is ever coming for them. Measured over every record on this machine
 * (2,775 of them, 2026-08-21): 182 that nothing had touched for an hour still
 * read as a turn in flight, and 152 of those were one of those two lines.
 *
 * So the rules, each one measured and each one the SDK's own where it has one
 * (docs/agent-workbench.md §6.3.5):
 *
 * - The user's own words leave an answer owed. So does a tool's result coming
 *   back, and so does an assistant line that asked for a tool.
 * - An assistant line that only thought leaves the turn in flight: nothing ends
 *   on a thought. No record on this machine ends on one, so this costs nothing
 *   and it is the whole of what a long think looks like from outside.
 * - The line the SDK writes when the user stops a turn owes nothing, and
 *   neither does the echo of a slash command. Both are matched with the SDK's
 *   own patterns, lifted from its reader rather than guessed at.
 * - A compaction's summary owes nothing by itself; the SDK does not count it as
 *   something the user said either.
 *
 * False, not true, when nothing could be read: a record that is not there
 * cannot say a turn is in flight. What it cannot say is left to the quiet timer
 * above.
 */
export function answerOwed(
  // Open, because the SDK's own declaration of a stored line is open: three
  // named keys and `[k: string]: unknown` for everything else it writes there.
  said: { type?: string; message?: unknown; isCompactSummary?: boolean; [k: string]: unknown } | null,
): boolean {
  if (!said) return false;
  if (said.type === 'assistant') return assistantOwes(said.message);
  if (said.type !== 'user') return false;
  // Not the user talking, per the SDK's own reader, which skips it when it
  // looks for the last thing the user said.
  if (said.isCompactSummary === true) return false;

  const content = (said.message as { content?: unknown } | null | undefined)?.content;
  const spoken: string[] = [];
  if (typeof content === 'string') {
    spoken.push(content);
  } else if (Array.isArray(content)) {
    for (const block of content) {
      const part = block as { type?: string; text?: unknown } | null;
      if (!part) continue;
      // A tool answering back is the middle of a turn, whatever else is on the
      // line — the SDK stops reading a line the moment it sees one, for the
      // same reason: it is not the user.
      if (part.type === 'tool_result') return true;
      if (part.type === 'text' && typeof part.text === 'string') spoken.push(part.text);
    }
  }
  // A line with nothing readable on it — an image, a shape nothing here knows —
  // is the user putting something there.
  if (spoken.length === 0) return true;
  return spoken.some((line) => {
    const words = line.replaceAll('\n', ' ').trim();
    if (!words) return false;
    return !STOPPED_BY_HAND.test(words) && !SDK_WROTE_IT.test(words);
  });
}

/**
 * The SDK's own marker for a turn the user stopped.
 *
 * Its literal, from the SDK's reader (`sdk.mjs`, the pattern it tests a user
 * line against before calling it something the user said): a stopped turn and a
 * stopped tool call both write it, differing only inside the brackets.
 */
const STOPPED_BY_HAND = /^\[Request interrupted by user[^\]]*\]/;

/**
 * A slash command's own echo, and the output it printed.
 *
 * The SDK writes both into the user's half of the record. Its own reader
 * skips any line opening with a tag of this shape; this list is the narrower
 * one — the tags that are the SDK talking to itself — because two others of
 * that shape, a subagent's finish notice and a reminder pushed into a turn, ARE
 * things an agent is expected to answer, and calling those settled would put a
 * chat back to sleep in the middle of the turn they started.
 */
const SDK_WROTE_IT =
  /^<(?:command-name|command-message|command-args|local-command-stdout|local-command-stderr)[\s>]/;

/**
 * Whether an assistant's last line leaves its own turn unfinished.
 *
 * Asking for a tool does. Thinking with nothing said does — a turn never ends
 * on a thought, and the SDK writes a thought as its own line, so this is what
 * the middle of a long think looks like from outside (43,814 such lines on this
 * machine, and not one record that ends on one). Anything it actually said is
 * the turn over.
 */
function assistantOwes(message: unknown): boolean {
  const content = (message as { content?: unknown } | null | undefined)?.content;
  if (!Array.isArray(content)) return false;
  let thought = false;
  let spoke = false;
  for (const block of content) {
    const kind = (block as { type?: string } | null)?.type;
    // Every block, not the first that says something: a line can say a word and
    // then call a tool, and it is the call that decides.
    if (kind === 'tool_use') return true;
    if (kind === 'text') spoke = true;
    if (kind === 'thinking') thought = true;
  }
  return thought && !spoke;
}

/** The shape the SDK stores a line in, as open as its own declaration of one. */
type StoredLine = { type?: string; message?: unknown; [k: string]: unknown };

/**
 * A state a record's own last line names, and what that line says about it.
 *
 * Only the two the timers cannot reach. Everything else about a chat somebody
 * else is driving is a question of whether anything is happening, which a
 * modified time answers; these two are questions of WHAT, which only the words
 * on the line answer.
 */
export interface TailState {
  doing: Extract<Doing, 'retrying' | 'helping'>;
  /** Its own text or its own count — the reset time, the brief, the number out. */
  detail: string | null;
}

/**
 * What the end of a record names outright, where it names one of those two.
 *
 * A chat blocked by a usage limit is doing nothing at all and is not idle: it
 * is waiting on a clock it will not miss, and the user wants the time it comes
 * round. A chat blocked on a subagent is working, but not at anything of its own,
 * and six minutes of "Working" with no hint that the six minutes belong to
 * somebody else is the reading the manager complained about in its other form.
 *
 * Both are written down, and both were being thrown away. Measured over every
 * record on this machine (1,116 of them, 2026-08-22): 234 lines saying a limit
 * was hit, and 77 records whose last line is one — every one of those chats
 * drawing Idle while it sat waiting for the reset. And 1,445 subagent dispatches,
 * of which 101 were still unanswered two seconds later, the longest for 616
 * seconds: ten minutes of a chat claiming to be working at something of its own.
 *
 * Null when the line names neither, which is the ordinary case and leaves the
 * timers to answer as they did before.
 */
export function tailState(said: StoredLine | null): TailState | null {
  if (!said || said.type !== 'assistant') return null;
  // The SDK's own flag for a line it wrote in place of an answer. Asked first
  // because such a line carries text and nothing else, so the subagent check below
  // could never match it anyway — but the order says which is meant.
  if (said.isApiErrorMessage === true) return heldByALimit(said.message);
  return subagentsStarted(said.message);
}

/**
 * The SDK's own words for a limit, and the time it lifts.
 *
 * Its literal, over the 234 real lines above: `You've hit your session limit ·
 * resets 4:40pm (Asia/Karachi)` — weekly in place of session on the long ones,
 * a date in front of the time when the wait needs one (`resets Aug 23, 1pm`),
 * and ` · progress saved` after it when the turn was kept.
 *
 * Only the reset survives into the detail. Which limit was hit does not change
 * what the user does about it, and the time is the whole of what they want.
 * The zone in brackets is dropped: the SDK prints this machine's own, and the
 * app is read on this machine.
 *
 * Every other thing the SDK files as an API error is deliberately left to the
 * timers — a server overloaded, a connection lost mid-answer, credits run out,
 * a login gone stale (all four are on this disk). Not one of them names a
 * moment when anything resumes, and drawing Retrying over them would promise
 * a retry that is never coming.
 */
const A_LIMIT_LIFTING = /\blimit\b[^·]*·\s*(resets\b[^·(]+)/i;

/**
 * Everything a stored line said in words.
 *
 * The SDK's own notices are text blocks like any other, and one of them is
 * written in several — so the blocks are joined rather than the first one taken.
 */
function wordsOn(message: unknown): string {
  const content = (message as { content?: unknown } | null | undefined)?.content;
  if (typeof content === 'string') return content;
  if (!Array.isArray(content)) return '';
  const words: string[] = [];
  for (const block of content) {
    const part = block as { type?: string; text?: unknown } | null;
    if (part?.type === 'text' && typeof part.text === 'string') words.push(part.text);
  }
  return words.join(' ');
}

function heldByALimit(message: unknown): TailState | null {
  const lifting = A_LIMIT_LIFTING.exec(wordsOn(message));
  if (!lifting) return null;
  return { doing: 'retrying', detail: lifting[1]!.trim() };
}

/** The SDK's name for the call that starts a subagent, and the name it used before. */
const SUBAGENT_CALLS: ReadonlySet<string> = new Set(['Agent', 'Task']);

/** How much of a brief fits beside a word, before it is truncated. */
const BRIEF_ROOM = 48;

/**
 * The subagents a line started and is still waiting on.
 *
 * A record is written by appending, so a dispatch standing at the END of one is
 * a dispatch nothing has answered yet: the chat is blocked on somebody else's
 * work. Both names are accepted — `Agent` is the call now, `Task` was the call
 * before, and records written by the older SDK are still on the disk.
 *
 * One subagent names itself: the brief its sender wrote is on the call, and it
 * says vastly more than the number 1. Several are a count, because eight briefs
 * do not fit beside a word.
 */
function subagentsStarted(message: unknown): TailState | null {
  const content = (message as { content?: unknown } | null | undefined)?.content;
  if (!Array.isArray(content)) return null;
  const sent: { description?: unknown; subagent_type?: unknown }[] = [];
  for (const block of content) {
    const part = block as { type?: string; name?: unknown; input?: unknown } | null;
    if (part?.type !== 'tool_use') continue;
    if (typeof part.name !== 'string' || !SUBAGENT_CALLS.has(part.name)) continue;
    sent.push((part.input ?? {}) as { description?: unknown; subagent_type?: unknown });
  }
  if (sent.length === 0) return null;
  return { doing: 'helping', detail: sent.length === 1 ? oneBrief(sent[0]!) : subagentCount(sent.length) };
}

/** What one subagent was started to do, in as much of the sender's own words as fits. */
function oneBrief(input: { description?: unknown; subagent_type?: unknown }): string {
  const said = typeof input.description === 'string' ? input.description.trim().split('\n')[0]!.trim() : '';
  if (said) return said.length > BRIEF_ROOM ? cutShort(said) : said;
  // No brief on the call: the subagent type is the next most useful thing, and
  // the count is what is left when the call says neither.
  const kind = typeof input.subagent_type === 'string' ? input.subagent_type.trim() : '';
  return kind || subagentCount(1);
}

/**
 * A brief too long for the room, cut back to a whole word.
 *
 * Cut on the character alone it reads as broken rather than shortened — "holds
 * at the e…" — so the last part-word goes with it, unless dropping it would
 * discard most of what there was room for.
 */
function cutShort(said: string): string {
  const room = said.slice(0, BRIEF_ROOM - 1);
  const lastGap = room.lastIndexOf(' ');
  return `${(lastGap > BRIEF_ROOM / 2 ? room.slice(0, lastGap) : room).trimEnd()}…`;
}

/** The count, said the way a reader says it. */
export function subagentCount(out: number): string {
  return out === 1 ? '1 subagent' : `${out} subagents`;
}

/**
 * Where the chat is open, one label per kind of external client — and the only
 * place they are written.
 *
 * Two places show this: the badge's tooltip on a row, and the line shown in
 * place of an external session's message input. They were typed out separately, so
 * a wording change had to be made twice and could drift apart between two
 * things the user sees within a second of each other (bw-96is.13).
 *
 * Who has it, never what they are doing. The mark beside it is the only thing
 * that speaks for that, and a sentence claiming somebody was working
 * contradicted an "Idle" mark an inch away (bw-96is.9).
 *
 * No full stop: the callers punctuate, because one of them continues the
 * sentence.
 */
export const CLIENT_LABEL: Record<ExternalClient, string> = {
  terminal: 'This chat is open in a terminal',
  program: 'This chat is open in another app',
};

/**
 * The line shown in place of an external session's message input.
 *
 * Here rather than in the component because it has to agree with the mark
 * beside it, and the mark is read here. It said "Somebody is working in this
 * chat" whatever the client was doing, so a chat whose terminal had gone quiet
 * drew Idle and a line claiming somebody was working in it, a foot apart
 * (bw-96is.9). What is always true is that they have it open; the working half
 * is added only when the mark says so.
 *
 * It says the input returns when the other session closes the conversation, not
 * when it stops working: a terminal that has stopped working still has it open.
 */
export function externalSessionLine(state: ChatState): string {
  const open = CLIENT_LABEL[state.external?.client ?? 'program'];
  const now = state.working ? ', and is working in it now' : '';
  return `${open}${now}. Output appears here live. The message input returns when the other session closes the chat.`;
}
