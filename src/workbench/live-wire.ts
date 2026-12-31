'use client';

/**
 * The one connection this window holds to the app.
 *
 * A browser allows six connections to one address ACROSS EVERY WINDOW it has,
 * and an event stream never gives its slot back. The app used to open one per
 * feed — the server's all-chats stream for the top bar, the open chat — so two or
 * three windows spent the whole budget, and every ordinary read then queued behind streams
 * that would never end. That is what a screen stuck on loading was, and why
 * reloading it worked: a reload frees that window's streams, and the reads go
 * out before the streams reopen (bw-zkh4).
 *
 * So every feed is asked for here, and the server fans them in: one route
 * carries all of them, each frame tagged with the feed it came from
 * (server/src/routes/live.rs). This part owns the connection; the status bar,
 * the card list and the open chat read from it by tag and never open one.
 *
 * And that connection is a socket rather than an event stream, which is what
 * takes it off the budget of six altogether: a browser counts event streams
 * against the six and does not count sockets. One stream per window was still
 * one of the six, so six windows brought the whole fault back; a socket costs
 * the reads nothing, so any number of windows can be open (bw-zkh4.10).
 *
 * What is watched changes as the user moves — a project is opened, a chat is
 * clicked — and the connection is asked again with the new shape. Never two at
 * once: the old one is closed before the new one is opened, so the count this
 * window costs is one whatever is on screen. The chat carries the number of the
 * last thing it drew, so a re-ask never replays a conversation onto itself.
 */

import { apiUrl } from '@/lib/api-base';

/**
 * Told when the repository moved underneath the Git panel — a commit, a push,
 * a checkout, whoever made it. It carries nothing: the panel re-reads the
 * whole of what it draws, so the name of the file that moved inside a git
 * directory would be of no use to it (bw-8nwh.2).
 */
type RepositoryListener = () => void;

/**
 * Told which files moved inside the folder an open file tree is drawn from —
 * absolute paths, whoever wrote them. Unlike the repository above this one does
 * carry names: a tree is a drawing of thousands of directories and re-reading
 * all of them because one file was saved would be the whole tab's work for
 * nothing, so the user is told which directories to ask about (bw-g3o3.3).
 */
type FolderListener = (paths: string[]) => void;

/** Told what the server says about every chat at once. */
interface WorkbenchListener {
  /** One frame, still as text: the user of it decides what it can read. */
  frame: (data: string) => void;
  /** The connection went away, so what was said about live chats is a memory. */
  dropped: () => void;
}

/** One thing that changed on the server (server/src/workbench/changes.rs). */
export interface Change {
  /** `tasks`, `grids`, `asks`, `rootAccess`, `runs`, `taskTypes`, `tasksSwitch`, `connectors` or `plugins`. */
  kind: string;
  /** The project id; for `runs`, the project folder; for `plugins`, the provider; `*` for every project. */
  key: string;
  /** The grid slug, for a change to one grid. */
  detail?: string;
}

/**
 * What the server's change feed says: everything that changed since the
 * revision this window last heard, or `reset` when it cannot say (the window
 * had no place yet, or a place the server's database never reached).
 */
export interface ChangesFrame {
  rev: number;
  reset?: boolean;
  changed?: Change[];
}

/** Told about one chat: the conversation as it stands, then the live tail. */
interface ChatListener {
  syncing?: () => void;
  current?: () => void;
  snapshot: (data: string) => void;
  event: (data: string) => void;
  /** Snapshot construction failed; the server is retrying it in place. */
  error?: (data: string) => void;
  /**
   * The last event this reader has drawn, asked for at the moment the
   * connection is opened. Asking from zero would send the whole conversation a
   * second time, and fold it onto itself.
   */
  since: () => number;
}

const workbenchers = new Set<WorkbenchListener>();
const chats = new Map<string, Set<ChatListener>>();
const repositories = new Map<string, Set<RepositoryListener>>();
const watchedFolders = new Map<string, Set<FolderListener>>();
const bootstrappers = new Set<(data: string) => void>();
const updaters = new Set<(data: string) => void>();
/**
 * The last `update` frame on this connection. The server sends the current
 * state only when a connection opens, and the update notice keeps `update` in
 * the shape, so a screen mounted later does not open a new one.
 */
