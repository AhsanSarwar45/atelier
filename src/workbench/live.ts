/**
 * Every running chat, in one place, from one connection.
 *
 * The waiting-on-you tray and the live dot on a board card are two views of the
 * same fact — what each session is doing right now — so they share a single
 * module-level store rather than each opening its own
 * (docs/agent-workbench.md §8.6). The idiom is the repo's own:
 * `useSyncExternalStore` over a listener set, as in `use-theme.ts`.
 *
 * The connection under that store is not this file's any more. It is the one
 * connection the whole window holds, and this reads the server's frames off it
 * by tag (live-wire.ts, bw-zkh4).
 */
'use client';

import { useMemo, useSyncExternalStore } from 'react';

import { backgroundEvent } from '@/workbench/background-events';
import { chatState, counting, type ChatState, type ExternalSession } from '@/workbench/chat-state';
import { onWorkbench } from '@/workbench/live-wire';
import { NOTHING_KNOWN, type PlanUsage } from '@/workbench/plan-usage';
import { SYSTEM_PROFILE } from '@/workbench/protocol';
import type { Provider, RanCall, SessionState, SessionSummary, WatchFrame } from '@/workbench/protocol';

/** What one chat is doing, as every global view needs it. */
export interface LiveSession {
  id: string;
  provider: Provider;
  model: string | null;
  /**
   * The tool's own id for the conversation, which is the name the running set
   * is written in — so a view that has this need not wait on the chat's own
   * facts, which are a board query and most of a second, to know whether
   * somebody else is in it (bw-dmxj.8).
   */
  externalId: string | null;
  projectId: string;
  projectPath: string;
  /**
   * Where the chat is really working, which is the project only when nobody
   * chose otherwise: a chat started in a worktree works in the worktree, and
   * the row for it says so (bw-ov7a.4).
   */
  cwd: string;
  title: string | null;
  /** The server's name for it (protocol.ts, SessionSummary.name). */
  name?: string;
  state: SessionState;
  /** The agent's own words for what it is doing — "Asking about Edit", "Answering". */
  activity: string;
  /**
   * What it is doing, in the words of its own call — the command in flight.
   * Absent or empty when its standing carries nothing beyond itself, which is
   * how every row written before there was anything to add reads (bw-xfb4).
   */
  activityDetail?: string;
  /** The call in flight, for the row to say in the words its card says it. */
  activityCall?: RanCall | null;
  /** What it is waiting for, when it is waiting on the user. */
  waitingFor: string | null;
  lastActiveAt: string;
  /**
   * When it started doing what it is doing, or `null` when it is doing nothing
   * that takes time.
   *
   * Its own clock, separate from `lastActiveAt`: that one moves on every line
   * of an answer, and counting from it would show a two-minute read as one
   * second. Restarted when the WORDS change and not merely the kind of work,
   * which is the same rule the open chat's own line follows (bw-f1q.17,
   * bw-96is).
   */
  busySince: string | null;
  /**
   * When the user themselves last spoke in this chat, or `null` if nothing here
   * has ever heard them.
   *
   * The clock the chat list is ordered by, so it moves on their own message and
   * on nothing the agent then does — that is the whole of what keeps a row
   * still while an agent writes in it (protocol.ts, whenHeSpoke; bw-zhs9).
   */
  lastSpokeAt: string | null;
  startedAt: string;
}

/**
 * The one reading (chat-state.ts) for a chat in this store.
 *
 * No external session is passed: every view over this store lists chats an
 * agent of ours is attached to, and a chat open elsewhere is by definition one
 * where ours is not (openElsewhere). The chat's own screen is where the two meet.
 */
export function liveState(s: LiveSession): ChatState {
  return chatState({
    state: s.state,
    label: s.activity,
    detail: s.activityDetail || null,
    call: s.activityCall ?? null,
    since: s.busySince === null ? null : Date.parse(s.busySince),
  });
}

/**
 * Blocked on the human, and nothing else. The tray is a filter over the state
 * and never a list of its own, so a state that stops meaning "your turn" leaves
 * the tray by deleting it here (protocol.ts, SessionState).
 */
export function waitsOnYou(s: LiveSession): boolean {
  return s.state === 'waiting_permission' || s.state === 'errored';
}

