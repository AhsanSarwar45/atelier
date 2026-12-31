'use client';

/**
 * The window's copies of server data, kept equal to the server's.
 *
 * Tasks, proposals, what waits on the user, grids, workflow runs, task types
 * and the tasks switch are all read once and kept current here, and nowhere
 * else. The server's change feed (live-wire.ts `onChanges`,
 * server/src/workbench/changes.rs) names every change since the revision the
 * window last heard, so a change made while the connection was down or slow
 * is named when it comes back; a copy reads again when a change names it, or
 * when the feed says to start over.
 *
 * A read that fails keeps the copy as it was and is tried again, waiting
 * longer each time up to half a minute, until one succeeds. A read asked for
 * while one is out runs once more after it, so the copy never settles on an
 * answer older than the last change. A write the server refused may mean the
 * copy is out of date, so writes call `invalidate` when they fail.
 */

import { useCallback, useMemo, useSyncExternalStore } from 'react';

import { onChanges, type Change, type ChangesFrame } from '@/workbench/live-wire';

export type { Change } from '@/workbench/live-wire';

/** Which changes a copy is made from. */
export type Matcher = (change: Change) => boolean;

/** A copy as a screen draws it. */
export interface SyncedState<T> {
  data: T;
  /** Whether a read has answered, well or not, since the copy was opened. */
  loaded: boolean;
  /** Why the last read failed; null once one succeeds. The copy keeps its data. */
  error: Error | null;
}

export interface Synced<T> {
  subscribe: (listener: () => void) => () => void;
  get: () => T;
  state: () => SyncedState<T>;
  /** Read again now. */
  refresh: () => void;
  /** Put data in by hand, for a test. */
  replace: (data: T) => void;
}

const RETRY_FIRST_MS = 1_000;
const RETRY_CEILING_MS = 30_000;

interface Entry {
  matches: Matcher;
  reload: () => void;
}

/** Every copy something on screen is reading. */
const open = new Set<Entry>();
let stopHearing: (() => void) | null = null;

function heard(said: ChangesFrame): void {
  const changed = said.changed ?? [];
  for (const entry of Array.from(open)) {
    if (said.reset || changed.some(entry.matches)) entry.reload();
  }
}

function opened(entry: Entry): void {
  open.add(entry);
  stopHearing ??= onChanges(heard);
}

function closed(entry: Entry): void {
  open.delete(entry);
  if (open.size === 0 && stopHearing) {
    stopHearing();
    stopHearing = null;
  }
}

/**
 * Something on this window may hold these out of date: a write naming them
 * was refused. Every open copy they name reads again.
 */
export function invalidate(changes: Change[]): void {
  for (const entry of Array.from(open)) {
    if (changes.some(entry.matches)) entry.reload();
  }
}

/** Hear of these changes, for a copy that is kept somewhere else. Returns what stops it. */
export function onChange(matches: Matcher, reload: () => void): () => void {
  const entry: Entry = { matches, reload };
  opened(entry);
  return () => closed(entry);
}

/** One copy of server data, read while anything subscribes to it. */
export function syncedStore<T>({ matches, read, initial, onOpen, onIdle }: {
  matches: Matcher;
  read: () => Promise<T>;
  initial: T;
  /** Called when the first subscriber comes, again after each time all have left. */
  onOpen?: () => void;
  /** Called when the last subscriber leaves. */
  onIdle?: () => void;
}): Synced<T> {
  let snapshot: SyncedState<T> = { data: initial, loaded: false, error: null };
  const listeners = new Set<() => void>();
  let asking = false;
  let again = false;
  let retry: ReturnType<typeof setTimeout> | null = null;
  let retryIn = RETRY_FIRST_MS;

  const set = (next: Partial<SyncedState<T>>) => {
    snapshot = { ...snapshot, ...next };
    for (const listener of Array.from(listeners)) listener();
  };

  const stopRetrying = () => {
    if (retry !== null) {
      clearTimeout(retry);
      retry = null;
    }
  };

  const reload = (): void => {
    if (asking) {
      again = true;
      return;
    }
    stopRetrying();
    asking = true;
    // A read that throws before it answers fails like one that answers badly,
    // rather than leaving the copy asking forever.
    Promise.resolve()
      .then(read)
      .then((data) => {
        retryIn = RETRY_FIRST_MS;
        if (listeners.size > 0) set({ data, loaded: true, error: null });
      })
      .catch((cause: unknown) => {
        if (listeners.size === 0) return;
        set({ loaded: true, error: cause instanceof Error ? cause : new Error(String(cause)) });
        // Tried again unless a change already asks for a read.
        if (!again) {
          retry = setTimeout(() => {
            retry = null;
            if (listeners.size > 0) reload();
          }, retryIn);
          retryIn = Math.min(retryIn * 2, RETRY_CEILING_MS);
        }
      })
      .finally(() => {
        asking = false;
        if (again && listeners.size > 0) {
          again = false;
          reload();
        }
        again = false;
      });
  };

  const entry: Entry = { matches, reload };

  return {
    subscribe(listener) {
      listeners.add(listener);
      if (listeners.size === 1) {
        onOpen?.();
        opened(entry);
        reload();
      }
      return () => {
        listeners.delete(listener);
        if (listeners.size === 0) {
          closed(entry);
          stopRetrying();
          retryIn = RETRY_FIRST_MS;
          onIdle?.();
        }
      };
    },
    get: () => snapshot.data,
    state: () => snapshot,
    refresh: () => {
      if (listeners.size > 0) reload();
    },
    replace: (data) => set({ data }),
  };
}

