/**
 * The restore list: every chat in this project, and any session the
 * owner began in a terminal, grouped by the day it was last touched.
 *
 * A row is an offer, never a wake-up. Nothing here starts an agent until the
 * owner clicks (decision 8) — see docs/agent-workbench.md §6.3.
 *
 * A row says two things and no more: what the conversation is called, with the
 * time beside it, and how it is doing. The folder it ran in rides along as
 * `data-folder` for anything that needs to know, and is not drawn: the chat's
 * own bar names the folder and its branch the moment the row is clicked, and a
 * rail this narrow reads better without a second copy of it (the manager,
 * 2026-08-23).
 *
 * A row is also where a chat is closed, because closing one is tidying and
 * tidying is done over a list rather than one chat at a time (the manager,
 * 2026-08-25). Closing keeps it: the agent goes and the chat is Closed,
 * exactly as it would if the terminal it ran in were closed, so the row reads
 * what every other sleeping row reads and opens again on a click (the manager,
 * 2026-08-26).
 */
'use client';

import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';

import { Archive, ListFilter, Pin, PinOff, RotateCcw, ArrowLeftRight, Bot, ChevronDown, Copy, ExternalLink, Hand, MoreVertical, Pencil, Plus, Power, RefreshCw, Search } from 'lucide-react';