/** Working right now, as opposed to stopped for an answer or closed. */
export function isRunning(s: LiveSession): boolean {
  return s.state === 'thinking' || s.state === 'streaming' || s.state === 'waiting_for_agents' || s.state === 'running_tool'
    // Compacting counts as running, and is the longest state: a compacting chat that
    // read as not running dropped off the list of what is being worked on for
    // the two minutes it takes (bw-ryh3.1).
    || s.state === 'compacting';
}

/**
 * Attached and alive — working, or stopped mid-turn waiting for you. What a
 * board card means by "being worked on": a chat showing a permission prompt is
 * the most alive thing on the board, not the least.
 */
export function isLive(s: LiveSession): boolean {
  return isRunning(s) || s.state === 'waiting_permission' || s.state === 'idle' || s.state === 'starting';
}

const listeners = new Set<() => void>();
let sessions: LiveSession[] = [];
/** How to stop reading the server's feed off the window's one connection. */
let stop: (() => void) | null = null;
/** Rebuilt on every change so `useSyncExternalStore` sees a new reference. */
let snapshot: LiveSession[] = sessions;
/**
 * The conversations open in a live external process, by the tool's own id.
 *
 * `null` until the stream has said — which is not the same as "none", and the
 * difference matters: the list arrives from a fetch already marked, and an
 * empty set would rub those marks out before the stream had spoken.
 */
let running: Set<string> | null = null;
/**
 * What each of those conversations is doing, by the same id, `null` until the
 * stream has said for the same reason as above.
 *
 * Kept separate from the set because the composer depends only on the set,
 * while this is what the screen renders, and a screen that cannot say what a
 * chat is doing must still be able to say that it is open elsewhere (bw-96is).
 */
let externalSessions: Map<string, ExternalSession> | null = null;
/**
 * The stream has reported external sessions at least once since this page was
 * loaded, which is a different question from whether it is connected now.
 *
 * The two together are what a screen needs to be accurate after a disconnect. `externalSessions`
 * goes back to null when the connection dies, and null means "nobody has said"
 * — so every screen falls back to the answer it was handed when it was built:
 * the open chat to the facts it fetched when the chat was opened, a row to the
 * list it fetched when the list was drawn. Before the stream has ever spoken
 * those are the freshest thing there is. After it has spoken and gone away
 * they are older than what was just discarded, and an external session would start
 * spinning again and count its seconds from a moment long gone (bw-96is.22).
 */
let externalSessionsReported = false;
/** When the stream last reported external sessions, ms since the epoch, or null. */
let runningAt: number | null = null;
/**
 * The server on the other end of the stream is not sending what this page reads.
 *
 * It is one process, started once, and nothing restarts it when its own code
 * changes (bw-kr4m) — so a page served after an update talks to a server from
 * before it. The morning this was written the server had been up since 10:51
 * and the page since 13:48, and the external session frame had changed shape
 * in between: the page read a field the old server does not send, threw
 * inside its own message handler, and from then on showed NOTHING about any
 * external session (no spinner, no badge) for as long as the tab stayed open.
 * Every other fact went on arriving, so the screen looked healthy and was
 * simply, permanently wrong about the one thing this job is about (bw-96is.24).
 *
 * So a frame this page cannot read is a fact about the server rather than a
 * crash: it is said out loud on the screen, the rest of the stream is left
 * working, and it clears itself the moment a frame arrives that does read —
 * which is what a restarted server sends, so the tab heals without a reload.
 */
let mismatched = false;
/**
 * How many times the stream has said the tools' own session folders moved, for
 * each project anybody is watching.
 *
 * Never rows, and never a list: the frame is a bare word (protocol.ts,
 * WatchFrame) because `restoreList` on the sidecar is the one place that builds
 * rows. A number that only climbs is the smallest thing a view can watch — what
 * it stands at means nothing, a change in it means "ask for the list again"
 * (bw-uivp.2).
 *
 * One count per project rather than one for the machine, because the word now
 * says which working directories moved: a screen showing one project ignores
 * the writing agents do in every other, which on this machine was four full
 * list rebuilds in twelve idle seconds for work that had nothing to do with
 * what was on screen (bw-uivp.4).
 */