let lastUpdate: string | null = null;
const changers = new Set<(said: ChangesFrame) => void>();

/**
 * The last change revision this window heard. A connection opened again
 * (after a drop, or to watch something else) starts from here, so the server
 * tells it exactly what changed in between and nothing is lost.
 */
let changesRev: number | null = null;

/**
 * The version of the server this window's front end came with: the first one a
 * connection named. A later connection that names another one means Atelier was
 * updated while the window was away, and a front end of the old version may not
 * understand the new server, so the window reloads.
 */
let serverVersion: string | null = null;

function heardVersion(said: string): void {
  let version: unknown;
  try {
    version = (JSON.parse(said) as { version?: unknown } | null)?.version;
  } catch {
    return;
  }
  if (typeof version !== 'string' || version === '') return;
  const before = serverVersion;
  serverVersion = version;
  if (before === null || before === version) return;
  if (holding === 0) window.location.reload();
  else {
    outdated = true;
    for (const listener of Array.from(outdatedListeners)) listener();
  }
}

/** How many things on this page would be lost by a reload. */
let holding = 0;
/** A reload is waiting for them. */
let outdated = false;
const outdatedListeners = new Set<() => void>();

/**
 * Keeps the page from reloading by itself after an update of Atelier, until
 * the returned function is called; a reload that was due then happens. For a
 * page that plays or records something. Such a page offers the reload itself:
 * see `onOutdated`.
 */
export function holdReload(): () => void {
  holding += 1;
  let held = true;
  return () => {
    if (!held) return;
    held = false;
    holding -= 1;
    if (holding === 0 && outdated) window.location.reload();
  };
}

/** Hears that a reload is waiting; `isOutdated` says whether one is. */
export function onOutdated(listener: () => void): () => void {
  outdatedListeners.add(listener);
  return () => outdatedListeners.delete(listener);
}
export const isOutdated = (): boolean => outdated;

let source: WebSocket | null = null;
/** Nothing is waiting to be unpacked. */
const settled: Promise<void> = Promise.resolve();
/** The shape the open connection was opened with, so a change is visible. */
let asked = '';
/** A reshape is already queued; several hooks mounting cost one open. */
let reshaping = false;

/**
 * How long after a dropped connection before it is opened again, and the
 * limit that wait climbs to.
 *
 * The same numbers the server's own stream used before this file existed: the
 * app may be stopped, or restarting after an update, so this backs off rather
 * than hammering a door nobody is behind — and never stops trying, because a
 * server that comes back is the ordinary case.
 */
const AGAIN_MS = 2_000;
const AGAIN_CEILING_MS = 30_000;
let againIn = AGAIN_MS;
let again: ReturnType<typeof setTimeout> | null = null;

/**
 * A folder watch was live on the connection that went away, so whatever moved
 * in that folder while it was down was said to nobody.
 *
 * A watch coming back is not the same as a watch that never stopped: the tree
 * or the file drawn behind it is describing a moment that has passed, and only
 * a fresh read makes it true again. So the server saying it is watching once
 * more is turned into "look again at what you draw" — which is what the git
 * feed has always done with its own `watching` frame, and what this one could
 * not do while it had no way to tell the first watch of a connection from the
 * one that replaced a watch that died.
 */
let missed = false;

/** What this window is watching, as the route takes it. */
function shape(): string {
  const params = new URLSearchParams();
  if (workbenchers.size > 0) params.set('workbench', '1');
  if (bootstrappers.size > 0) params.set('bootstrap', '1');
  if (updaters.size > 0) params.set('update', '1');
  const repository = openRepository();
  if (repository) params.set('git', repository);
  const folder = openFolder();
  if (folder) params.set('fs', folder);
  const chat = openChat();
  if (chat) {
    params.set('chat', chat);
    params.set('since', String(furthestSeen(chat)));
  }
  // The change feed rides on every connection, wanted or not yet: it costs a
  // frame per write, and a copy opening later (a row's chip, a card scrolled
  // into view) would otherwise change the shape and reopen the connection.
  // It also keeps the window's revision moving while no copy is open.
  if (changers.size > 0 || params.size > 0) params.set('changes', '1');
  return params.toString();
}

