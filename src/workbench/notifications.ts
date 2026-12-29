/**
 * What the app has to say to its owner, as the server sees it.
 *
 * The tray used to work this out for itself: it took the live chats from the
 * stream, fetched the project list separately, joined the two manually, and
 * subtracted a record of what had been cleared that it kept in the browser. All
 * three parts of that went wrong at once (bw-altj) — a chat whose project had
 * been deleted drew a row reading "Unknown project" that nothing could remove,
 * and the cleared record lived in the tab, so a phone that discarded the tab
 * brought every dismissed row back.
 *
 * So the server answers the whole question and this asks it. What is left here
 * is when to ask again.
 */
'use client';

import { useCallback, useEffect, useMemo, useRef, useState } from 'react';

import { request } from '@/lib/api';
import { workingAsOne } from '@/workbench/chat-state';
import { useLiveSessions } from '@/workbench/live';
import { useWaiting } from '@/workbench/waiting';

/** One thing the app has to say, as the server hands it over. */
export interface Notification {
  /** The chat this row opens; empty for an item no chat is waiting on. */
  id: string;
  /**
   * What the row is about: the chat's id for its own state, a waiting item's
   * key for a task in review, a proposal, a plan change, a grid draft or an N/A
   * request. One chat can have both, so rows are keyed by this.
   */
  key: string;
  /** The waiting item's key when this row is one (`waiting.ts`), else null. */
  item: string | null;
  /**
   * What to call this chat, settled by the server and never nothing: its
   * title, else its working folder, else the agent's name (server,
   * `notice::naming`). The tray used to draw a raw title and write
   * "Untitled chat" when there was none, which named nothing anybody could
   * act on (bw-altj.7).
   */
  name: string;
  projectId: string;
  /** Always a real project's name: a chat that cannot be named is not a row. */
  projectName: string;
  state: string;
  /** Which kind of notification this is (`notification-kinds.ts`). */
  kind: string;
  /** What this row says, in the user's words rather than a state name. */
  says: string;
  href: string;
  needsAction: boolean;
  /**
   * When this appeared: the moment the chat reached the state being announced,
   * as the server recorded it when it happened (`session_notice.since`).
   *
   * Not worked out here, and deliberately. A row that timed itself from when
   * the page happened to ask would reset every reload, and two tabs open at
   * once would disagree about when the same chat stopped (bw-zvgc).
   */
  at: string;
  /** Only listed, with no device told: a question whose chat has stopped was announced when it was asked. */
  silent: boolean;
}

export async function readNotifications(): Promise<Notification[]> {
  const answer = await request('/api/workbench/notifications');
  if (!answer.ok) throw new Error(`the notifications could not be loaded: ${answer.status}`);
  return (await answer.json()) as Notification[];
}

/**
 * Tell the server these have been read, in the states they were read in; a
 * waiting item is read by its key.
 */
export async function markRead(chats: { id: string; state: string; item?: string | null }[]): Promise<void> {
  const answer = await request('/api/workbench/notifications/read', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ chats }),
  });
  if (!answer.ok) throw new Error(`Couldn't mark notifications as read (${answer.status})`);
}

/**
 * What there is to say right now, and the way to say it has been read.
 *
 * Asked again whenever any chat starts, stops, or moves between working and
 * anything else (`workingAsOne`), which is the only thing that can change the
 * answer, and which the live stream already reports. There is no
 * polling: a tray that asked on a timer would be a second or two behind the
 * chat it is describing, on the one screen where being behind is the whole
 * failure.
 */
export function useNotifications(): {
  notifications: Notification[];
  /**
   * Whether the server has answered yet. Before it has, the empty array below
   * is not "nothing to say", it is "not asked yet" — and anything that treats
   * the two alike reads the first real answer as a whole screenful of news.
   */
  loaded: boolean;
  /** Mark these rows as read: the ones the user was shown. */
  clear: (shown: Notification[]) => Promise<void>;
} {
  const sessions = useLiveSessions();
  const [notifications, setNotifications] = useState<Notification[]>([]);
  const [loaded, setLoaded] = useState(false);

  // What the stream says every chat is doing, as one string. The answer can
  // only change when this does, so this is what a refetch hangs off — not the
  // session array itself, which is a new object on every frame the stream
  // carries, including the ones that say nothing about any state.
  const standing = useMemo(
    () =>
      sessions
        .map((s) => `${s.id}:${workingAsOne(s.state)}`)
        .sort()
        .join(','),
    [sessions],
  );

  const load = useCallback(async () => {
    try {
      setNotifications(await readNotifications());
    } catch {
      // A tray that cannot reach the server says nothing rather than saying
      // something stale. The next change of any chat asks again.
      setNotifications([]);
    } finally {
      setLoaded(true);
    }
  }, []);

  // A task or grid changing can start or end something waiting on the user,
  // which no chat's state says. The app's list of what waits is a synced copy
  // (waiting.ts), so a new list is what asks again here.
  const waiting = useWaiting();

  useEffect(() => {
    void load();
  }, [load, standing, waiting]);

  const clear = useCallback(async (shown: Notification[]) => {
    // Cleared against the states the user was actually shown, not the states
    // as they stand when the request lands: a chat that moved on in between is
    // still unread, which is the safe way to be wrong.
    const seen = shown.map((n) => ({ id: n.id, state: n.state, item: n.item }));
    setNotifications((rows) => rows.filter((row) => !shown.some((one) => one.key === row.key)));
    try {
      await markRead(seen);
    } finally {
      await load();
    }
  }, [load]);

  return { notifications, loaded, clear };
}

/**
 * The chats a device has already been told about in their current state, for
 * as long as this page is open.
 *
 * Deliberately in memory and nowhere else. This used to be kept in
 * `sessionStorage` under `atelier.notification-states`, which made it a fourth
 * private copy of a fact the database now holds, and one that was wiped every
 * time the browser rebuilt the tab (bw-altj). What a device has been told is
 * the server's business — it is the only party that can tell a phone anything
 * with no page open — so all this has to do is not say the same thing twice
 * while a window happens to be up.
 */
export function useAlreadyToldThisPage(): (rows: Notification[]) => Notification[] {
  const told = useRef<Map<string, string> | null>(null);
  return useCallback((rows: Notification[]) => {
    const before = told.current;
    told.current = new Map(rows.map((row) => [row.key, row.state]));
    // The first answer is not news: opening a page is not a chat changing, and
    // a device that announced everything already sitting there on every load
    // would be unusable.
    if (before === null) return [];
    return rows.filter((row) => !row.silent && before.get(row.key) !== row.state);
  }, []);
}