const heardOutside = new Map<string, number>();

/**
 * The checkouts each counted project keeps, as its list last read them. Git may
 * keep a worktree outside the project's folder, and a chat begun there is the
 * project's all the same, so its word is too (bw-ggbj.1).
 */
const checkoutsOf = new Map<string, readonly string[]>();
const NO_CHECKOUTS: readonly string[] = [];

/**
 * What the account has spent of its plan, as the sidecar last said it.
 *
 * Pushed down the same stream as everything else here and never asked for: the
 * figure is the ACCOUNT'S, so it cannot be a property of the chat on screen,
 * and a page that polled for it showed a chat sitting silent a different number
 * from the one being worked in (bw-dmoe). Nothing known until the stream
 * speaks, which the chip draws as no chip at all rather than as a zero.
 */
const usage = new Map<string, PlanUsage>();

/** The accounts stopped at their stop level, by `usageKey`, with the level. */
let stoppedAccounts: Record<string, number> = {};

/**
 * One account's figure, under the provider it belongs to.
 *
 * A usage limit belongs to a login, not to a provider: the work account and the
 * personal one have their own hours, and one figure per provider drew whichever
 * arrived last over both (bw-5ihw.8). `null` is the account the computer
 * itself is signed in with, which is what every chat meant before accounts
 * existed.
 */
export function usageKey(provider: Provider, profile: string | null | undefined): string {
  return `${provider}/${profile ?? SYSTEM_PROFILE}`;
}

/**
 * How long a figure stands on screen without being said again.
 *
 * The sidecar says it every thirty seconds whether it moved or not, so silence
 * does not mean the number is unchanged; it means nothing is sending it. Three beats,
 * because one missed read is ordinary and the chip should not blink over it.
 *
 * A closed connection is not the only way the figure stops arriving, and it is
 * not the common one. The sidecar is its own process behind the app's server,
 * which retries it quietly; when it goes down, or its own poller stops, the
 * browser's socket stays open and pinging and the page is told nothing at all.
 * Waiting on the socket to close meant the chip could sit on a dead reading for
 * as long as the app stayed up (bw-643q.4).
 */
const FIGURE_STANDS_MS = 90_000;

/** One per account, restarted every time that account's figure is said. */
const figureTimers = new Map<string, ReturnType<typeof setTimeout>>();

function figureSaid(key: string): void {
  const standing = figureTimers.get(key);
  if (standing) clearTimeout(standing);
  figureTimers.set(
    key,
    setTimeout(() => {
      figureTimers.delete(key);
      letFigureGo(key);
    }, FIGURE_STANDS_MS),
  );
}

/** Back to nothing known, which the chip draws as no chip rather than a zero. */
function letFigureGo(key: string): void {
  if ((usage.get(key) ?? NOTHING_KNOWN) === NOTHING_KNOWN) return;
  usage.set(key, NOTHING_KNOWN);
  announce();
}

function everyFigureGoes(): boolean {
  figureTimers.forEach((t) => clearTimeout(t));
  figureTimers.clear();
  let letGo = false;
  usage.forEach((figure, key) => {
    if (figure === NOTHING_KNOWN) return;
    usage.set(key, NOTHING_KNOWN);
    letGo = true;
  });
  return letGo;
}

/** A project starts being counted for the moment something asks about it. */
function countFor(project: string): number {
  return heardOutside.get(project) ?? 0;
}

/**
 * Whether writing in `where` is writing this project cares about.
 *
 * A project's own chats are not only the ones run in its folder: a job is built
 * in a copy of the tree beside it, and those chats belong to the same project
 * on screen, so anything under the folder counts.
 */
function inside(project: string, where: string): boolean {
  return where === project || where.startsWith(project.endsWith('/') ? project : `${project}/`);
}

/**
 * The word arrived. Every project it could be about hears it; a word the
 * sidecar could not place is about all of them (protocol.ts, WatchFrame).
 */
function heard(folders: string[] | undefined): void {
  const bare = !folders || folders.length === 0;
  for (const project of Array.from(heardOutside.keys())) {
    const roots = [project, ...(checkoutsOf.get(project) ?? NO_CHECKOUTS)];
    if (bare || folders.some((where) => roots.some((root) => inside(root, where)))) {
      heardOutside.set(project, countFor(project) + 1);
    }
  }
  listeners.forEach((fn) => fn());
}