/**
 * The repository the Git panel is open on. One at a time, for the same reason
 * the chat is: the panel is drawn in the rail beside one chat, and that chat
 * has one project.
 */
function openRepository(): string | null {
  const open = Array.from(repositories.keys());
  return open.length === 0 ? null : open[open.length - 1];
}

/**
 * The folder an open file tree is drawn from. One at a time, and the last one
 * registered wins, exactly as the repository above does: the Files tab shows
 * one project or one of its worktrees, and a second would mean the server
 * carrying two folder watches and the frames saying which folder each belongs
 * to — which nothing on screen asks for.
 */
function openFolder(): string | null {
  const open = Array.from(watchedFolders.keys());
  return open.length === 0 ? null : open[open.length - 1];
}

/**
 * The chat being read. One at a time: the chat tab draws the conversation the
 * address names, and there is one address. A second would need the server to
 * carry two chat feeds and the frames to say which chat each belongs to, and
 * nothing on screen asks for that.
 */
function openChat(): string | null {
  const open = Array.from(chats.keys());
  return open.length === 0 ? null : open[open.length - 1];
}

/** How far the readers of a chat have already drawn it. */
function furthestSeen(chat: string): number {
  let seen = 0;
  chats.get(chat)?.forEach((listener) => {
    seen = Math.max(seen, listener.since());
  });
  return seen;
}

let canSwitchChat = false;
let selection = 0;
let waitingForSelection = 0;

function switchChat(want: string): boolean {
  if (!canSwitchChat || !source || source.readyState !== WebSocket.OPEN || !want) return false;
  const before = new URLSearchParams(asked);
  const after = new URLSearchParams(want);
  const chat = after.get('chat');
  for (const query of [before, after]) {
    query.delete('chat');
    query.delete('since');
  }
  if (before.toString() !== after.toString()) return false;
  const request = ++selection;
  try {
    source.send(JSON.stringify({ request, chat, since: chat ? furthestSeen(chat) : 0 }));
  } catch {
    return false;
  }
  waitingForSelection = request;
  asked = want;
  if (chat) chats.get(chat)?.forEach((listener) => listener.syncing?.());
  return true;
}

function close(): void {
  canSwitchChat = false;
  waitingForSelection = 0;
  const going = source;
  // Cleared first, so a deliberate close is not treated as a connection
  // failure: a socket fires onclose however it closed, and the two cases are
  // distinguished by whether it is still the current `source`.
  source = null;
  asked = '';
  going?.close();
}

/**
 * The address of the one connection.
 *
 * `ws` rather than `http`, and absolute, because a socket has no notion of the
 * page's own address to be relative to.
 */
function wire(want: string): string {
  // Where the window stands is not part of the shape: it moves with every
  // change heard, and a moving shape would reopen the connection each time.
  const from = changesRev !== null ? `&changes_from=${changesRev}` : '';
  const path = apiUrl(`/api/live?${want}${from}${unpacks() ? '&pack=gzip' : ''}`);
  const absolute = /^https?:/i.test(path) ? path : new URL(path, window.location.href).toString();
  return absolute.replace(/^http/i, 'ws');
}

/**
 * Whether this browser can unpack a gzipped frame.
 *
 * A socket frame is never compressed on the way, and a conversation is JSON:
 * a phone on Wi-Fi was sent every snapshot at its full size. Asked for, the
 * server gzips every frame over a kilobyte (live.rs, `framed`).
 */
function unpacks(): boolean {
  return typeof DecompressionStream === 'function';
}

/**
 * A frame as text, whichever way it came.
 *
 * Packed frames are unpacked one after another, and a text frame waits for the
 * packed ones before it: the chat folds its events in the order they were sent,
 * so a small frame must never overtake a large one that is still unpacking.
 */
function readFrame(data: unknown): Promise<string> | string {
  if (typeof data === 'string') return data;
  const packed = new Response(data as Blob | ArrayBuffer).body as ReadableStream<BufferSource>;
  return new Response(packed.pipeThrough(new DecompressionStream('gzip'))).text();
}

/** One frame off the connection: which feed spoke, and what it said. */
interface Frame {
  tag?: string;
  data?: string;
  /** Immutable owner of a chat frame, supplied by the server relay. */
  scope?: string;
}

