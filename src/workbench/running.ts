/** Who has a chat open: this app, another program, or nobody. */

import { asleepHere, type SessionState } from '@/workbench/protocol';

/** Current ownership, deliberately separate from immutable session origin. */
export type SessionOwnership =
  | { kind: 'atelier' }
  | { kind: 'elsewhere'; externalId: string }
  | { kind: 'unowned'; externalId: string | null };

/**
 * One provider-neutral ownership state machine.
 *
 * A terminal-created chat is not permanently external. While no driver is
 * attached it is unowned (kind 'unowned') and may be resumed by the first send;
 * while another live process has it open, it is external and read-only. An Atelier provider
 * driver makes it ours; a read-only Atelier follower does not take ownership.
 */
export function sessionOwnership(
  state: SessionState,
  externalId: string | null | undefined,
  inUseElsewhere: boolean,
): SessionOwnership {
  // The server removes provider processes driven by this Atelier registry
  // before publishing the external session set. A remaining entry is explicit
  // outside ownership and outranks a stale state or a read-only follower
  // session that happens to be awake while it tails the external transcript.
  if (externalId && inUseElsewhere) return { kind: 'elsewhere', externalId };
  if (!asleepHere(state)) return { kind: 'atelier' };
  return { kind: 'unowned', externalId: externalId ?? null };
}

/** Whether the shared composer may accept a message. An external chat accepts
 * a draft too; sending it performs the explicit ownership transfer. */
export function canCompose(ownership: SessionOwnership): boolean {
  return ownership.kind === 'atelier' || ownership.kind === 'unowned' || ownership.kind === 'elsewhere';
}

/**
 * Is the chat on the screen one that ANOTHER program is driving?
 *
 * The message input depends on this. Typing into such a chat would wake a second
 * agent on the same conversation and the two would write over each other's
 * record, so the box says why instead (bw-dmxj.6).
 *
 * Asleep is half the question, and it is the half that is easy to leave out.
 * Every agent this app drives is a process of its provider like any other, so
 * OUR OWN open chat is in the running set exactly like a terminal's. What tells them apart is that a chat we drive is idle between
 * turns and never dormant — and without that half the box would lock during
 * our own work, which is when steering matters most.
 *
 * `running` is null until the app-wide stream has said what is running, which
 * is a beat after the chat itself is drawn — and a beat is long enough to type
 * a message into a box that looks ordinary. So the chat's own facts carry what
 * was true when it was opened, and that answers until the stream speaks; once
 * it has, the stream is the answer, because the other program may have
 * stopped since (bw-dmxj.8).
 */
export function openElsewhere(
  state: SessionState,
  externalId: string | null | undefined,
  running: ReadonlySet<string> | null,
  saidAtOpen = false,
): boolean {
  const external = !!externalId && (running === null ? saidAtOpen : running.has(externalId));
  return sessionOwnership(state, externalId, external).kind === 'elsewhere';
}

/**
 * Whether the stream's running set is still the newer of the two answers.
 *
 * `openElsewhere` lets the stream overrule what the chat said of itself when
 * it was opened, because the other program may have stopped since. That is
 * the right order only while the stream spoke LAST. The running set is read
 * on a two-second beat, and starting a chat takes longer than a beat: the
 * provider process this app spawns writes its own marker as it starts, and a
 * beat that lands before the server has written down that the process is ours
 * publishes it as somebody else's. The chat is then opened, its facts read
 * (and they say nobody else is in it, because by then the server knows), and
 * the message input showed the "open in another program" line over it anyway until the next beat —
 * a blue flash on every chat started from the app (bw-cwap).
 *
 * So the two are dated, and the later reading answers. The server takes a
 * fresh reading before it replies to the command that starts a chat, which
 * closes the gap on its side; this closes it on the side that draws, for the
 * beat between a frame already in flight and the reply.
 */
export function streamStillAnswers(runningAt: number | null, factsAt: number | null): boolean {
  if (runningAt === null || factsAt === null) return true;
  return runningAt >= factsAt;
}

/**
 * Which provider conversation a chat runs on. The live store is the one
 * answer while it holds the chat — its `null` means the conversation was let
 * go (a profile switch does that) and is not a gap for an older read to fill.
 * The chat's facts answer only before the stream has named the chat
 * (bw-ljko.3).
 */
export function conversationOf(
  live: { externalId: string | null } | undefined,
  facts: { externalId?: string | null } | null | undefined,
): string | null {
  return live ? live.externalId : (facts?.externalId ?? null);
}