function announce(): void {
  snapshot = sessions;
  listeners.forEach((fn) => fn());
}

function fromSummary(
  s: SessionSummary & { activity: string; activityDetail?: string; activityCall?: RanCall | null; busySince?: string | null },
): LiveSession {
  return {
    id: s.id,
    provider: s.provider,
    model: s.model,
    externalId: s.externalId,
    projectId: s.projectId,
    projectPath: s.projectPath,
    cwd: s.cwd,
    title: s.title,
    name: s.name,
    state: s.state,
    activity: s.activity,
    activityDetail: s.activityDetail ?? '',
    activityCall: s.activityCall ?? null,
    waitingFor: null,
    lastActiveAt: s.lastActiveAt,
    // Prefer the server's `busySince` (the real time this step began) and fall
    // back to `lastActiveAt` only for older servers that omit it.
    busySince: counting(s.state) ? (s.busySince ?? s.lastActiveAt) : null,
    lastSpokeAt: s.lastSpokeAt ?? null,
    startedAt: s.createdAt,
  };
}

/** How far a chat's clock has to move before a word is worth telling every screen. */
const ACTIVE_CLOCK_STEP_MS = 1_000;

function patch(id: string, change: Partial<LiveSession>): void {
  const at = sessions.findIndex((s) => s.id === id);
  if (at < 0) return;
  sessions = sessions.map((s, i) => (i === at ? { ...s, ...change } : s));
}



/**
 * Whether a chat's own clock moves on this event.
 *
 * Opening a conversation replays the whole of it onto this stream, every
 * message stamped with the moment it was read — and this took each of those
 * for activity, so reading a chat from March carried it to the top of the list
 * under today's time. The sidecar has always refused to stamp the row for a
 * read (workbench/src/store.ts, `touch`); this is that same rule on this side
 * of the wire. A sleeping chat did nothing, whatever is coming down its log
 * (bw-4wcd.9).
 */
export function movesTheClock(state: SessionState | undefined): boolean {
  return state !== undefined && state !== 'dormant';
}

function moves(id: string, next?: SessionState): boolean {
  return movesTheClock(next ?? sessions.find((s) => s.id === id)?.state);
}

/**
 * Where the seconds on a chip count from, once a state event has landed.
 *
 * Two screens draw that number — the row in the list and a board card — and
 * both read it from here, so what a chat has been at for forty seconds says
 * forty on either of them.
 *
 * The rule is the task, not the event: two reads in a row are both
 * `running_tool` with the same words, and restarting on the second would show a
 * forty-second turn as one. The same state carrying the same label is the same
 * task, so the count continues; anything else is a new one and starts
 * where it arrived (bw-f1q.17).
 *
 * Pulled out of the switch it lives in and made pure, because a mistake in it
 * is silent — a wrong number is still a number, on three screens at once, and
 * nothing exercised it (bw-96is.12).
 */
export function countingFrom(
  had: { state: SessionState; activity: string; activityDetail?: string; busySince: string | null } | undefined,
  now: { state: SessionState; label: string; detail?: string; at: string },
): string | null {
  // Not working, so nothing to count; a chat waiting on the user counts too,
  // which is what `counting` decides.
  if (!counting(now.state)) return null;
  const same =
    had &&
    had.state === now.state &&
    had.activity === now.label &&
    (had.activityDetail ?? '') === (now.detail ?? '');
  return same ? (had.busySince ?? now.at) : now.at;
}

/**
 * Say, or stop saying, that the server's frames do not match this page's code.
 *
 * Only on a change, because it is read through the same subscription every
 * other fact on this stream is, and a server that is out of step is out of step
 * on every frame it sends.
 */
function noteMismatch(now: boolean): void {
  if (mismatched === now) return;
  mismatched = now;
  announce();
}