/** Hands one frame to whoever asked for that feed. */
function heard(raw: string): void {
  spoke();
  let frame: Frame;
  try {
    frame = JSON.parse(raw) as Frame;
  } catch {
    // A frame this window cannot read is not worth the whole connection.
    return;
  }
  const said = frame.data ?? '';
  if (frame.tag === 'chat.selected') {
    if (Number(said) === waitingForSelection) waitingForSelection = 0;
    return;
  }
  if (waitingForSelection && (frame.tag === 'chat' || frame.tag?.startsWith('chat.'))) return;
  switch (frame.tag) {
    case 'workbench':
      workbenchers.forEach((w) => w.frame(said));
      return;
    case 'git':
      // Every reader of this repository, and only this one: a second window
      // on another project must not be made to re-read git because ours moved.
      repositories.get(openRepository() ?? '')?.forEach((tell) => tell());
      return;
    case 'fs': {
      // `watching` says the watcher is really behind the tab. On the first
      // connection there is nothing to re-read for it, because the tab has
      // just read; after one that went away there is everything, which is what
      // `missed` below is for. A frame that names nothing is nothing to do.
      let moved: { kind?: string; paths?: string[] };
      try {
        moved = JSON.parse(said) as { kind?: string; paths?: string[] };
      } catch {
        // One unreadable folder frame, not the whole connection.
        return;
      }
      if (moved.kind === 'watching') {
        // The watch is armed again after the connection went away. Nothing
        // told the tree what moved while it was down, so it is asked to read
        // what it draws — an empty list, which is what the slow look and the
        // window being come back to say too (use-folder-reads.ts).
        if (missed) {
          missed = false;
          watchedFolders.get(openFolder() ?? '')?.forEach((tell) => tell([]));
        }
        return;
      }
      if (moved.kind !== 'changed') return;
      const paths = moved.paths ?? [];
      if (paths.length === 0) return;
      // Every reader of this folder, and only this one, for the reason the
      // repository above gives.
      watchedFolders.get(openFolder() ?? '')?.forEach((tell) => tell(paths));
      return;
    }
    case 'changes': {
      let told: ChangesFrame;
      try {
        told = JSON.parse(said) as ChangesFrame;
      } catch {
        return;
      }
      if (typeof told.rev !== 'number') return;
      changesRev = told.rev;
      changers.forEach((tell) => tell(told));
      return;
    }
    case 'server':
      try {
        canSwitchChat = JSON.parse(said)?.chatSwitch === true;
      } catch {
        canSwitchChat = false;
      }
      heardVersion(said);
      return;
    case 'bootstrap':
      bootstrappers.forEach((tell) => tell(said));
      return;
    case 'update':
      lastUpdate = said;
      updaters.forEach((tell) => tell(said));
      return;
    case 'chat': {
      const chat = frame.scope;
      if (chat) chats.get(chat)?.forEach((c) => c.event(said));
      return;
    }
    case 'chat.current': {
      if (frame.scope) chats.get(frame.scope)?.forEach((c) => c.current?.());
      return;
    }
    case 'chat.snapshot': {
      const chat = frame.scope;
      if (chat) chats.get(chat)?.forEach((c) => c.snapshot(said));
      return;
    }
    case 'chat.error': {
      const chat = frame.scope;
      if (chat) chats.get(chat)?.forEach((c) => c.error?.(said));
      return;
    }
    default:
      // A feed this build does not know about: a newer server, an older page.
      return;
  }
}

/**
 * The connection went away. Everything reading it is told, because a fact that
 * arrived on a stream that has stopped speaking is a memory rather than an
 * answer, and then it is opened again.
 */
function dropped(): void {
  close();
  // Only a folder that was being watched on the connection that died is owed a
  // catch-up read; a tab opened afterwards reads for itself as it mounts.
  missed = missed || watchedFolders.size > 0;
  workbenchers.forEach((w) => w.dropped());
  if (again !== null) return;
  if (nothingWanted()) return;
  again = setTimeout(() => {
    again = null;
    againIn = Math.min(againIn * 2, AGAIN_CEILING_MS);
    open();
  }, againIn);
}

