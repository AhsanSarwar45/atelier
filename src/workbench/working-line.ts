/**
 * Whether the working indicator under the last message shows a turn in
 * progress, and whose status label it uses.
 *
 * It used to show only when one of our own drivers was busy, so a chat running
 * in an external session (e.g. a terminal) showed no indicator while its status
 * chip said Working (bw-jaoz.3).
 *
 * The decision is now made here, from the same state the chip uses, so the two
 * always agree. Our driver's status wins when there is one, because it reports
 * its state every second, while an external session's status is inferred from
 * a file.
 *
 * Pure and out of the component so it can be read on its own: the component
 * around it is a chat screen with a stream, a store and a text box in it.
 */
import type { ChatState, Doing } from '@/workbench/chat-state';

/** Everything the line draws, or nothing when no turn is in flight. */
export interface WorkingLineNow {
  /** What is happening, in the words of whoever is doing it. */
  label: string;
  /**
   * What this particular one is, beside the label: the time a limit lifts, how
   * many subagents are running. Off the one reading, so the foot and the chip an inch
   * above it name the same thing (bw-jaoz.14.8).
   */
  detail: string | null;
  /**
   * What the bar fills against, in milliseconds — this project's own median
   * once the app has watched enough of its runs, null for the machine-wide one
   * (compaction-progress.ts).
   */
  typicalMs: number | null;
  /**
   * Which of the things a chat does this is, off the one reading — so the line
   * can draw what a word cannot. Compacting is the state that gets a bar
   * (bw-jaoz.14.5); everything else is open-ended and gets a clock.
   */
  doing: Doing;
  /** When THIS step started, ms since the epoch, for the count beside the label. */
  since: number | null;
  /**
   * When the whole turn started, for the quieter number beside that one. Null
   * when the step already says everything there is to say (turnWorthSaying).
   */
  turn: number | null;
  /** The provider's own count for the call being made, in seconds; 0 when none. */
  reported: number;
  /** It is waiting on the user rather than working — a different mark. */
  waiting: boolean;
  /** Thinking the provider did but withheld, as its own estimate of the size. */
  thought: number;
}

/**
 * The tool call in progress, from our own driver or, since an external
 * session's transcript is now rendered as it is written (bw-jaoz.5), from the
 * external session.
 */
export interface CallInFlight {
  title: string;
  seconds: number;
  /**
   * When the call began, as the record dates it, ms since the epoch; 0 when it
   * does not say. The count beside the label runs from here, so it survives a
   * reload instead of starting again from the moment the page opened
   * (bw-iavgo.1).
   */
  startedAt?: number;
}

export function workingLine(now: {
  /** Whether a driver of ours owes an answer on this chat. */
  busy: boolean;
  /** Our own driver's word for what it is doing. */
  label: string;
  /** When our own driver started owing that answer. */
  since: number | null;
  /** Our own driver is waiting on the user. */
  waiting: boolean;
  /** Our own driver's withheld thinking. */
  thought: number;
  /** The one reading, as the chip beside it draws it (chat-state.ts). */
  state: ChatState;
  running: CallInFlight | null;
  /** How long this project's compacting runs take, when it has enough of its own. */
  typicalMs?: number | null;
}): WorkingLineNow | null {
  const useCall = now.state.doing === 'running';
  const reported = useCall ? (now.running?.seconds ?? 0) : 0;
  const began = useCall ? (now.running?.startedAt || null) : null;
  if (now.busy) {
    return {
      // The one reading's word, which IS the driver's own when the driver named
      // one: a chat of ours now publishes its standing without a word half the
      // time and leaves the vocabulary to the screen, the same vocabulary the
      // rail draws for a chat another program holds (bw-xfb4). Read straight
      // off the driver's label, this line went blank the moment it did — a
      // spinner, a clock, and "· sleep 45" with nothing in front of it.
      label: now.state.word || now.label,
      detail: now.state.detail,
      typicalMs: now.typicalMs ?? null,
      doing: now.state.doing,
      since: began ?? now.since,
      // Off the one reading, so the line and the chip an inch above it cannot
      // disagree about whether the turn is worth a second number at all.
      turn: now.state.turnSince,
      reported,
      waiting: now.waiting,
      thought: now.thought,
    };
  }
  // Somebody else's turn. The label is the command they are running when there
  // is one — which is what their terminal is showing them — and their own state
  // word otherwise, so a think says Working rather than naming a stale call.
  // Never `waiting`: that state means the chat needs input from this user, and
  // a chat open in an external session needs input from that session instead.
  if (now.state.working) {
    const externalCall = now.state.doing === 'compacting' ? null : now.running;
    return {
      label: externalCall?.title ?? now.state.word,
      detail: now.state.detail,
      typicalMs: now.typicalMs ?? null,
      doing: now.state.doing,
      since: (externalCall?.startedAt || null) ?? now.state.since,
      turn: now.state.turnSince,
      reported: externalCall?.seconds ?? 0,
      waiting: false,
      thought: 0,
    };
  }
  return null;
}