function absorb(frame: WatchFrame): void {
  // A server older than this window still announces task, grid and run
  // changes as `*.changed` frames, which are about no chat. Read as an event
  // they threw, and the throw was taken for an old server. Windows now hear
  // of those changes on the change feed (synced.ts).
  const named = frame as { kind?: unknown; type?: unknown };
  if (typeof named.kind === 'string' && named.kind.endsWith('.changed')) return;
  if (typeof named.type === 'string' && named.type.endsWith('.changed')) return;
  if (frame.kind === 'usage-stop') {
    stoppedAccounts = frame.stopped ?? {};
    listeners.forEach((fn) => fn());
    return;
  }
  if (frame.kind === 'usage') {
    const key = usageKey(frame.provider, frame.profile);
    // An older server sends the windows under other names. No chip is drawn
    // for it, as for an account with no plan.
    usage.set(key, { ...NOTHING_KNOWN, ...frame.usage });
    figureSaid(key);
    listeners.forEach((fn) => fn());
    return;
  }
  if (frame.kind === 'running') {
    // An older server sends this same word carrying the old cargo — a list of
    // bare ids where this reads a list of chats and what each is doing. Read
    // blind it threw, and a throw here is invisible: the page went on drawing
    // everything else and never showed another external session.
    //
    // What is known is then nothing, and `null` is how this file spells that
    // everywhere else — the same answer a dropped stream gives, and for the
    // same reason. Keeping a memory would let the message input open on a chat
    // somebody is in (bw-dmxj.12).
    if (!Array.isArray(frame.sessions)) {
      running = null;
      externalSessions = null;
      runningAt = null;
      mismatched = true;
      announce();
      return;
    }
    noteMismatch(false);
    running = new Set(frame.sessions.map((h) => h.id));
    externalSessions = new Map(frame.sessions.map((h) => [h.id, h]));
    runningAt = Date.now();
    externalSessionsReported = true;
    announce();
    return;
  }
  if (frame.kind === 'snapshot') {
    sessions = frame.sessions.map(fromSummary);
    announce();
    // The sidecar stops watching the tools' folders the moment the last browser
    // leaves, so nothing was heard while this one was away and a chat begun in
    // that gap would have stayed invisible until some unrelated write happened
    // to shake the list. A stream that has just come back is itself the word
    // (bw-uivp.5).
    if (missedSomething) {
      missedSomething = false;
      heard(undefined);
    }
    return;
  }
  if (frame.kind === 'outside') {
    // The tools' own session folders moved: a chat was begun or worked in
    // somewhere that is not this app. No session in this store changed — the
    // frame carries none — so the sessions are left exactly as they are and the
    // only thing published is that the word was said. The chat list is what
    // answers it, by asking for the list again (chat-sidebar.tsx, bw-uivp.2).
    heard(frame.folders);
    return;
  }
  if (frame.kind === 'row') {
    // A batch of this chat's history was imported: its row as it now stands
    // replaces the one drawn, and no other row is touched.
    const row = fromSummary(frame.session);
    sessions = sessions.some((s) => s.id === row.id)
      ? sessions.map((s) => (s.id === row.id ? row : s))
      : [...sessions, row];
    announce();
    return;
  }
  if (frame.kind === 'opened') {
    // The server's row as it stands, read when the chat was started or got
    // another title. A chat already known may be under another provider — a
    // profile switch keeps the chat and replaces the conversation under it
    // (registry.rs, `switch_profile`) — so what it is, what it is called and
    // where it works are taken from here; what it is doing still comes from
    // its own events.
    const { id, provider, externalId, projectId, projectPath, cwd, title, name } = fromSummary(frame.session);
    if (sessions.some((s) => s.id === id)) patch(id, { provider, externalId, projectId, projectPath, cwd, title, name });
    else sessions = [...sessions, fromSummary(frame.session)];
    announce();
    return;
  }
  const e = frame.event;
  backgroundEvent(e);
  // A session started while we were watching is not in the snapshot; it joins
  // the list on the first event that says what it is.
  if (e.type === 'session.started' && !sessions.some((s) => s.id === e.sessionId)) {
    sessions = [
      ...sessions,
      {
        id: e.sessionId,
        provider: e.provider,
        model: null,
        // The event says a chat exists, not what the tool calls it; the
        // snapshot that follows carries that.
        externalId: null,
        projectId: '',
        projectPath: e.cwd,
        cwd: e.cwd,
        title: null,
        state: 'starting',
        activity: '',
        waitingFor: null,
        busySince: e.at,
        // A chat that has just come into being has not been spoken in yet; the
        // message they send it arrives on its own event, below.
        lastSpokeAt: null,
        startedAt: e.at,
        lastActiveAt: e.at,
      },
    ];
  }

  switch (e.type) {
    // The one event that moves the list's own clock. Everything else in this
    // switch is the agent working — a reply, a question about a tool, a card it
    // linked — and the point of the second clock is that none of it disturbs
    // the order the manager is reading (bw-zhs9).
    case 'message.started':
      if (e.role !== 'user') return;
      // A chat being read replays their old messages onto this stream, each one
      // stamped with the moment it was read. A sleeping chat did nothing,
      // whatever is coming down its log (movesTheClock, bw-4wcd.9).
      if (!moves(e.sessionId)) return;
      patch(e.sessionId, { lastSpokeAt: e.at, lastActiveAt: e.at });
      break;
    case 'session.state': {
      const had = sessions.find((s) => s.id === e.sessionId);
      const base = {
        state: e.state,
        activity: e.label ?? '',
        activityDetail: e.detail ?? '',
        activityCall: e.call ?? null,
        busySince: countingFrom(had, { state: e.state, label: e.label ?? '', detail: e.detail ?? '', at: e.at }),
      };
      // session.state is authoritative for live, replay and snapshots alike.
      // Notices never keep a hidden copy of an earlier running state to restore.
      patch(e.sessionId, {
        ...base,
        ...(moves(e.sessionId, e.state) ? { lastActiveAt: e.at } : {}),
      });
      break;
    }
    case 'ask.permission':
      patch(e.sessionId, { waitingFor: e.title, lastActiveAt: e.at });
      break;
    case 'ask.resolved':
      patch(e.sessionId, { waitingFor: null, lastActiveAt: e.at });
      break;
    case 'text.delta': {
      if (!moves(e.sessionId)) return;
      // A word moves nothing but this clock, and every screen that reads the
      // list redraws when it moves. An agent sends a word every few
      // milliseconds; the clock is drawn to the minute. Once a second is
      // plenty (bw-4slk).
      const was = sessions.find((s) => s.id === e.sessionId)?.lastActiveAt;
      if (was && Math.abs(Date.parse(e.at) - Date.parse(was)) < ACTIVE_CLOCK_STEP_MS) return;
      patch(e.sessionId, { lastActiveAt: e.at });
      break;
    }
    case 'error':
      patch(e.sessionId, { waitingFor: e.message, lastActiveAt: e.at });
      break;
    default:
      return;
  }
  announce();
}

