/**
 * What the machine says about itself, sorted two ways and drawn as one row.
 *
 * The two ways answer different questions and both are needed. The FAMILY says
 * how bad a line is and decides its colour. The AUDIENCE says who it is for and
 * decides whether the chat draws it before the user has touched anything.
 * With only the first, everything loud enough to have a colour was shown, and
 * most of what a chat drew by default was system bookkeeping —
 * a usage limit window opening, the mode a chat started in, an agent being
 * dispatched (bw-6jq5). The one measurement behind all of this is in
 * docs/agent-workbench.md §8.2.4 and is not copied here: two copies of a count
 * drift apart, and did.
 *
 * Both answers arrive with the line. Only the provider's adapter knows what its
 * program's messages mean, so it settles the family, the audience and the words
 * of each one, and this file draws what it was given.
 *
 * The family decides the colour and the mark. The families are severity and cause, not decoration: red always
 * means something failed, whichever of the eleven skins is on. Every colour
 * comes from a token the app already owns, so nothing new was invented for this
 * and a red here is the red on the board.
 *
 * What each family LOOKS like is next door in `system-message-style.ts`.
 */
import { linkIdOf } from '@/workbench/item-links';
import type { Audience, MachineFamily, NoteRank } from '@/workbench/protocol';
import { currentProviderMessages, providerMessageReads, type ProviderMessageAction, type ProviderMessageKind } from '@/workbench/provider-messages';
import type { TranscriptItem } from '@/workbench/use-session';

export type { Audience, MachineFamily };

/** Both audiences, their first — the order the filter stacks them in. */
export const AUDIENCES: Audience[] = ['you', 'machine'];

/**
 * Whose lines a chat does not draw until the user asks for them. The filter
 * turns this into the switch it remembers (`message-filter.ts`, bw-6jq5).
 */
export const OFF_BY_DEFAULT: Audience[] = ['machine'];

/** Every family, in the order they are written about — for tests and for the doc. */
export const FAMILIES: MachineFamily[] = [
  'stopped',
  'failed',
  'waiting',
  'memory',
  'background',
  'breathing',
];

/** The kind every one of the app's own asides is filed under. */
const APP_NOTICE = 'app/notice';

/**
 * Who one of the app's OWN asides is for, when it did not say.
 *
 * An aside carries its audience from the sidecar, and one recorded before there
 * were audiences carries only a family. A family that means something stopped,
 * failed, is being waited on or has changed what the chat remembers is theirs; the
 * app talking about itself is not.
 */
const ASIDE_FOR: Record<MachineFamily, Audience> = {
  stopped: 'you',
  failed: 'you',
  waiting: 'you',
  memory: 'you',
  background: 'machine',
  breathing: 'machine',
};

/**
 * One system message on the page, and every line folded into it, oldest first.
 *
 * A bad ten minutes on a busy service is eight retries, which is one thing that
 * happened eight times rather than eight things — read as eight it buries the
 * sentence either side of it (bw-jkh2.4). The chip says the newest of them,
 * because that is where the run had got to; opening it gives all eight in
 * order, so nothing a folded line said is lost.
 */
export interface MachineRow {
  row: 'machine';
  id: string;
  family: MachineFamily;
  audience: Audience;
  kind: string;
  /** What the kind's switch is called in the filter, when its provider named it. */
  label?: string;
  rank: NoteRank;
  /** Each notice folded here, oldest first; `linkId` is what a link to it names it by. */
  lines: { linkId: string; text: string; body: string | null; at?: number }[];
  /** Whether the run ends on a notice whose condition still stands. */
  current: boolean;
  /** What the user does about that condition. */
  action?: ProviderMessageAction | null;
}

export type DrawnRow = MachineRow | { row: 'other'; item: TranscriptItem };

/**
 * The family and the kind one row of a conversation draws as, or nothing if it
 * is not the machine talking. The filter asks this so that its switches stand
 * for what is on the page rather than for the shape the event arrived in.
 */
export const machineIn = (
  item: TranscriptItem,
  current?: ReadonlySet<string>,
): { family: MachineFamily; audience: Audience; kind: string } | null => {
  const line = systemMessageLine(item, current);
  return line === null ? null : { family: line.family, audience: line.audience, kind: line.kind };
};

/** What the chip says: where the run had got to. */
export const saidBy = (row: MachineRow): string => row.lines[row.lines.length - 1]?.text ?? '';

/** Whether anything folded here has more behind it than its one line. */
export const opensOn = (row: MachineRow): boolean =>
  row.lines.length > 1 || row.lines.some((l) => Boolean(l.body));

/**
 * The kind whose line offers to sign this chat's account in again, while it
 * is current.
 *
 * The condition only, never the provider's sentence: the condition is what
 * clears once the account is signed in. Both stay in the conversation as a
 * record of what happened (bw-lep5.1).
 */
export const NEEDS_SIGNING_IN: ReadonlySet<string> = new Set(['provider/authentication']);

/**
 * The conditions a notice on this page already states.
 *
 * One thing can arrive twice: the provider's program says it in a sentence, and
 * a moment later its adapter says what it MEANS. The sentence names the
 * condition it states (`SystemMessageText.signal`), and the notice wins: it carries
 * the time the limit lifts (`provider-messages.ts`) and keeps its own detail
 * behind a chevron (bw-gao7).
 */