function nothingWanted(): boolean {
  return (
    workbenchers.size === 0 &&
    chats.size === 0 &&
    bootstrappers.size === 0 &&
    updaters.size === 0 &&
    changers.size === 0 &&
    repositories.size === 0 &&
    watchedFolders.size === 0
  );
}

/** Opens the one connection, or reopens it in the shape now wanted. */
function open(): void {
  const want = shape();
  if (source && (want === asked || switchChat(want))) return;
  close();
  if (!want) return;
  // Drawn where there is no connection to be had at all — a server render, a
  // test bench. Those simply hear nothing.
  if (typeof WebSocket === 'undefined') return;

  // A wait exists only to bring back a connection that is down, and here is
  // one. Left running, it would sit over a healthy connection as a wait that
  // is still counting — and `reshape` hands the shape to whatever wait is
  // running rather than re-asking, so every watch that opened in the meantime
  // would be left off the connection until the wait ran out, up to the whole
  // thirty seconds of the limit. That is a reconnection that comes back
  // without its subscriptions: the socket is up and the folder behind the
  // Files tab is not being watched (bw-d35r.1). The count itself is left
  // where it is — this connection has not said anything yet, and only a feed
  // speaking (`spoke`) earns the short wait back.
  waitNoLonger();
  asked = want;
  // The server sends the current state again on a connection that asks for it.
  lastUpdate = null;
  const socket = new WebSocket(wire(want));
  source = socket;
  chats.forEach((listeners) => listeners.forEach((c) => c.syncing?.()));

  // Frames are handed on strictly in the order they arrived; see `readFrame`.
  let inOrder = settled;
  socket.onmessage = (msg: MessageEvent) => {
    const frame = readFrame(msg.data);
    if (typeof frame === 'string' && inOrder === settled) {
      if (source === socket) heard(frame);
      return;
    }
    const next = inOrder
      .then(() => frame)
      .then((text) => {
        if (source === socket) heard(text);
      })
      // One frame that will not unpack is not worth the whole connection.
      .catch(() => {})
      .finally(() => {
        if (inOrder === next) inOrder = settled;
      });
    inOrder = next;
  };
  // A failing socket fires both of these, one after the other; a socket this
  // window closed itself is no longer the current `source`, so its close is
  // ignored.
  const gone = () => {
    if (source === socket) dropped();
  };
  socket.onclose = gone;
  socket.onerror = gone;
}

/** Speaking again: the next drop starts its count from the short wait. */
function spoke(): void {
  againIn = AGAIN_MS;
}

/**
 * What is watched has changed, so the connection is asked again for it.
 *
 * The first one goes out at once — a screen waiting on a feed should not wait a
 * turn for it. Every reshape after that waits for this paint to finish, because
 * three hooks mounting together is the ordinary case and each of them tearing
 * the connection down to open its own is exactly the churn this file exists to
 * remove.
 */
function reshape(): void {
  // Release it the moment nothing on screen is watching, rather than a turn
  // later: a connection nobody is reading is a slot somebody else's read wants.
  if (nothingWanted()) {
    close();
    stopWaiting();
    return;
  }
  // It is down, and a wait is already counting towards trying again. A screen
  // mounting or unmounting does not make a stopped server answer, and the wait
  // reads what is watched afresh when it fires — so the new shape is carried by
  // the wait that is already running. Cancelling it would put the count back to
  // its floor, and ordinary navigation during an outage would then hammer a
  // door nobody is behind, which is the one thing the backing-off is for
  // (bw-zkh4.9).
  if (again !== null) return;
  if (source === null) {
    // Nothing was waiting: this is the first open, or the first after the
    // reader stopped watching everything. The count starts from its floor.
    stopWaiting();
    open();
    return;
  }
  if (reshaping) return;
  reshaping = true;
  queueMicrotask(() => {
    reshaping = false;
    if (nothingWanted()) {
      close();
      stopWaiting();
      return;
    }
    open();
  });
}

/** Forgets a wait that was counting down towards opening it again. */
function stopWaiting(): void {
  waitNoLonger();
  againIn = AGAIN_MS;
}