/**
 * The stream has been away, so what happened outside this app while it was away
 * was said to nobody. Cleared by the snapshot that comes back.
 */
let missedSomething = false;

/**
 * The stream has stopped speaking, so what it said about who is working is no
 * longer an answer — it is a memory.
 *
 * Back to `null`, which every reader of it treats as "not yet said" and answers
 * from the chat's own facts instead. Keeping the last set would be worse than
 * knowing nothing: a chat that started being worked in after the drop would be
 * drawn as free, and the message input would let a reader wake a second agent on
 * somebody else's conversation (bw-dmxj.12). The server refuses that outright,
 * which is what actually holds the door; this is the screen telling the truth
 * about what it knows.
 */
function dropped(): void {
  missedSomething = true;
  // Both, together. What each external session is DOING is the half that goes stale
  // visibly: the mark keeps spinning and its seconds keep climbing on the last
  // thing a dead connection said, for up to half a minute of retrying, and
  // nothing on screen tells the two apart from a live one. Whether a chat is
  // open elsewhere at all is dropped for the older reason: the composer reads it, and
  // a chat somebody started working in after this would be missing from it
  // (bw-dmxj.12). Neither is an answer once nobody is speaking (bw-96is.22).
  if (running !== null || externalSessions !== null) {
    running = null;
    externalSessions = null;
    runningAt = null;
    announce();
  }
  // The plan figure goes the same way, and for the same reason. It is the one
  // thing on screen that reads exactly the same whether it was fetched a moment
  // ago or an hour ago, so a dead connection left the chip painting a number
  // that had stopped being an answer, and nothing but a reload ever moved it
  // again (bw-643q.1). Back to nothing known, which draws no chip at all rather
  // than a stale one, the same choice the chip already makes on an API key.
  if (everyFigureGoes()) announce();
  // Opening it again is the wire's job, and it keeps its own count: this
  // store is one reader of a connection the whole window shares.
}