function saidBySignal(items: TranscriptItem[]): Set<ProviderMessageKind> {
  const said = new Set<ProviderMessageKind>();
  for (const item of items) {
    if (item.kind === 'provider_message' && item.signal.phase === 'active') said.add(item.signal.kind);
  }
  return said;
}

/**
 * The conversation as it is drawn: every system message carrying its family, and
 * a run of one kind folded into a single row carrying all of them.
 *
 * Kind and loudness are what fold, never the wording: a retry counts up as it
 * goes — "1 of 5", then "2 of 5" — so folding on the sentence would fold
 * nothing at all and leave the run exactly as long as it was.
 *
 * The family and the audience have to agree as well, because the app's own
 * asides all arrive under the one kind and carry both beside it: two of them in
 * a row meant differently would otherwise fold, and the chip would wear the
 * first one's colour — or the first one's reader — over the last one's words.
 *
 * Nothing is dropped here on grounds of verbosity. A quiet line used to be
 * hidden unless a second control was on, so the filter counted status lines the
 * reader could not reach and reported none where there were thirty-three
 * (bw-jkh2.13). What they do not want to see, they switch off by name.
 */
export function drawnRows(
  items: TranscriptItem[],
  current: ReadonlySet<string> = currentProviderMessages(items),
): DrawnRow[] {
  const rows: DrawnRow[] = [];
  const alreadySaid = saidBySignal(items);
  for (const item of items) {
    // A notice that a condition cleared is not a line of its own: it is what
    // makes the notice before it no longer current.
    if (item.kind === 'provider_message' && item.signal.phase !== 'active') continue;
    const line = systemMessageLine(item, current);
    if (item.kind === 'message' && item.machine?.signal && alreadySaid.has(item.machine.signal)) continue;
    if (!line) {
      rows.push({ row: 'other', item });
      continue;
    }
    const last = rows[rows.length - 1];
    if (
      last?.row === 'machine' &&
      last.kind === line.kind &&
      last.rank === line.rank &&
      last.family === line.family &&
      last.audience === line.audience
    ) {
      last.lines.push({ linkId: linkIdOf(item), text: line.text, body: line.body, ...(line.at ? { at: line.at } : {}) });
      last.current = current.has(item.id);
      last.action = line.action;
      continue;
    }
    rows.push({
      row: 'machine',
      id: line.id,
      family: line.family,
      audience: line.audience,
      kind: line.kind,
      ...(line.label ? { label: line.label } : {}),
      rank: line.rank,
      lines: [{ linkId: linkIdOf(item), text: line.text, body: line.body, ...(line.at ? { at: line.at } : {}) }],
      current: current.has(item.id),
      ...(line.action ? { action: line.action } : {}),
    });
  }
  return rows;
}

/**
 * A note, or one of the app's own asides, as the same kind of row.
 *
 * An aside is the app talking about the chat rather than the machine talking
 * about itself, and it used to be a second, plainer line of its own — centred,
 * grey, and unlike everything around it (bw-jkh2.5). It carries the family the
 * sidecar gave it; one recorded before there were families is the app speaking,
 * which is what an aside is.
 */
function systemMessageLine(item: TranscriptItem, current?: ReadonlySet<string>): {
  id: string;
  family: MachineFamily;
  audience: Audience;
  kind: string;
  label?: string;
  rank: NoteRank;
  text: string;
  body: string | null;
  at?: number;
  action?: ProviderMessageAction | null;
} | null {
  const at = typeof item.at === 'number' && Number.isFinite(item.at) && item.at > 0 ? item.at : undefined;
  if (item.kind === 'provider_message') {
    const signal = item.signal;
    if (signal.phase !== 'active') return null;
    // A past sign-in request belongs in diagnostic history. Only a current
    // request can tell the user to sign in to the selected account.
    if (signal.kind === 'authentication' && current && !current.has(item.id)) {
      return {
        id: item.id, family: 'background', audience: 'machine', kind: 'provider/authentication',
        rank: 'note', text: 'Sign-in was required', body: signal.detail ?? null, at,
      };
    }
    const family: MachineFamily = signal.severity === 'blocking' ? 'stopped'
      : signal.severity === 'error' ? 'failed'
        : signal.severity === 'warning' ? 'waiting' : 'breathing';
    return {
      id: item.id,
      family,
      audience: signal.severity === 'info' ? 'machine' : 'you',
      kind: `provider/${signal.kind}`,
      rank: 'note',
      text: providerMessageReads(signal, Intl.DateTimeFormat().resolvedOptions().timeZone),
      body: signal.detail ?? null,
      at,
      action: signal.action,
    };
  }
  // The provider's program talking in one of the chat's own voices. Its adapter
  // marked the message, so nothing is guessed from how the words read here.
  if (item.kind === 'message' && item.machine) {
    const { family, audience, kind, label, rank, text, body } = item.machine;
    return { id: item.id, family, audience, kind, label, rank, text, body, at };
  }
  if (item.kind === 'note') {
    const { id, family, audience, noteKind, label, rank, text, body } = item;
    return { id, family, audience, kind: noteKind, label, rank, text, body, at };
  }
  if (item.kind === 'notice') {
    const family = item.family ?? 'background';
    return {
      id: item.id,
      family,
      audience: item.audience ?? ASIDE_FOR[family],
      kind: APP_NOTICE,
      label: 'App notices',
      rank: 'note',
      text: item.text,
      body: null,
      at,
    };
  }
  return null;
}