import { ToolButton } from '@/components/shell';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { ButtonGroup } from '@/components/ui/button-group';
import { Dialog, DialogContent, DialogDescription, DialogFooter, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { Input } from '@/components/ui/input';
import { Panel } from '@/components/ui/panel';
import { Spinner } from '@/components/ui/spinner';
import { Tooltip } from '@/components/ui/tooltip';
import { toast } from '@/hooks/use-toast';
import { git, request, storage } from '@/lib/api';
import { copyAndSay } from '@/lib/clipboard';
import { accent, prepareExit, reveal, slideSelection, useListMotion, useMotionChange } from '@/lib/interaction-motion';
import { cn } from '@/lib/utils';
import { useChatListPreferences } from '@/workbench/chat-list-preferences';
import { chatState, withoutActivity, CLIENT_LABEL, type ExternalSession } from '@/workbench/chat-state';
import { ChatStateChip } from '@/workbench/chat-state-chip';
import { CloseChatDialog } from '@/workbench/close-chat-dialog';
import {
  useHeardFromOutside,
  useExternalSessionsStale,
  useServerMismatch,
  useExternalSessionMap,
  useLiveSessions,
  useRunningElsewhere,
  type LiveSession,
} from '@/workbench/live';
import { PointerAnchor, type PointerAt } from '@/workbench/menu-anchor';
import { ForkItems } from '@/workbench/message-menu';
import { ModelIcon } from '@/workbench/model-icon';
import { cancelPreload, IDLE_PRELOADS, preloadNow, preloadSoon, preloadWhenIdle } from '@/workbench/preload-chats';
import { byWhatIsWorking, laterOf, laterSpoke, whenHeSpoke, type Provider, type RestoreRow } from '@/workbench/protocol';
import { ProviderIcon } from '@/workbench/provider-icon';
import { useProvider, useProviders, whyUnavailable } from '@/workbench/providers';
import { formatAtelierReference } from '@/workbench/references';
import { RefreshStatus } from '@/workbench/refresh-status';
import { openElsewhere, sessionOwnership } from '@/workbench/running';
import { sendCommand } from '@/workbench/use-session';
import { useSizeTransition } from '@/workbench/use-size-transition';
import { badgeWord, useWaiting, waitingInChat } from '@/workbench/waiting';
import { clockTime, dayHeading } from '@/workbench/when';
import { WorkflowStageChip, useWorkflowStage } from '@/workbench/workflow-stage-chip';

/**
 * How many rows are drawn before the user asks for more. A 288px rail shows
 * about a dozen at a time, so this is several screens deep — far enough that
 * the growth is never what they are waiting for.
 */
const SCREENFUL = 40;

/**
 * The heading shown above chats open in another program, in place of a date.
 *
 * It used to say "Working now", but the group is defined by an external
 * session having the chat open, not by its activity, so a terminal left at a
 * prompt overnight was listed under a heading that said it was working. Each
 * row shows its own activity; the heading only explains why the rows are at
 * the top (bw-96is.15).
 */
export const OPEN_ELSEWHERE = 'Open in another app';

/**
 * The block a row is drawn under: who has it, or else the day they last spoke in
 * it.
 *
 * One answer, read by the two things that must agree about it — the blocks the
 * list is drawn in, and the freeze that decides where a row sits (holdStill).
 * They disagreed, and a row they spoke in this morning stayed at yesterday's
 * place while its heading turned into today's, so the rail read YESTERDAY over
 * seven rows and TODAY over one below them (bw-hgd2).
 */
export function headingOf(row: RestoreRow, now = new Date()): string {
  return row.runningElsewhere ? OPEN_ELSEWHERE : dayHeading(whenHeSpoke(row), now);
}

/**
 * Rows in the order given, split into the blocks they are drawn under, without
 * reordering them.
 *
 * A chat another program holds sits at the top whatever its date (protocol.ts,
 * byWhatIsWorking), so a day over it would be wrong twice over: it explains a
 * row that is up there for another reason, and it leaves today's heading to be
 * drawn a second time over the idle chats below it (bw-dmxj.11). Those rows get
 * a heading that says why they are first, and the days start under them.
 *
 * One group, not separate working and idle groups. The list order is frozen
 * while the user is looking at it (holdStill), and a heading is never repeated,
 * so a chat whose terminal stopped working would have to move between groups
 * under the user's pointer, or sit under a heading already used above. The
 * current activity of each external session is shown on the row, where it can
 * change without reordering anything.
 *
 * A heading is never repeated: a row joins the group that already has its
 * heading. With the list in its own order that is the group above it anyway;
 * this function guarantees it rather than relying on the caller.
 */
export function groupRows(rows: RestoreRow[], now = new Date()): { heading: string; rows: RestoreRow[] }[] {
  const groups: { heading: string; rows: RestoreRow[] }[] = [];
  for (const row of rows) {
    const heading = headingOf(row, now);
    const already = groups.find((g) => g.heading === heading);
    if (already) already.rows.push(row);
    else groups.push({ heading, rows: [row] });
  }
  return groups;
}

/**
 * The list with worker chats taken out of it: they are listed in their
 * orchestrator's details instead. A worker whose orchestrator is not in the
 * list stays a row of its own, so no chat is ever out of reach.
 */
export function withoutWorkers(rows: RestoreRow[]): RestoreRow[] {
  const present = new Set(rows.map((row) => row.sessionId).filter(Boolean));
  return rows.filter((row) => !(row.parentSessionId && present.has(row.parentSessionId) && row.parentSessionId !== row.sessionId));
}

function rowKey(row: RestoreRow): string {
  return row.sessionId ?? `ext:${row.externalId}`;
}

/**
 * Something of ours is attached to this chat and can be taken away. Anything
 * else has nothing to close, so neither the row's own control nor the menu
 * item offers one. Read in two places now — the row draws the control from it
 * and the menu greys its Close chat item by it — so it is a function rather
 * than a line inside the loop.
 */
export function canClose(row: RestoreRow): boolean {
  return Boolean(row.sessionId) && row.state !== 'dormant' && !row.runningElsewhere;
}

/** A row as the list last drew it: which row, and which block it was in. */
export interface SettledRow {
  key: string;
  heading: string;
}

/** What the list drew, in the form the next render holds it to. */
export function asSettled(rows: RestoreRow[], now = new Date()): SettledRow[] {
  return rows.map((row) => ({ key: rowKey(row), heading: headingOf(row, now) }));
}

/**
 * Keeps the list order stable while the user is looking at it.
 *
 * The list is sorted by most recent activity, which changes every few seconds
 * while agents are working, so a click aimed at the third row could open the
 * second because they swapped. Measured on 2026-08-20 with six agents running:
 * the top six rows reordered within six seconds with no clicks (bw-khe.5).
 *
 * So a row already in the list keeps its position; only its contents (status,
 * last activity, external session) update. A chat not shown before is
 * inserted where the fresh order puts it, just below the row it now follows,
 * so new chats still appear. The order is recomputed the next time the list is
 * opened.
 *
 * A row keeps its position only while its heading is unchanged. A chat last
 * used yesterday and used again today now belongs under today; retaining its old
 * position left it among yesterday's rows under the wrong heading, so the list
 * showed TODAY below YESTERDAY (bw-hgd2). Such a row takes the position the
 * fresh order gives it, like a new row. The same applies to a chat that was
 * opened in a terminal, which belongs in the group at the top.
 *
 * This does not undo the fix: the rows that moved were rows an agent was
 * writing in, and those keep the same heading all day; a heading change comes
 * from the user's own action in the chat they are looking at.
 */
export function holdStill(fresh: RestoreRow[], settled: readonly SettledRow[], now = new Date()): RestoreRow[] {
  if (settled.length === 0) return fresh;
  const rank = new Map(settled.map((row, i) => [row.key, i]));
  const drawnUnder = new Map(settled.map((row) => [row.key, row.heading]));

  // Each newcomer remembers which known row it arrived behind, so its place is
  // the fresh order's answer expressed in rows rather than in positions.
  const stable: RestoreRow[] = [];
  const joining = new Map<string | null, RestoreRow[]>();
  let behind: string | null = null;
  for (const row of fresh) {
    const key = rowKey(row);
    if (rank.has(key) && drawnUnder.get(key) === headingOf(row, now)) {
      stable.push(row);
      behind = key;
      continue;
    }
    const block = joining.get(behind) ?? [];
    block.push(row);
    joining.set(behind, block);
  }

  stable.sort((a, b) => rank.get(rowKey(a))! - rank.get(rowKey(b))!);
  for (const [after, block] of Array.from(joining)) {
    const at = after === null ? 0 : stable.findIndex((r) => rowKey(r) === after) + 1;
    stable.splice(at, 0, ...block);
  }
  return stable;
}

/**
 * The chats the live stream knows in this project that the list does not hold
 * as they now are: one begun since the list was asked for, one whose
 * conversation has been replaced under it (a profile switch), or one with
 * another title. Each is named by what it is — id, provider, conversation and
 * title — so the same change is asked about once.
 *
 * The list never adds or drops a chat on the stream's word. Which chats belong
 * in it is the server's rule alone (store.rs, `list_restore_sessions`): who
 * began it, and whether its folder is this project's. A second copy of that rule
 * here, in a browser that cannot see the disk, is how a new chat stayed off the
 * list until it was spoken in, and how a chat vanished when its profile changed
 * (bw-ljko.1). What this returns is only a reason to ask the server again.
 */
export function unlisted(rows: readonly RestoreRow[], live: readonly LiveSession[], projectId: string): string[] {
  const listed = new Map(rows.filter((r) => r.sessionId).map((r) => [r.sessionId!, r]));
  return live
    .filter((session) => session.projectId === projectId)
    .filter((session) => {
      const row = listed.get(session.id);
      const { provider, externalId, title } = session;
      return !row || row.provider !== provider || row.externalId !== externalId || (title !== null && row.title !== title);
    })
    .map(({ id, provider, externalId, title }) => [id, provider, externalId ?? '', title ?? ''].join(':'));
}

/**
 * A database-only answer laid over the list already drawn. It is the server's
 * answer for every chat the database holds, so its rows replace the drawn ones
 * and join where they are new; a chat only provider discovery finds is not in
 * it, and is kept rather than dropped (bw-0nie).
 */
export function withLocal(drawn: readonly RestoreRow[], local: readonly RestoreRow[]): RestoreRow[] {
  const fresh = new Map(local.filter((r) => r.sessionId).map((r) => [r.sessionId!, r]));
  const kept = drawn.filter((r) => !r.sessionId || !fresh.has(r.sessionId));
  return [...local, ...kept];
}

/**
 * The list as the server gave it, with what the live stream has said since
 * about the chats in it: what each is doing, when it last spoke, who holds it.
 *
 * Only the chats already in the list are touched. A chat the stream knows and
 * the list does not is the server's to place (`unlisted`).
 */
export function withLive(
  rows: RestoreRow[],
  live: LiveSession[],
  /**
   * The conversations open in a live external process, as the stream last said, or
   * `null` while it has not said anything. Null leaves each row's own answer
   * alone: the list arrives from the sidecar already marked, and an empty set
   * would rub those marks out before the stream had spoken.
   */
  running: ReadonlySet<string> | null = null,
  /**
   * What each of those conversations is doing, by the same id, or `null` while
   * the stream has not said. Kept beside the set rather than replacing it: the
   * set is what the message input depends on, and this is what the row draws
   * (bw-96is).
   */
  externalSessions: ReadonlyMap<string, ExternalSession> | null = null,
  /**
   * The stream has spoken about all this before and has stopped, so each row's
   * own answer — fetched when the list was drawn and not since — is older than
   * the one just thrown away. Who is in a chat is kept and what they were doing
   * is dropped, so a mark cannot keep showing a dead connection's last word
   * (live.ts, `useExternalSessionsStale`, bw-96is.22).
   */
  externalSessionsStale = false,
): RestoreRow[] {
  const byId = new Map(live.map((session) => [session.id, session]));
  const merged = rows.map((known) => {
    const session = known.sessionId ? byId.get(known.sessionId) : undefined;
    if (!session) return known;
    return {
      ...known,
      state: session.state,
      model: session.model,
      // The restore row has already asked the provider for its conversation
      // name. Keep that over our live session's temporary generated label.
      title: known.title ?? session.title,
      // And keep the server's name for it, unless the stream has just
      // brought a title for a chat that had none — in which case the
      // stream's own name for it, by the same rule (server, `chat_name`).
      name: known.title ? known.name : session.title ? (session.name ?? session.title) : known.name,
      // Never backwards: the stream carries what our own driver has seen, and
      // the row may already hold a later time from the tool's index — a chat
      // being worked on in a terminal moves that index and not our driver.
      lastActiveAt: laterOf(known.lastActiveAt, session.lastActiveAt),
      // Never backwards here either, and for a second reason: the row may
      // carry a time read out of the chat's own record, which is the only
      // place a message they typed in a terminal is written down.
      lastSpokeAt: laterSpoke(known.lastSpokeAt, session.lastSpokeAt),
      // The mark's own two halves, so the row says what the bar above it says
      // (protocol.ts, RestoreRow.activity; bw-96is.31).
      activity: session.activity,
      activityDetail: session.activityDetail ?? null,
      activityCall: session.activityCall ?? null,
      busySince: session.busySince,
    };
  });

  // The mark last, and over everything: a chat that starts or stops being worked
  // in changes nothing else about its row, and the user is not reloading.
  // Somebody ELSE has it, which is not the same question as a live process
  // being on it: our own driver's child is a live process on our own chat. The
  // chat's own line asks it this way and the row did not, so one chat read
  // "external" on the list and "Ready" in the bar above it (bw-jaoz.2).
  const marked = running
    ? merged.map((r) => {
        if (!r.externalId) return r;
        // Origin is history, not ownership. A chat created here can later be
        // resumed in a terminal after our driver has gone dormant, while an
        // app-owned live session can leave the same provider trace as an
        // outside process. `openElsewhere` combines the current session state
        // with the current provider hold, so it is the one ownership question
        // every row asks regardless of where the chat began.
        const theirs = openElsewhere(r.state, r.externalId, running);
        return {
          ...r,
          runningElsewhere: theirs,
          externalSession: theirs ? (externalSessions ? (externalSessions.get(r.externalId) ?? null) : r.externalSession) : null,
        };
      })
    : externalSessionsStale
      ? merged.map((r) => (r.externalId ? { ...r, externalSession: withoutActivity(r.externalSession) } : r))
      : merged;

  return marked.sort(byWhatIsWorking);
}

interface ChatRowProps {
  row: RestoreRow;
  /** This row is the chat on screen. */
  open: boolean;
  unread: boolean;
  pinned: boolean;
  busy: boolean;
  ending: boolean;
  onEnter: (row: RestoreRow) => void;
  onEnd: (row: RestoreRow) => void;
  onMenu: (row: RestoreRow, at: PointerAt) => void;
  /**
   * What in this chat waits on the user: "Review" for one review, "Needs
   * input" for anything else (`waiting.ts`). Not drawn beside a chip that
   * already says the chat needs input.
   */
  waiting?: string | null;
}

/**
 * Two rows that say the same thing. The list is rebuilt from the live feed on
 * every pass, so a row is a new object each time even when nothing on it moved;
 * comparing what it holds is what lets one chat's change redraw one row.
 */
function sameRow(a: RestoreRow, b: RestoreRow): boolean {
  if (a === b) return true;
  const keys = Object.keys(a) as (keyof RestoreRow)[];
  if (keys.length !== Object.keys(b).length) return false;
  return keys.every((k) => a[k] === b[k]);
}

/**
 * One chat in the list.
 *
 * Its own component and remembered, because the list above it is redrawn
 * whenever any chat says anything: an agent answering in one chat redrew every
 * row of forty, chips, tooltips and all, on every word (bw-4slk).
 */
const ChatRow = memo(function ChatRow({ row, open, unread, pinned, busy, ending, onEnter, onEnd, onMenu, waiting: waits = null }: ChatRowProps) {
  const key = rowKey(row);
  const closable = canClose(row);
  const badge = useProvider(row.provider)?.badge;
  const stage = useWorkflowStage(row.sessionId);
  const ownership = sessionOwnership(row.state, row.externalId, row.runningElsewhere === true);
  const state = chatState({
    state: row.state,
    label: row.activity,
    detail: row.activityDetail || null,
    call: row.activityCall ?? null,
    since: row.busySince ? Date.parse(row.busySince) : null,
    externalSession: row.externalSession ?? (ownership.kind === 'elsewhere' ? {
      id: row.externalId ?? '',
      client: row.origin === 'terminal' ? 'terminal' : 'program',
      doing: 'working',
      since: null,
    } : null),
    // A chat they have never spoken in is not coming back from
    // anywhere. Only a row the stream built for a chat made this
    // second says that outright; a row off the list says nothing
    // about it, and reads as spoken in, which is how every row read
    // before the question was asked.
    spokenIn: row.lastSpokeAt !== null,
  });
  // In the restore list this is activity, not availability. A row
  // with our agent attached (the close control proves it) and no
  // turn in flight is idle. The shared reader calls that standing
  // "Ready" elsewhere; on this row the manager asked for the
  // literal current activity: Idle (bw-zpyl.10).
  const rowState = closable && row.state === 'idle' ? { ...state, word: 'Idle' } : state;
  // Whether the second line has a status to show. Only where the
  // external session reported something we can show: the chip renders
  // nothing for a session that reports neither a state nor a verb, and
  // that clause would otherwise open a line under the name saying
  // nothing anybody can read.
  const waiting = state.waiting ? null : waits;
  const says =
    busy ||
    ending ||
    closable ||
    state.working ||
    state.waiting ||
    (ownership.kind === 'elsewhere' && rowState.word !== '');
  // Answering can clear 'waiting' just before the running status arrives.
  // Keep the line's space through that handoff.
  const hasStatus = Boolean(says || waiting || stage);
  const rowRef = useSizeTransition<HTMLDivElement>('height', hasStatus, { delay: hasStatus ? 0 : 100 });
  return (
    <div
      ref={rowRef}
      data-testid="restore-row"
      data-row-key={key}
      data-unread={unread || undefined}
      // The conversation's own id, which a resume does not change:
      // the row a terminal session is offered on is the row it
      // comes back on.
      data-external-id={row.externalId ?? ''}
      data-origin={row.origin}
      data-provider={row.provider}
      data-state={row.state}
      // Somebody is working in this conversation right now, in a
      // terminal or under another host. Not the same fact as
      // `state`, which is what our own driver knows (protocol.ts).
      data-running={row.runningElsewhere ? 'yes' : 'no'}
      // Where it ran, the same way: the chat's own bar draws this
      // and its branch, so drawing it here too spent a line of a
      // two-line row saying what the next screen says anyway.
      data-folder={row.folder ?? ''}
      // The whole row opens the chat, not only its name. A thumb that
      // landed on the second line, the icon or the padding between rows
      // used to open nothing, and the user could not tell a miss from a
      // slow open (bw-ljko.2). The name stays the button, so the row is
      // still reached and opened from the keyboard; its click arrives here.
      // The row's own controls stop their clicks before they reach it.
      onClick={() => {
        if (!busy) onEnter(row);
      }}
      onPointerEnter={() => preloadSoon(row.sessionId)}
      onPointerLeave={cancelPreload}
      onPointerDown={() => preloadNow(row.sessionId)}
      onFocus={() => preloadSoon(row.sessionId)}
      onContextMenu={(event) => {
        event.preventDefault();
        onMenu(row, { left: event.clientX, top: event.clientY });
      }}
      // Two lines, never three: the name, then what it is doing.
      // Everything else — the time, whoever else is in there — rides
      // on one of those two lines, because a rail this narrow turns
      // a third row into a wall of half-sentences.
      className={cn(
        'group/row relative cursor-pointer px-3 py-2 text-sm',
        open && 'bg-accent',
      )}
    >
      {/* Centred, not sat on the name's baseline. The clock is
          three points smaller and in another typeface, and a shared
          baseline dropped it visibly below the middle of the name
          beside it — the two boxes are the same height, so centring
          them is what puts the clock on the name's own line. */}
      <div data-testid="row-line-name" className="flex items-center gap-2">
        {badge === 'model'
          ? <ModelIcon provider={row.provider} model={row.model} className="text-muted-foreground" />
          : <ProviderIcon provider={row.provider} className="text-muted-foreground" />}
        <Button
          type="button"
          variant="foreground"
          size="inherit"
          // Laid out as a row, not written into a sentence, so it
          // takes the thumb floor back as a reach band (bw-e3dw.18).
          data-reach="row"
          data-testid="row-name"
          onKeyDown={(event) => {
            if (event.key === 'ContextMenu' || (event.shiftKey && event.key === 'F10')) {
              event.preventDefault();
              const { left, bottom } = event.currentTarget.getBoundingClientRect();
              onMenu(row, { left, top: bottom });
            }
          }}
          // `truncate` on the WORDS, not on the button: it sets
          // overflow:hidden, and a reach band is a ::before of the
          // button's, so on the button it was clipped to the 20px
          // line and the row stayed 20px to a thumb (bw-e3dw.18).
          className="min-w-0 flex-1 justify-start p-0 text-left text-foreground"
          disabled={busy}
        >
          {pinned && <Pin data-pin aria-label="Pinned" className="mr-1 size-3 shrink-0 text-muted-foreground" />}
          {unread && <span aria-label="Unread" className="mr-1.5 size-1.5 shrink-0 rounded-full bg-info" />}
          <span data-chat-title className="truncate">{row.name}</span>
        </Button>
        {/* Said once, here, and nowhere else on the row. There
            used to be a badge under this as well, spelling out
            "external" beside the chip — two marks for one fact on a
            two-line row, and the mark beside the name is the one
            the user meets first (the manager, 2026-09-03). What
            the badge alone carried, the external client, moved into this
            tooltip rather than being dropped: a terminal somebody
            types in and a program driving the SDK are not the same
            thing to a user deciding whether to take over the chat. */}
        {state.external && (
          <Tooltip label={`${CLIENT_LABEL[state.external.client]}.`}>
            <span
              data-testid="external-origin"
              data-client={state.external.client}
              aria-label={`${CLIENT_LABEL[state.external.client]}.`}
              className="flex size-3.5 shrink-0 items-center text-muted-foreground"
            >
              <ExternalLink aria-hidden="true" className="size-3.5" />
            </span>
          </Tooltip>
        )}
        {/*
          The control is drawn OVER the clock, not beside it. Beside
          it, an invisible button still took up its own width and
          its gap on all forty rows, so every name in the list was
          truncated to keep room for it (the manager, 2026-08-26).
          Over it, the name has the whole line, and nothing moves
          when the pointer arrives: this box is the clock's width
          either way. The clock is what it covers because the clock
          is the one thing on that end worth less than the control
          while the user is on the row.

          Kept off the rail until then: a 288px list is already two
          lines of small type per chat, and a button on every row is
          forty things to read past to find the name — the same
          reason the pill is not drawn on a sleeping row. Focus
          brings it back for a reader who never hovers anything.

          Only where there is an agent to take away. A sleeping chat
          has none, and a chat another program is driving has none
          of ours: closing that one from here would call it closed
          while a terminal went on typing into it (registry.ts,
          runningElsewhere).

          Both of these belong to the pointer, so a phone is shown
          neither. The control needs a hover to appear and a thumb
          has none; the menu button beside it already carries Close
          chat (bw-rpgh.1). Without the control this end of the
          name's line was a clock every long title was being cut
          short for, so on a phone the clock moves down to the
          second line (bw-8kk4.1).
        */}
        <span className="relative hidden shrink-0 items-center md:flex">
          <span
            className={cn(
              'font-mono text-[11px] text-muted-foreground',
              closable &&
                'transition-opacity group-focus-within/row:opacity-0 group-hover/row:opacity-0',
            )}
          >
            {/*
              When something last happened in the chat, not when they
              last spoke in it. The two clocks answer two questions
              and the row asks both at once: the list is ordered by
              the last message THEY sent, so a chat they are waiting on
              holds its place while its agent works — and the time
              printed on the row says how long ago that work was, so
              a chat whose agent has been writing for ten minutes
              reads as ten minutes old rather than as an hour
              (bw-t26l.22).
            */}
            {clockTime(row.lastActiveAt)}
          </span>
          {closable && (
            <Tooltip label="Close chat">
              <Button
                type="button"
                variant="ghost"
                mode="icon"
                size="xs"
                data-testid="row-close"
                aria-label={`Close ${row.name}`}
                disabled={ending}
                className="absolute -right-1.5 opacity-0 transition-opacity focus-visible:opacity-100 group-hover/row:opacity-100"
                onClick={(e) => {
                  e.stopPropagation();
                  onEnd(row);
                }}
              >
                <Power className="size-3.5" aria-hidden="true" />
              </Button>
            </Tooltip>
          )}
        </span>
        {/*
          The same menu the desktop reaches by right-clicking, on a
          button, because a phone has no right click and the close
          control above only appears under a pointer that hovers
          (bw-rpgh.1). Drawn on every row rather than on hover: a
          thumb has nothing to hover with, so a control it cannot
          summon is a control it does not have.

          Phone only. On a desktop the rail is already crowded by
          forty of these, and the right click is there.
        */}
        <Button
          type="button"
          variant="ghost"
          mode="icon"
          size="xs"
          data-testid="row-menu"
          aria-label={`Actions for ${row.name}`}
          // Painted the height of the line it stands on, and given
          // an invisible 44px band instead of a 44px box
          // (globals.css, `data-reach='band'`). Floored the usual
          // way, this one button made the name's line 44px tall on
          // a phone: the name floated in the middle of it with
          // twelve pixels of air above and eight below the time,
          // and the same twelve opened a seam between the row's
          // two lines — 'a weird rough look' (bw-2fhj). Nothing
          // else on the row is pressable within twelve pixels of
          // it and the band ends exactly on the row's padding, so
          // it takes no press meant for the name beside it.
          data-reach="band"
          className="size-5 shrink-0 md:hidden"
          onClick={(event) => {
            event.stopPropagation();
            // Anchored under the button rather than at the finger:
            // a tap reports a point somewhere inside the button,
            // and a menu hung off that lands under the thumb that
            // opened it.
            const box = event.currentTarget.getBoundingClientRect();
            onMenu(row, { left: box.left, top: box.bottom });
          }}
        >
          <MoreVertical className="size-4" aria-hidden="true" />
        </Button>
      </div>
      {/*
        What it is doing is the second line, and the whole of it. It
        used to be the third, under a chip naming the folder — which
        the chat's own bar names again the moment the row is clicked,
        so the rail was spending a line of three on a fact the next
        screen carries anyway (the manager, 2026-08-23).

        Whoever else is in there is said beside the name and not
        again here: the badge that used to ride at the far end of
        this line said "external" a second time on a row that had
        already said it (the manager, 2026-09-03).

        The same reading the chat's own line draws, in the same words
        (chat-state.ts). A row that is closed says nothing at all,
        because most of the list is closed and a pill on every one of
        them is a pill on none (bw-96is).

        On a phone the line is drawn even then, because the clock
        rides on it there and a sleeping row still has a time. On a
        desktop the clock is up on the name's line, so a line with no
        chip would be an empty one and stays away (bw-8kk4.1).
      */}
      <div
        data-testid="row-line-status"
        className={cn(
          'mt-1 flex min-w-0 items-start gap-1',
          !hasStatus && 'md:hidden',
        )}
      >
        {/*
          The chips wrap rather than draw over each other when the rail is
          narrow (a phone), and stop at two lines: two chip heights and the
          gap between them. The clock stays outside, so a wrap can never
          push it onto a line that is cut off. A sleeping row has no chips,
          so it draws no group and its line is the clock alone.
        */}
        {(busy || ending || says || stage || waiting) && (
          <div className="flex max-h-11 min-w-0 flex-1 flex-wrap items-center gap-1 overflow-hidden">
            {busy || ending ? (
              <Badge
                variant="warning"
                appearance="light"
                size="sm"
                shape="circle"
                data-testid="row-pill"
                data-pill={busy ? 'opening' : 'ending'}
                className="h-5 shrink-0"
              >
                {busy ? 'opening' : 'ending'}
              </Badge>
            ) : (
              // The chip refuses to shrink everywhere else, which is
              // right where it stands beside body text. Here it has
              // the line to itself and what it is on cuts short only
              // when the rail is genuinely too narrow for it
              // (bw-jaoz.14.14).
              //
              // The word without its clause is not a rich status:
              // "Helping", "Retrying" or "Compacting" only becomes
              // actionable when the subagent, reset time, or current
              // work remains visible. ChatStateChip middle-ellipsizes
              // that clause rather than dropping it.
              says && <ChatStateChip state={rowState} testId="row-pill" className="h-5 min-w-0 max-w-full shrink" />
            )}
            {/*
              A review, merge request, proposal or plan change in this chat, drawn the way a permission question is: the agent is as
              stopped, and the user as needed, whatever the chat's own state
              says. A sleeping chat's chip draws nothing, so this can be alone.
            */}
            {/* The stage this chat's workflow run is on. */}
            {stage && <WorkflowStageChip stage={stage} testId="row-workflow-stage" className="h-5 max-w-full shrink" />}
            {waiting && (
              <Badge
                variant="warning"
                appearance="light"
                size="sm"
                shape="circle"
                data-testid="row-waiting"
                className="h-5 min-w-0 max-w-full shrink gap-1.5"
              >
                <Hand className="size-3 shrink-0 animate-pulse" aria-hidden="true" />
                <span className="min-w-0 truncate">{waiting}</span>
              </Badge>
            )}
          </div>
        )}
        {/*
          The clock, on a phone only — the name's line hands it down
          here so a long title keeps that end of the line
          (bw-8kk4.1). Last and unshrinkable, level with the first
          line of chips: a status long enough to fill the line
          middle-ellipsizes, and the time it would otherwise have
          shoved off the screen stays where the eye looks for it.
        */}
        <span data-testid="row-clock" className="ml-auto flex h-5 shrink-0 items-center font-mono text-[11px] text-muted-foreground md:hidden">
          {clockTime(row.lastActiveAt)}
        </span>
      </div>
    </div>
  );
}, (a, b) =>
  a.open === b.open
  && a.unread === b.unread
  && a.pinned === b.pinned
  && a.busy === b.busy
  && a.ending === b.ending
  && a.onEnter === b.onEnter
  && a.onEnd === b.onEnd
  && a.onMenu === b.onMenu
  && a.waiting === b.waiting
  && sameRow(a.row, b.row));

interface ChatSidebarProps {
  projectId: string;
  projectPath: string;
  openSessionId: string | null;
  onOpen: (sessionId: string) => void;
  /** Also the chats an agent started for another chat, and the empty ones. */
  everything?: boolean;
  /**
   * Search, the "everything" switch and New Chat used to live on the bar
   * above the transcript; they belong to this list, not to it, so their
   * triggers are handed in from the tab that owns the state (bw-81wt.5).
   * Each is optional so a caller that only wants the list — a test among
   * them — is not made to wire up things it never shows.
   */
  onSearch?: () => void;
  onToggleEverything?: () => void;
  onNewChat?: (provider?: Provider) => void;
  /** Move a chat of ours to another provider; the tab owns that dialog. */
  onSwitchProvider?: (chat: { sessionId: string; provider: Provider }) => void;
  /** Fork a whole chat of ours; `choose` asks for the provider first. */
  onFork?: (chat: { sessionId: string; provider: Provider }, choose: boolean) => void;
  startingNewChat?: boolean;
}

/** The last list drawn for each project, and whether provider discovery had answered it. */
const recentLists = new Map<string, { rows: RestoreRow[]; full: boolean }>();
const MAX_RECENT_LISTS = 10;

export const ChatSidebar = memo(function ChatSidebar(props: ChatSidebarProps) {
  const query = new URLSearchParams({ project: props.projectId, path: props.projectPath });
  if (props.everything) query.set('all', '1');
  const listKey = query.toString();
  return <ProjectChats key={listKey} {...props} listKey={listKey} />;
});

const ProjectChats = memo(function ProjectChats({
  listKey,
  projectId,
  projectPath,
  openSessionId,
  onOpen,
  everything = false,
  onSearch,
  onToggleEverything,
  onNewChat,
  onSwitchProvider,
  onFork,
  startingNewChat = false,
}: ChatSidebarProps & { listKey: string }) {
  const list = useRef<HTMLDivElement>(null);
  const [onlyUnread, setOnlyUnread] = useState(false);
  const [archiving, setArchiving] = useState<RestoreRow | null>(null);
  const [archived, setArchived] = useState<string | null>(null);
  const [savingArchive, setSavingArchive] = useState(false);
  const { pins, togglePin, unread } = useChatListPreferences(projectId, openSessionId);
  const findRow = (id: string | null) => id
    ? Array.from(list.current?.querySelectorAll<HTMLElement>('[data-row-key]') ?? [])
      .find(node => node.dataset.rowKey === id) ?? null
    : null;
  useMotionChange(projectId, openSessionId, (previous) => {
    slideSelection(list.current, findRow(previous), findRow(openSessionId), 'switch-chat');
  });
  const moveRows = useListMotion(list, 'data-row-key');
  const pinning = useRef<string | null>(null);
  useLayoutEffect(() => {
    if (pinning.current) {
      accent(findRow(pinning.current)?.querySelector('[data-pin]'), 'pin-chat');
      pinning.current = null;
    }
  }, [pins]);
  const providers = useProviders();
  const anyProviderAvailable = providers.some((provider) => provider.available);
  const [fetched, setFetched] = useState<RestoreRow[]>(() => recentLists.get(listKey)?.rows ?? []);
  const [pending, setPending] = useState(true);
  const [unavailable, setUnavailable] = useState(false);
  useEffect(() => {
    if (pending || unavailable) return;
    recentLists.delete(listKey);
    recentLists.set(listKey, { rows: fetched, full: fullFor.current === listKey });
    if (recentLists.size > MAX_RECENT_LISTS) recentLists.delete(recentLists.keys().next().value!);
  }, [fetched, listKey, pending, unavailable]);
  const live = useLiveSessions();
  const running = useRunningElsewhere();
  const externalSessions = useExternalSessionMap();
  const externalSessionsStale = useExternalSessionsStale();
  const outOfStep = useServerMismatch();
  const waiting = useWaiting();
  // The order as it was last drawn. Read while rendering and written after, so
  // what they are pointing at is what decides where the rows go (holdStill).
  const settled = useRef<SettledRow[]>([]);
  const [checkouts, setCheckouts] = useState<readonly string[]>([]);
  const rows = useMemo(
    () => holdStill(withLive(fetched, live, running, externalSessions, externalSessionsStale), settled.current),
    [fetched, live, running, externalSessions, externalSessionsStale],
  );
  useEffect(() => {
    settled.current = asSettled(rows);
  }, [rows]);
  const [busy, setBusy] = useState<string | null>(null);
  const [ending, setEnding] = useState<string | null>(null);
  const [closing, setClosing] = useState<RestoreRow | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const [menu, setMenu] = useState<{ row: RestoreRow; at: PointerAt } | null>(null);
  const [renaming, setRenaming] = useState<RestoreRow | null>(null);
  const [title, setTitle] = useState('');
  const loadGeneration = useRef(0);
  // Which list the last full answer was for. The local answer is only a
  // stand-in until that answer exists; once it does, a later local answer is
  // laid over it rather than replacing it (withLocal, bw-0nie). A list kept
  // from an earlier visit counts, so its discovered chats stay on screen.
  const fullFor = useRef<string | null>(recentLists.get(listKey)?.full ? listKey : null);
  // Which list has had any answer, and which live chats that answer already
  // spoke for: a chat the server knew of and left out is not asked about again
  // (unlisted, bw-ljko.1).
  const answeredFor = useRef<string | null>(null);
  const asked = useRef(new Set<string>());
  const liveNow = useRef(live);
  liveNow.current = live;
  /** The database's answer alone, by the server's one rule for the list. */
  const askLocal = useCallback(
    (generation: number) => {
      const local = new URLSearchParams(listKey);
      local.set('local', '1');
      local.set('metadata', '0');
      const spokenFor = unlisted([], liveNow.current, projectId);
      return request(`/api/workbench/restore?${local}`)
        .then(async (res) => {
          if (!res.ok) return;
          const rows = (await res.json()) as RestoreRow[];
          if (generation !== loadGeneration.current) return;
          for (const key of spokenFor) asked.current.add(key);
          answeredFor.current = listKey;
          setPending(false);
          setUnavailable(false);
          setFetched((drawn) => (fullFor.current === listKey ? withLocal(drawn, rows) : rows));
        })
        .catch(() => undefined);
    },
    [listKey, projectId],
  );

  const load = useCallback(async () => {
    const generation = ++loadGeneration.current;
    asked.current = new Set();
    const spokenFor = unlisted([], liveNow.current, projectId);
    // Rows already in the durable store do not wait behind provider process
    // startup or a scan of every external record. Provider discovery still
    // runs on the same load and replaces this local list when it completes.
    const local = askLocal(generation);
    try {
      const res = await request(`/api/workbench/restore?${listKey}`);
      if (res.ok && generation === loadGeneration.current) {
        const rows = (await res.json()) as RestoreRow[];
        if (generation !== loadGeneration.current) return;
        for (const key of spokenFor) asked.current.add(key);
        answeredFor.current = listKey;
        fullFor.current = listKey;
        setPending(false);
        setUnavailable(false);
        setFetched(rows);
      }
    } catch {
      // The local response may still succeed.
    } finally {
      await local;
      if (generation === loadGeneration.current && answeredFor.current !== listKey) {
        setPending(false);
        setUnavailable(true);
      }
    }
  }, [listKey, projectId, askLocal]);

  /**
   * A chat the stream knows in this project and the list does not hold as it
   * now is — begun a moment ago, here or anywhere, switched to another
   * provider, or given another title — is the server's to place, so the database's answer is asked for
   * again. Asked once per change: a chat the server leaves out stays out, and
   * the list is not asked for it again.
   */
  useEffect(() => {
    if (answeredFor.current !== listKey) return;
    const waiting = unlisted(fetched, live, projectId).filter((key) => !asked.current.has(key));
    if (waiting.length === 0) return;
    for (const key of waiting) asked.current.add(key);
    void askLocal(loadGeneration.current);
  }, [fetched, live, projectId, listKey, askLocal]);

  useEffect(() => {
    void load();
    const generation = loadGeneration;
    return () => { generation.current++; };
  }, [load]);

  /**
   * A chat begun somewhere that is not this app — in Zed, in a terminal — joins
   * the list on its own, within seconds, with nothing clicked.
   *
   * The sidecar watches the tools' own session folders and says one bare word
   * when they move (live.ts, `useHeardFromOutside`). The word carries no rows on
   * purpose, so the only answer to it is the fetch above: ask for the list
   * again, exactly as the tab does when it opens. Before this the chat was
   * invisible until the user clicked a row, which asked again as a side effect
   * and made every chat appear at once (bw-uivp).
   *
   * The count is remembered rather than merely watched because React runs every
   * effect once when it is first set up, and doing that here would fetch the
   * list a second time on open for a word nobody said. This fetches when the
   * count has actually moved and at no other time: switching project re-makes
   * `load`, which runs this again and finds the count where it left it.
   *
   * It is this project's own count. The machine runs agents in many projects at
   * once, and the word used to be about all of them: four rebuilds of this list
   * in twelve idle seconds, for work nothing on this screen was showing
   * (bw-uivp.4).
   */
  useEffect(() => {
    // Where git keeps this project's worktrees, which may be nowhere under its
    // folder: a chat begun in one of those is this list's too (bw-ggbj.1).
    const stop = new AbortController();
    Promise.resolve()
      .then(() => git.trees(projectPath, stop.signal))
      .then((answer) => setCheckouts(answer.trees.map((tree) => tree.path)))
      .catch(() => undefined);
    return () => stop.abort();
  }, [projectPath]);
  const heardOutside = useHeardFromOutside(projectPath, checkouts);
  const heardAt = useRef(heardOutside);

  useEffect(() => {
    if (heardAt.current === heardOutside) return;
    heardAt.current = heardOutside;
    void load();
  }, [heardOutside, load]);

  /**
   * One click is the whole way in, and it is a READ: the conversation is drawn,
   * and no agent is started. A chat begun in a terminal is given an id and its
   * past is read in on the way; what wakes an agent is the first message sent to
   * it, and nothing else (docs/designs/app-shell.md §1.9, the manager's rule of
   * 2026-08-17).
   */
  const enter = useCallback(
    (row: RestoreRow) => {
      // A chat this app already knows is opened by its id alone: no round trip,
      // so the transcript starts drawing on the click. The chat feed owns the
      // read-side reconciliation too, which makes a copied URL and this click
      // identical and prevents two concurrent imports of the same record.
      if (row.sessionId) {
        onOpen(row.sessionId);
        return;
      }
      const key = rowKey(row);
      setBusy(key);
      setFailed(null);
      void (async () => {
        try {
          const s = await sendCommand<{ id: string }>({
            type: 'session.open',
            sessionId: row.sessionId ?? undefined,
            externalId: row.externalId ?? undefined,
            provider: row.provider,
            projectId,
            projectPath,
            title: row.title,
            cwd: row.cwdHint,
            lastActiveAt: row.lastActiveAt,
            lastSpokeAt: row.lastSpokeAt,
          });
          // The list is asked again, so the row now carries the id it was just
          // given: without that it keeps reporting it has no chat, is never
          // highlighted as the open one, and invites a second click (bw-m8o.12).
          onOpen(s.id);
          void load();
        } catch (e) {
          // An open that fails silently leaves a row that looks merely slow.
          setFailed(e instanceof Error ? e.message : String(e));
        } finally {
          setBusy(null);
        }
      })();
    },
    [projectId, projectPath, load, onOpen],
  );

  /**
   * Asks to end a chat. The window that opens lists what the chat still has
   * running, processes and Docker containers, and stops what is ticked along
   * with the agent: closing alone reaches only the agent's own process group,
   * and everything else was left running with nobody to stop it (bw-fbtyy.1).
   *
   * Nothing is deleted and nothing is hidden: the row stays where it is, still
   * carrying every word said in it, and a click opens it again.
   *
   * Only ever a chat this app has a row for. The list also carries chats begun
   * in a terminal that we have never opened, and those have no id of ours and
   * no state of ours to end; the control is not drawn on them.
   */
  const end = useCallback((row: RestoreRow) => {
    if (!row.sessionId) return;
    setFailed(null);
    setClosing(row);
  }, []);

  const closed = useCallback(
    (failures: string[]) => {
      const row = closing;
      setClosing(null);
      if (failures.length) setFailed(`Some items did not stop: ${failures.join('; ')}`);
      if (!row) return;
      setEnding(rowKey(row));
      void (async () => {
        try {
          // Asked again for the same reason opening asks: the row's own state
          // is what the list was handed, and nothing else would move it off
          // whatever it said before the click.
          await load();
        } catch (e) {
          setFailed(e instanceof Error ? e.message : String(e));
        } finally {
          setEnding(null);
        }
      })();
    },
    [closing, load],
  );

  const askRename = useCallback((row: RestoreRow) => {
    setTitle(row.title ?? '');
    setRenaming(row);
  }, []);

  const rename = useCallback(async () => {
    const sessionId = renaming?.sessionId;
    const called = title.trim();
    if (!sessionId || !called) return;
    setFailed(null);
    try {
      await sendCommand({ type: 'session.rename', sessionId, title: called });
      // The name too, and not only the title: a name is what the row draws,
      // and a chat the user has just named should say so before the next
      // fetch rather than after it (protocol.ts, RestoreRow.name).
      setFetched((known) =>
        known.map((row) => (row.sessionId === sessionId ? { ...row, title: called, name: called } : row)),
      );
      setRenaming(null);
      reveal(findRow(sessionId)?.querySelector('[data-chat-title]'), 'rename-chat', 0, 7);
    } catch (e) {
      setFailed(e instanceof Error ? e.message : String(e));
    }
  }, [renaming, title]);

  const openMenu = useCallback((row: RestoreRow, at: PointerAt) => setMenu({ row, at }), []);

  const reload = useCallback(async (sessionId: string) => {
    setFailed(null);
    try {
      const result = await sendCommand<{ pending: boolean }>({ type: 'session.reload', sessionId });
      toast({ title: result.pending ? 'Reload queued' : 'Agent reloaded' });
    } catch (error) {
      setFailed(error instanceof Error ? error.message : String(error));
    }
  }, []);

  // An Atelier chat is copied as the reference the composer understands,
  // `@chat:<id>`, so pasting it into the chatbox names that chat. A chat the
  // provider holds but Atelier has not imported has no such reference yet, so
  // its bare provider ID is copied instead.
  const copyId = useCallback((row: RestoreRow) => {
    const id = row.sessionId ? formatAtelierReference('chat', row.sessionId) : row.externalId;
    if (!id) return;
    copyAndSay(id, 'Chat ID copied');
  }, []);

  // A screenful, then more as it is pulled: a project with hundreds of chats
  // would otherwise draw every one of them before the first is on screen
  // (docs/designs/app-shell.md §1.6, §3).
  const restoreRow = useRef<string | null>(null);
  useLayoutEffect(() => {
    const node = findRow(restoreRow.current);
    if (node) {
      restoreRow.current = null;
      reveal(node, 'restore-chat', 40, -14);
    }
  }, [rows, onlyUnread]);
  const archive = async (id: string, undo: boolean) => {
    if (savingArchive) return;
    setSavingArchive(true);
    setFailed(null);
    try {
      if (undo) {
        await storage.restore(id);
        restoreRow.current = id;
        setArchived(null);
        setOnlyUnread(false);
      } else {
        const done = await storage.clearChats([id], 'archive');
        if (done.failed || !done.done) throw new Error(done.error ?? 'Couldn’t archive chat.');
        const remove = prepareExit(findRow(id), 'archive-chat', [
          { opacity: 1 }, { opacity: 0, translate: '22% -25px', scale: '.55' },
        ]);
        setFetched(previous => previous.filter(row => row.sessionId !== id));
        setArchived(id);
        remove?.();
      }
      await load();
    } catch (error) {
      setFailed(error instanceof Error ? error.message : String(error));
    } finally {
      setArchiving(null);
      setSavingArchive(false);
    }
  };
  const [shown, setShown] = useState(SCREENFUL);
  const foot = useRef<HTMLDivElement | null>(null);

  useEffect(() => setShown(SCREENFUL), [projectId]);

  useEffect(() => {
    const mark = foot.current;
    if (!mark || shown >= rows.length) return;
    const watch = new IntersectionObserver((entries) => {
      if (entries.some((e) => e.isIntersecting)) setShown((n) => n + SCREENFUL);
    });
    watch.observe(mark);
    return () => watch.disconnect();
  }, [shown, rows.length]);

  // What does not change with the list, memoized while the list does:
  // a chat starting or finishing its turn changes one row, not these (bw-j29w).
  const header = useMemo(() => (
    <>
      {(onSearch || onToggleEverything || onNewChat) && (
        <div data-testid="chat-sidebar-header" className="flex shrink-0 items-center gap-1 border-b border-border/60 p-2">
          {onSearch && <ToolButton icon={<Search />} label="Search chats" data-testid="open-search" onClick={onSearch} />}
          <ToolButton
            icon={<ListFilter />}
            label={onlyUnread ? 'Show all chats' : 'Filter unread chats'}
            data-testid="filter-unread"
            aria-pressed={onlyUnread}
            emphasis={onlyUnread ? 'loud' : 'quiet'}
            onClick={() => {
              moveRows(onlyUnread ? 'reorder-chats' : 'filter-unread');
              setOnlyUnread(value => !value);
              setShown(SCREENFUL);
              reveal(list.current, 'filter-chats', 0, -8);
            }}
          />
          {onToggleEverything && (
            <ToolButton
              icon={<Bot />}
              label={everything ? "Hide the agents' own chats" : "Show the agents' own chats"}
              emphasis={everything ? 'loud' : 'quiet'}
              data-testid="toggle-everything"
              data-showing-everything={everything}
              onClick={onToggleEverything}
            />
          )}
          {onNewChat && (
            <ButtonGroup seam="line" className="ml-auto min-w-0">
              <Button
                size="sm"
                variant="primary"
                radius="md"
                className="min-w-0"
                data-testid="new-chat-tool"
                aria-label="New Chat"
                disabled={startingNewChat || !anyProviderAvailable}
                onClick={() => onNewChat()}
              >
                {startingNewChat ? <Spinner size="inherit" /> : <Plus data-testid="new-chat-plus" aria-hidden="true" />}
                <span className="truncate">{startingNewChat ? 'Starting…' : 'New Chat'}</span>
              </Button>
              <DropdownMenu>
                <DropdownMenuTrigger asChild>
                  <Button
                    size="sm"
                    variant="primary"
                    radius="md"
                    className="px-2"
                    aria-label="New chat options"
                    data-testid="new-chat-menu"
                    disabled={startingNewChat || !anyProviderAvailable}
                  >
                    <ChevronDown aria-hidden="true" />
                  </Button>
                </DropdownMenuTrigger>
                <DropdownMenuContent align="end" className="w-56">
                  <DropdownMenuLabel>New chat with</DropdownMenuLabel>
                  {providers.map((option) => (
                    <Tooltip
                      key={option.provider}
                      side="left"
                      label={option.available ? undefined : whyUnavailable(option)}
                    >
                      <DropdownMenuItem
                        disabled={!option.available}
                        onSelect={() => onNewChat(option.provider)}
                      >
                        <ProviderIcon provider={option.provider} /> New {option.name} chat
                      </DropdownMenuItem>
                    </Tooltip>
                  ))}
                </DropdownMenuContent>
              </DropdownMenu>
            </ButtonGroup>
          )}
        </div>
      )}
    </>
  ), [moveRows, onlyUnread, anyProviderAvailable, everything, onNewChat, onSearch, onToggleEverything, providers, startingNewChat]);

  const pinned = menu && pins.includes(rowKey(menu.row));
  const rowMenu = useMemo(() => (
    <>
      <DropdownMenu open={menu !== null} onOpenChange={(open) => { if (!open) setMenu(null); }}>
        <PointerAnchor at={menu?.at ?? null} />
        {/* Kept off the edge: a menu hung at the button's left edge on a
            390px screen ran two points past the side of it (bw-rpgh.1). */}
        <DropdownMenuContent
          data-testid="chat-context-menu"
          className="w-60"
          align="start"
          collisionPadding={8}
        >
          <DropdownMenuItem
            data-testid="chat-menu-pin"
            onSelect={() => {
              if (!menu) return;
              moveRows('reorder-chats');
              pinning.current = rowKey(menu.row);
              togglePin(rowKey(menu.row));
            }}
          >
            {pinned ? <PinOff /> : <Pin />} {pinned ? 'Unpin chat' : 'Pin chat'}
          </DropdownMenuItem>
          <DropdownMenuItem
            data-testid="chat-menu-rename"
            disabled={!menu?.row.sessionId}
            onSelect={() => { if (menu) askRename(menu.row); }}
          >
            <Pencil aria-hidden="true" /> Rename…
          </DropdownMenuItem>
          <DropdownMenuItem
            data-testid="chat-menu-copy-id"
            disabled={!menu || !(menu.row.sessionId ?? menu.row.externalId)}
            onSelect={() => { if (menu) copyId(menu.row); }}
          >
            <Copy aria-hidden="true" /> Copy ID
          </DropdownMenuItem>
          <DropdownMenuItem
            disabled={!menu || !canClose(menu.row)}
            onSelect={() => { if (menu?.row.sessionId) void reload(menu.row.sessionId); }}
          >
            <RefreshCw aria-hidden="true" /> Reload agent
          </DropdownMenuItem>
          {onSwitchProvider && (
            <DropdownMenuItem
              data-testid="chat-menu-switch-provider"
              disabled={!menu?.row.sessionId}
              onSelect={() => {
                const sessionId = menu?.row.sessionId;
                if (menu && sessionId) onSwitchProvider({ sessionId, provider: menu.row.provider });
              }}
            >
              <ArrowLeftRight aria-hidden="true" /> Switch provider…
            </DropdownMenuItem>
          )}
          {onFork && (
            <>
              <DropdownMenuSeparator />
              <ForkItems
                disabled={!menu?.row.sessionId}
                onFork={(choose) => {
                  const sessionId = menu?.row.sessionId;
                  if (menu && sessionId) onFork({ sessionId, provider: menu.row.provider }, choose);
                }}
              />
            </>
          )}
          {/*
            Last and behind a rule, because it is the one item here that takes
            something away. Greyed rather than hidden on a row with nothing of
            ours attached, so the menu reads the same on every row.
          */}
          <DropdownMenuSeparator />
          {menu?.row.sessionId && menu.row.state === 'dormant' && !menu.row.runningElsewhere && menu.row.sessionId !== openSessionId && (
            <DropdownMenuItem data-testid="chat-menu-archive" disabled={savingArchive} onSelect={() => setArchiving(menu.row)}>
              <Archive /> Archive chat…
            </DropdownMenuItem>
          )}
          <DropdownMenuItem
            data-testid="chat-menu-close"
            disabled={!menu || !canClose(menu.row)}
            onSelect={() => { if (menu) end(menu.row); }}
          >
            <Power aria-hidden="true" /> Close chat
          </DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>
    </>
  ), [moveRows, askRename, copyId, end, menu, onFork, onSwitchProvider, reload, pinned, togglePin, savingArchive, openSessionId]);

  const closeDialog = useMemo(() => (
    <CloseChatDialog
      chat={closing?.sessionId ? { sessionId: closing.sessionId, name: closing.name } : null}
      onCancel={() => setClosing(null)}
      onBusy={(busy) => setEnding(busy && closing ? rowKey(closing) : null)}
      onClosed={closed}
    />
  ), [closing, closed]);

  const renameDialog = useMemo(() => (
    <>
      <Dialog open={renaming !== null} onOpenChange={(open) => { if (!open) setRenaming(null); }}>
        <DialogContent className="sm:max-w-md" data-testid="chat-rename-dialog">
          <DialogHeader>
            <DialogTitle>Rename chat</DialogTitle>
            <DialogDescription>Enter a new name.</DialogDescription>
          </DialogHeader>
          <form onSubmit={(event) => { event.preventDefault(); void rename(); }}>
            <Input
              autoFocus
              value={title}
              maxLength={200}
              aria-label="Chat name"
              onChange={(event) => setTitle(event.target.value)}
            />
            <DialogFooter className="mt-4">
              <Button type="button" variant="outline" onClick={() => setRenaming(null)}>Cancel</Button>
              <Button type="submit" disabled={!title.trim()}>Rename</Button>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>
    </>
  ), [rename, renaming, title]);

  // Worker chats are listed in their orchestrator's details, like subagents,
  // not here (docs/designs/orchestrator-workers.md).
  const topLevel = useMemo(() => withoutWorkers(rows), [rows]);
  const visible = onlyUnread ? topLevel.filter(row => unread(rowKey(row), row.lastActiveAt)) : topLevel;
  const pinOrder = new Map(pins.map((id, index) => [id, index]));
  const pinnedRows = pins.length ? visible.filter(row => pinOrder.has(rowKey(row)))
    .sort((a, b) => pinOrder.get(rowKey(a))! - pinOrder.get(rowKey(b))!) : [];
  const ordered = pinnedRows.length ? visible.filter(row => !pinOrder.has(rowKey(row))) : visible;
  const groups = groupRows(ordered.slice(0, Math.max(0, shown - pinnedRows.length)));
  if (pinnedRows.length) groups.unshift({ heading: 'Pinned', rows: pinnedRows.slice(0, shown) });
  // The chats at the top are the ones most often opened next.
  const likely = [...pinnedRows, ...ordered].slice(0, IDLE_PRELOADS).flatMap((row) => row.sessionId ?? []).join(' ');
  useEffect(() => (likely ? preloadWhenIdle(likely.split(' ')) : undefined), [likely]);

  return (
    <aside
      data-testid="chat-sidebar"
      // On a phone as wide as its header's buttons need at the size of a finger, with a strip of the chat left beside it.
      className="flex h-full min-h-0 w-80 max-w-[calc(100vw-2.5rem)] shrink-0 flex-col border-r border-border/60 md:max-w-none md:w-[var(--chat-left-rail-width,100%)]"
    >
      {/*
        Search, the "everything" switch and New Chat all live here now — they
        are what this list is for, not decorations on the bar above it. A
        caller that renders the list on its own (a test, mainly) gets none of
        these, because each trigger is optional and nothing here reaches for a
        prop that was not handed in (bw-81wt.5).
      */}
      {header}

      <div className="relative z-10 h-0">
        <RefreshStatus active={pending && fetched.length > 0}>Refreshing chats…</RefreshStatus>
      </div>
      {unavailable && <p role="alert" className="px-3 py-2 text-xs text-destructive">Couldn’t load chats.</p>}
      {failed && (
        <Panel asChild shape="strip" tone="danger" className="text-xs text-destructive">
          <p data-testid="restore-error">{failed}</p>
        </Panel>
      )}

      {/*
        The server feeding this list is older than the page reading it, so what
        each chat is doing cannot be known — and the loss is otherwise silent:
        every row still draws, with its title and its time and its cards, and
        only the marks are missing. Said here because here is where they are
        missing from, and said as the thing to do about it rather than as a
        fault, because there is exactly one thing to do (bw-96is.24, bw-kr4m).
      */}
      {outOfStep && (
        <Panel asChild shape="strip" tone="attention" className="text-xs text-warning">
          <p data-testid="server-stale">Chat status is unavailable. Restart Atelier.</p>
        </Panel>
      )}

      {archived && (
        <div className="flex shrink-0 items-center justify-between gap-1 border-b px-3 py-2 text-xs" role="status">
          Chat archived
          <Button variant="ghost" size="xs" disabled={savingArchive} onClick={() => void archive(archived, true)}>
            <RotateCcw /> Undo
          </Button>
          <Button variant="ghost" size="xs" aria-label="Dismiss" onClick={() => setArchived(null)}>×</Button>
        </div>
      )}
      <Dialog open={!!archiving} onOpenChange={open => { if (!open && !savingArchive) setArchiving(null); }}>
        <DialogContent className="sm:max-w-md">
          <DialogHeader>
            <DialogTitle>Archive chat?</DialogTitle>
            <DialogDescription>“{archiving?.name}” will be removed from this list. You can restore it in Storage.</DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button variant="outline" disabled={savingArchive} onClick={() => setArchiving(null)}>Cancel</Button>
            <Button disabled={savingArchive} onClick={() => archiving?.sessionId && void archive(archiving.sessionId, false)}>Archive</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
      <div ref={list} data-testid="chat-list" className="min-h-0 flex-1 overflow-y-auto">
        {pending && fetched.length === 0 && (
          <div role="status" className="flex items-center gap-2 px-3 py-2 text-xs text-muted-foreground">
            <Spinner /> Loading chats…
          </div>
        )}
        {groups.map((group) => (
          <div key={group.heading}>
            <div
              data-testid="day-heading"
              className="sticky top-0 bg-background/95 px-3 py-1 text-[11px] font-semibold uppercase tracking-wide text-muted-foreground"
            >
              {group.heading}
            </div>
            {group.rows.map((row) => {
              const key = rowKey(row);
              return (
                <ChatRow
                  key={key}
                  row={row}
                  pinned={group.heading === 'Pinned'}
                  unread={unread(key, row.lastActiveAt)}
                  open={Boolean(row.sessionId) && row.sessionId === openSessionId}
                  busy={busy === key}
                  ending={ending === key}
                  onEnter={enter}
                  onEnd={end}
                  onMenu={openMenu}
                  waiting={badgeWord(waitingInChat(waiting, row.sessionId))}
                />
              );
            })}
          </div>
        ))}
        {!pending && !unavailable && !topLevel.length && <p className="px-3 py-4 text-sm text-muted-foreground">No chats yet.</p>}
        {onlyUnread && !visible.length && !!topLevel.length && <p className="px-3 py-4 text-sm text-muted-foreground">No unread chats.</p>}
        {shown < visible.length && (
          <div ref={foot} data-testid="chat-list-more" className="px-3 py-3 text-xs text-muted-foreground">
            {visible.length - shown} older
          </div>
        )}
      </div>

      {rowMenu}

      {renameDialog}
      {closeDialog}
    </aside>
  );
});