/**
 * Forgets the wait alone, leaving the count where it stands.
 *
 * For the connection having been made rather than given up on: putting the
 * count back to its floor here would let a server that accepts a socket and
 * drops it at once be asked again every two seconds for ever, which is the
 * hammering the backing-off exists to prevent. A feed actually speaking is
 * what earns the floor back (`spoke`).
 */
function waitNoLonger(): void {
  if (again !== null) {
    clearTimeout(again);
    again = null;
  }
}

/**
 * Watch one repository's git directory, for as long as the Git panel is on
 * screen. Returns the way to stop.
 *
 * On this connection rather than one of its own: an event stream opened for
 * the panel would spend one of the six a browser allows across every window,
 * and never give it back, which is the fault this whole file exists to end
 * (bw-zkh4).
 */
export function onRepository(repo: string, tell: RepositoryListener): () => void {
  const listeners = repositories.get(repo) ?? new Set<RepositoryListener>();
  listeners.add(tell);
  repositories.set(repo, listeners);
  reshape();
  return () => {
    listeners.delete(tell);
    if (listeners.size === 0) repositories.delete(repo);
    reshape();
  };
}

/**
 * Watch one folder, for as long as a file tree drawn from it is on screen.
 * Returns the way to stop.
 *
 * On this connection rather than one of its own, for the reason `onRepository`
 * above gives: a stream opened for the Files tab would spend one of the six a
 * browser allows across every window, and never give it back (bw-zkh4).
 */
export function onFolder(root: string, tell: FolderListener): () => void {
  const listeners = watchedFolders.get(root) ?? new Set<FolderListener>();
  listeners.add(tell);
  watchedFolders.set(root, listeners);
  reshape();
  return () => {
    listeners.delete(tell);
    if (listeners.size === 0) watchedFolders.delete(root);
    reshape();
  };
}

/** Watch what the server says about every chat at once. */
export function onWorkbench(listener: WorkbenchListener): () => void {
  workbenchers.add(listener);
  reshape();
  return () => {
    workbenchers.delete(listener);
    reshape();
  };
}

/**
 * Hear every change to what the server keeps copies of, from where this
 * window last stood (src/workbench/synced.ts is the one reader).
 */
export function onChanges(tell: (said: ChangesFrame) => void): () => void {
  changers.add(tell);
  reshape();
  return () => {
    changers.delete(tell);
    reshape();
  };
}

/** Watch dependency-install progress on the window's existing connection. */
export function onBootstrap(tell: (data: string) => void): () => void {
  bootstrappers.add(tell);
  reshape();
  return () => {
    bootstrappers.delete(tell);
    reshape();
  };
}

/**
 * Watch the running update on the window's existing connection.
 *
 * The state as it stands arrives first, so a screen opened halfway through an
 * update draws where it has got to rather than an empty bar. The server sends it
 * on a new connection (live.rs); on one already open, it is the last frame heard.
 */
export function onUpdate(tell: (data: string) => void): () => void {
  updaters.add(tell);
  if (lastUpdate !== null) tell(lastUpdate);
  reshape();
  return () => {
    updaters.delete(tell);
    reshape();
  };
}

/** Watch one chat: the conversation as it stands, then the live tail. */
export function onChat(chat: string, listener: ChatListener): () => void {
  const listeners = chats.get(chat) ?? new Set<ChatListener>();
  listeners.add(listener);
  chats.set(chat, listeners);
  reshape();
  return () => {
    listeners.delete(listener);
    if (listeners.size === 0) chats.delete(chat);
    reshape();
  };
}

/**
 * How many connections this window has open. One, or none — which is the
 * whole point, and what the test of it asserts.
 */
export function streamsOpen(): number {
  return source ? 1 : 0;
}

/** What the open connection is watching, for a test to read. */
export function watching(): string {
  return asked;
}

/** Forgets everything, so one test's connection is not another's. */
export function forgetEverything(): void {
  workbenchers.clear();
  repositories.clear();
  watchedFolders.clear();
  chats.clear();
  bootstrappers.clear();
  updaters.clear();
  lastUpdate = null;
  changers.clear();
  changesRev = null;
  serverVersion = null;
  holding = 0;
  outdated = false;
  outdatedListeners.clear();
  missed = false;
  close();
  if (again !== null) {
    clearTimeout(again);
    again = null;
  }
  againIn = AGAIN_MS;
}