function subscribe(fn: () => void): () => void {
  listeners.add(fn);
  stop ??= onWorkbench({
    frame: (data) => {
      try {
        absorb(JSON.parse(data) as WatchFrame);
      } catch {
        // Whatever else an older server can send that this cannot read,
        // it gets the same answer as the frame checked manually above: the page
        // says the server does not match and goes on reading the frames it does
        // understand, rather than dying inside a handler nobody is watching
        // (bw-96is.24).
        noteMismatch(true);
      }
    },
    dropped,
  });
  return () => {
    listeners.delete(fn);
    if (listeners.size === 0) {
      stop?.();
      stop = null;
    }
  };
}

const EMPTY: LiveSession[] = [];

/** Every chat the app knows about, live. */
export function useLiveSessions(): LiveSession[] {
  return useSyncExternalStore(
    subscribe,
    () => snapshot,
    () => EMPTY,
  );
}

/** What a chat is called and who runs it: all a reference badge draws. */
export interface ChatNameEntry {
  name: string | null;
  provider: Provider;
  projectId: string;
}

let namesFrom: LiveSession[] | null = null;
let namesKey = '';
let names: ReadonlyMap<string, ChatNameEntry> = new Map();

function chatNames(): ReadonlyMap<string, ChatNameEntry> {
  if (namesFrom === snapshot) return names;
  namesFrom = snapshot;
  // Rebuilt only when a name, a provider or a project moved: a chat saying
  // another word of its answer is not news to a badge (bw-4slk).
  const key = snapshot.map((s) => `${s.id}\u0000${s.name ?? ''}\u0000${s.title ?? ''}\u0000${s.provider}\u0000${s.projectId}`).join('\u0001');
  if (key === namesKey) return names;
  namesKey = key;
  names = new Map(snapshot.map((s) => [s.id, { name: s.name || s.title || null, provider: s.provider, projectId: s.projectId }]));
  return names;
}

const NO_NAMES: ReadonlyMap<string, ChatNameEntry> = new Map();

/**
 * Every chat's name and provider, live, and the same map for as long as none of
 * them changed — so a screen drawing reference badges is not redrawn every time
 * any agent says anything.
 */
export function useChatNames(): ReadonlyMap<string, ChatNameEntry> {
  return useSyncExternalStore(subscribe, chatNames, () => NO_NAMES);
}

/**
 * The one chat that answers `which`, live — and the same object for as long as
 * that chat has not changed.
 *
 * A screen that wants one chat and reads the whole list is redrawn whenever any
 * chat says anything; with a dozen agents at work that is the open chat's whole
 * screen, many times a second, for news about other chats (bw-4slk). A chat
 * that did not change keeps its object (`patch`), so this answer holds still.
 */
export function useLiveSessionWhere(which: (s: LiveSession) => boolean): LiveSession | undefined {
  return useSyncExternalStore(
    subscribe,
    () => snapshot.find(which),
    () => undefined,
  );
}

/**
 * What the account has spent of its plan, kept fresh by the sidecar.
 *
 * Every page connected to this stream gets the same figure at the same moment, so
 * two chats side by side — one being worked in, one silent for an hour — read
 * the same number, and the silent one moves while the other spends. No screen
 * asks for it and no chat's traffic decides how fresh it is (bw-dmoe).
 */
export function usePlanUsage(provider: Provider, profile?: string | null): PlanUsage {
  const key = usageKey(provider, profile);
  return useSyncExternalStore(
    subscribe,
    () => usage.get(key) ?? NOTHING_KNOWN,
    () => NOTHING_KNOWN,
  );
}

/**
 * The stop level the account reached, while it is stopped there, or `null`
 * while its chats may run (docs/designs/stop-at-usage-limit.md).
 */