const keyed = new Map<string, Synced<unknown>>();
const NOTHING = () => () => {};

/** How many copies nobody reads are kept for a screen that is opened again. */
const RESTING = 40;
/** Their keys, the one left first at the front. */
const resting = new Set<string>();

function rest(key: string): void {
  resting.add(key);
  if (resting.size <= RESTING) return;
  const [oldest] = Array.from(resting);
  resting.delete(oldest);
  keyed.delete(oldest);
}

/**
 * One copy for a screen, shared by every screen asking with the same `key`.
 * The key must name everything `read` depends on; `null` reads nothing.
 * With `keep`, the copy outlives its last reader, so a screen opened again
 * draws at once what it showed before, and reads again behind it.
 */
export function useSynced<T>(
  key: string | null,
  matches: Matcher,
  read: () => Promise<T>,
  initial: T,
  { keep = false }: { keep?: boolean } = {},
): SyncedState<T> & { refetch: () => void } {
  const store = useMemo(() => {
    if (key === null) return null;
    let found = keyed.get(key) as Synced<T> | undefined;
    if (!found) {
      found = syncedStore<T>({
        matches,
        read,
        initial,
        onOpen: () => resting.delete(key),
        onIdle: () => (keep ? rest(key) : keyed.delete(key)),
      });
      keyed.set(key, found as Synced<unknown>);
    }
    return found;
    // The key names everything the read depends on.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key]);
  const empty = useMemo<SyncedState<T>>(() => ({ data: initial, loaded: false, error: null }), [key]); // eslint-disable-line react-hooks/exhaustive-deps
  const state = useSyncExternalStore(store?.subscribe ?? NOTHING, store?.state ?? (() => empty), () => empty);
  const refetch = useCallback(() => store?.refresh(), [store]);
  return useMemo(() => ({ ...state, refetch }), [state, refetch]);
}

/** Matchers for the kinds the server names. */
export const changes = {
  /** A project's tasks or proposals. */
  tasks: (projectId: string): Matcher => (c) => c.kind === 'tasks' && c.key === projectId,
  /** A project's grids, or one of them. */
  grids: (projectId: string, slug?: string): Matcher => (c) =>
    c.kind === 'grids' && c.key === projectId && (slug === undefined || !c.detail || c.detail === slug),
  /** The workflow runs of a project folder, or of every folder. */
  runs: (projectPath?: string): Matcher => (c) => c.kind === 'runs' && (projectPath === undefined || c.key === projectPath),
  /** A project's task types; an install-wide change is every project's. */
  taskTypes: (projectId: string | null | undefined): Matcher => (c) =>
    c.kind === 'taskTypes' && (c.key === '*' || !projectId || c.key === projectId),
  /** Whether tasks are on, for a project or anywhere. */
  tasksSwitch: (projectId?: string | null): Matcher => (c) =>
    c.kind === 'tasksSwitch' && (c.key === '*' || !projectId || c.key === projectId),
  /** The connectors, and which chats have them. */
  connectors: ((c) => c.kind === 'connectors') as Matcher,
  /** The plugins of a provider's accounts. */
  plugins: (provider: string): Matcher => (c) => c.kind === 'plugins' && c.key === provider,
  any: (...matchers: Matcher[]): Matcher => (c) => matchers.some((m) => m(c)),
};