export function useStoppedLevel(provider: Provider, profile?: string | null): number | null {
  const key = usageKey(provider, profile);
  return useSyncExternalStore(
    subscribe,
    () => stoppedAccounts[key] ?? null,
    () => null,
  );
}

/**
 * Whether the server feeding this stream is out of step with the page reading
 * it — almost always because it is still running the code it started with while
 * the page has been served since (bw-kr4m).
 *
 * Worth a line on the screen rather than a line in a log, because what it costs
 * is silent: the page keeps drawing, and the only sign is that no chat anybody
 * is working in ever says so. A reader with no line to read concludes the
 * feature does not work (bw-96is.24).
 */
export function useServerMismatch(): boolean {
  return useSyncExternalStore(
    subscribe,
    () => mismatched,
    () => false,
  );
}

/**
 * The conversations somebody is working in right now, by the tool's own id, or
 * `null` while the stream has not yet said.
 *
 * These are not this app's sessions. A chat being typed at in a terminal is the
 * one the list most needs to mark and the one it knows least about, so the fact
 * arrives on its own frame rather than on a session's (protocol.ts, WatchFrame).
 */
export function useRunningElsewhere(): Set<string> | null {
  return useSyncExternalStore(
    subscribe,
    () => running,
    () => null,
  );
}

/**
 * When the stream last said it, ms since the epoch, or `null` while it has not.
 *
 * The running set is a reading taken on a beat, and a beat is not now: a chat
 * this app started can be in it as somebody else's until the next one, and the
 * chat's own facts, read after, know better (running.ts, streamStillAnswers).
 */
export function useRunningSaidAt(): number | null {
  return useSyncExternalStore(
    subscribe,
    () => runningAt,
    () => null,
  );
}

/**
 * What each of those conversations is doing, by the tool's own id, or `null`
 * while the stream has not yet said.
 *
 * The stream is the only place this can come from for a chat nothing of ours
 * drives: it has no session of ours to carry an event and no driver to publish
 * a state (§6.3.4).
 */
export function useExternalSessionMap(): Map<string, ExternalSession> | null {
  return useSyncExternalStore(
    subscribe,
    () => externalSessions,
    () => null,
  );
}

/**
 * What this page knows about external sessions is out of date: the stream
 * has spoken about it before, and is not speaking now.
 *
 * The screens keep their own older answer for the moment the stream has not
 * spoken yet — the open chat the facts it fetched on opening, a row the list it
 * fetched when it was drawn — and that is right exactly once, before anybody
 * has said anything. This is the word for after: keep the badge, because who is
 * in there is not the sort of thing that changes while nobody is looking, and
 * drop what they were doing, because that is precisely the thing that does. A
 * mark that went on turning through half a minute of retrying, counting from a
 * moment minutes gone, is indistinguishable on screen from a chat somebody is
 * really working in (bw-96is.22).
 */
export function useExternalSessionsStale(): boolean {
  return useSyncExternalStore(
    subscribe,
    () => externalSessionsReported && externalSessions === null,
    () => false,
  );
}

/**
 * How many times the stream has said a chat was begun or worked in outside this
 * app — in Zed, in a terminal, by anything that writes the tools' own session
 * folders.
 *
 * The number itself means nothing; a change in it means "the list you have
 * is out of date, ask for it again". A view watches it exactly as the working
 * mark above is watched, and for the same reason: nobody is going to reload a
 * tab to find out that a chat was started somewhere else (bw-uivp).
 *
 * Counted for the project asked about and no other, so agents working in the
 * rest of the machine cost this screen nothing (bw-uivp.4). A stream that has
 * been away and come back counts once for every project, because nothing was
 * heard while it was away (bw-uivp.5).
 */
export function useHeardFromOutside(
  project: string,
  checkouts: readonly string[] = NO_CHECKOUTS,
): number {
  const watch = useMemo(
    () => (fn: () => void) => {
      if (!heardOutside.has(project)) heardOutside.set(project, 0);
      if (checkouts.length > 0) checkoutsOf.set(project, checkouts);
      return subscribe(fn);
    },
    [project, checkouts],
  );
  return useSyncExternalStore(
    watch,
    () => countFor(project),
    () => 0,
  );
}
