/**
 * Unsent drafts (text and attachments), stored per chat.
 *
 * The message input used to store both in its own state and lost them in two
 * ways. Leaving the chat tab for the board unmounts the whole chat screen
 * (deliberately, so a board behind the chat costs nothing; app/project/page.tsx),
 * and all of its state went with it. And the open chat is part of the URL, not
 * the screen's state (chat-tab.tsx), so switching chats does NOT unmount it: one
 * input served every chat, and an unsent draft followed the user into the next
 * chat (bw-33qh).
 *
 * So both are stored here, keyed by the chat's id, outside the component
 * lifecycle.
 *
 * The line and the images are kept in different browser stores on purpose.
 * A line fits in localStorage. Images arrive as their own bytes spelled out
 * in text and one screenshot runs to megabytes, so they live in IndexedDB,
 * whose quota is meant for blobs and records of that size.
 */
import {
  type Dispatch,
  type SetStateAction,
  useCallback,
  useEffect,
  useState,
  useSyncExternalStore,
} from 'react';

import type { DraftImage } from '@/workbench/composer-attachments';
import { OLD_UNSENT_IMAGES_DATABASE } from '@/workbench/legacy-names';

/** Where one chat's unsent line is kept, under its own id. */
const LINE = 'workbench.unsent-line.';

/** The order those lines were last written in, oldest first. */
const ORDER = 'workbench.unsent-order';

/**
 * How many chats' lines are kept at once, the oldest written thrown out first.
 *
 * A line they abandoned in a chat they later deleted would otherwise sit in the
 * browser for the life of the machine. Bounded rather than swept against the
 * chats that still exist, and both halves of that are worth writing down. The
 * only list this app is ever handed is one project's, and it leaves out the
 * chats an agent started unless they have asked for them — so a sweep by that list
 * would read every one of those as a chat that has been removed and discard what they
 * wrote in it. And a fuller list means asking the server a second time on every
 * visit to the chat tab, which is the cost `chats-from-outside` pins at one.
 *
 * Fifty is far past the number of conversations anybody has half-written lines
 * in at once, and the line they are typing is by definition the newest, so the cap
 * can never reach the one in front of them.
 */
const KEEP = 50;

const IMAGES = 'workbench-unsent-images';
const TRAYS = new Map<string, DraftImage[]>();

/** One empty tray, so a chat with no images draws the same value every pass. */
const NO_IMAGES: DraftImage[] = [];

function imageStore(): Promise<IDBDatabase | null> {
  if (typeof indexedDB === 'undefined') return Promise.resolve(null);
  return new Promise((resolve) => {
    const request = indexedDB.open(IMAGES, 1);
    request.onupgradeneeded = () => request.result.createObjectStore('drafts');
    request.onerror = () => resolve(null);
    request.onsuccess = () => resolve(request.result);
  });
}

function readFrom(database: IDBDatabase, sessionId: string): Promise<DraftImage[]> {
  return new Promise((resolve) => {
    const request = database.transaction('drafts').objectStore('drafts').get(sessionId);
    request.onerror = () => resolve(NO_IMAGES);
    request.onsuccess = () => resolve(Array.isArray(request.result) ? request.result : NO_IMAGES);
  });
}

/**
 * The database an older build kept unsent images in, or null when there is
 * none. Opening it never creates it: the upgrade that would create it is
 * aborted.
 */
function oldImageStore(): Promise<IDBDatabase | null> {
  if (typeof indexedDB === 'undefined') return Promise.resolve(null);
  return new Promise((resolve) => {
    const request = indexedDB.open(OLD_UNSENT_IMAGES_DATABASE);
    request.onupgradeneeded = () => request.transaction?.abort();
    request.onerror = () => resolve(null);
    request.onsuccess = () => {
      const database = request.result;
      if (database.objectStoreNames.contains('drafts')) resolve(database);
      else {
        database.close();
        resolve(null);
      }
    };
  });
}

/** A chat's unsent images from the older build's database, moved into the current one. */
async function moveOldImages(sessionId: string): Promise<DraftImage[]> {
  const old = await oldImageStore();
  if (!old) return NO_IMAGES;
  const images = await readFrom(old, sessionId);
  if (images.length) {
    await writeImages(sessionId, images);
    old.transaction('drafts', 'readwrite').objectStore('drafts').delete(sessionId);
  }
  old.close();
  return images;
}

async function readImages(sessionId: string): Promise<DraftImage[]> {
  const database = await imageStore();
  if (!database) return TRAYS.get(sessionId) ?? NO_IMAGES;
  const images = await readFrom(database, sessionId);
  return images.length ? images : moveOldImages(sessionId);
}

async function writeImages(sessionId: string, images: DraftImage[]): Promise<void> {
  const database = await imageStore();
  if (!database) return;
  const draftStore = database.transaction('drafts', 'readwrite').objectStore('drafts');
  if (images.length) draftStore.put(images, sessionId);
  else draftStore.delete(sessionId);
}

/** Attach images to a chat that is not the open one, such as a fork about to be opened. */
export async function writeUnsentImages(sessionId: string, images: DraftImage[]): Promise<void> {
  TRAYS.set(sessionId, images);
  await writeImages(sessionId, images);
}

/** The browser's storage, or null where none is available. */
function store(): Storage | null {
  try {
    // No browser at all while the page is being built into a file, and a
    // browser told to allow no storage throws on the getter itself. A line they
    // cannot keep is worth less than a chat that will not draw.
    return typeof localStorage === 'undefined' ? null : localStorage;
  } catch {
    return null;
  }
}

function order(kept: Storage): string[] {
  try {
    const read: unknown = JSON.parse(kept.getItem(ORDER) ?? '[]');
    return Array.isArray(read) ? read.filter((k): k is string => typeof k === 'string') : [];
  } catch {
    return [];
  }
}

/**
 * Moves one chat's line to the newest end, and throws out whatever that pushes
 * past the cap. Runs on every keystroke, so it touches the index and nothing
 * else: the lines themselves are never read here.
 */
function newest(kept: Storage, key: string): void {
  const soFar = order(kept).filter((k) => k !== key);
  soFar.push(key);
  for (const old of soFar.splice(0, Math.max(0, soFar.length - KEEP))) kept.removeItem(old);
  kept.setItem(ORDER, JSON.stringify(soFar));
}

/** Takes one chat out of the index, because it no longer has a line. */
function dropped(kept: Storage, key: string): void {
  kept.setItem(ORDER, JSON.stringify(order(kept).filter((k) => k !== key)));
}

export function rememberUnsentLine(sessionId: string, line: string): void {
  const kept = store();
  if (!kept) return;
  const key = LINE + sessionId;
  if (line) {
    kept.setItem(key, line);
    newest(kept, key);
  } else {
    kept.removeItem(key);
    dropped(kept, key);
  }
}

/**
 * Who is watching each chat's line.
 *
 * This exists because the line is read in more than one place on the screen —
 * the writing area, the file tray, the `/` menu, the Send button — and each of
 * those has to be able to follow it WITHOUT the whole chat screen following it
 * too. A keystroke has to cost the word, not the conversation: the screen that
 * draws the transcript must not redraw because a character was typed into the
 * box below it (bw-zez4).
 */
const WATCHERS = new Map<string, Set<() => void>>();

/** What THIS window has typed into each chat, as it typed it. */
const OURS = new Map<string, string>();

/**
 * The draft text stored for this chat.
 *
 * Two windows can be open on the same conversation, and each is a person
 * writing. So what this window typed is what this window gets back, and the
 * other one's line — written to the same key a moment ago — does not appear
 * under the cursor mid-sentence.
 *
 * But only while the browser still has something stored under that key. The
 * cap above throws the oldest lines out from under everybody, and a store that
 * has been emptied has been emptied; either way the key has been removed, and so is what
 * this window remembers about it. That is the difference between "somebody else
 * wrote here" and "this is no longer kept", and it is the only question asked.
 */
export function readUnsentLine(sessionId: string): string {
  const kept = store();
  // No browser to ask — the page is still a file being built, or this one was
  // told to allow no storage. Then the line lives for as long as the tab does.
  if (!kept) return OURS.get(sessionId) ?? '';
  const stored = kept.getItem(LINE + sessionId);
  const ours = OURS.get(sessionId);
  if (ours !== undefined) {
    if (stored !== null) return ours;
    OURS.delete(sessionId);
  }
  return stored ?? '';
}

/**
 * Writes this chat's line and tells whoever is watching it.
 *
 * Shaped like a `useState` setter, updater and all, because that is how the
 * box has always spoken to it.
 */
export function writeUnsentLine(sessionId: string, next: SetStateAction<string>): void {
  const was = readUnsentLine(sessionId);
  const now = typeof next === 'function' ? next(was) : next;
  if (now === was) return;
  OURS.set(sessionId, now);
  // Written where it CHANGES, never mirrored back from an effect: an effect
  // that writes the state out runs once with the value the screen opened on,
  // and overwrites what was remembered before the effect that reads it has
  // run. That is the fault that lost the user's kind filter on every reload
  // (bw-qdim, chat-right-rail.tsx).
  rememberUnsentLine(sessionId, now);
  for (const told of WATCHERS.get(sessionId) ?? []) told();
}

function watchUnsentLine(sessionId: string, told: () => void): () => void {
  const watching = WATCHERS.get(sessionId) ?? new Set<() => void>();
  WATCHERS.set(sessionId, watching);
  watching.add(told);
  return () => {
    watching.delete(told);
    if (!watching.size) WATCHERS.delete(sessionId);
  };
}

/**
 * The line they have typed into this chat and not sent.
 *
 * Whoever calls this follows every character. Anything that only needs to know
 * whether there is a line at all should ask `useTypedSomething` instead, which
 * follows the answer rather than the text and so redraws twice a message
 * instead of once a key.
 */
export function useUnsentLineText(sessionId: string): string {
  return useSyncExternalStore(
    useCallback((told: () => void) => watchUnsentLine(sessionId, told), [sessionId]),
    () => readUnsentLine(sessionId),
    () => '',
  );
}

/** Whether this chat has anything in its box worth sending. */
export function useTypedSomething(sessionId: string): boolean {
  return useSyncExternalStore(
    useCallback((told: () => void) => watchUnsentLine(sessionId, told), [sessionId]),
    () => readUnsentLine(sessionId).trim() !== '',
    () => false,
  );
}

/** The line, and the way to change it, shaped like `useState`. */
export function useUnsentLine(sessionId: string): [string, Dispatch<SetStateAction<string>>] {
  const line = useUnsentLineText(sessionId);
  const write = useCallback<Dispatch<SetStateAction<string>>>(
    (next) => writeUnsentLine(sessionId, next),
    [sessionId],
  );
  return [line, write];
}

/**
 * The images the user has attached to this chat and not sent, and the way to change
 * them. Gone when the window closes; see the note at the top for why.
 */
export function useUnsentImages(
  sessionId: string,
): [DraftImage[], Dispatch<SetStateAction<DraftImage[]>>] {
  const [tray, setTray] = useState<DraftImage[]>(() => TRAYS.get(sessionId) ?? NO_IMAGES);

  useEffect(() => {
    if (TRAYS.has(sessionId)) {
      setTray(TRAYS.get(sessionId) ?? NO_IMAGES);
      return;
    }
    setTray(NO_IMAGES);
    let current = true;
    void readImages(sessionId).then((images) => {
      if (!current) return;
      const currentTray = TRAYS.get(sessionId);
      if (currentTray) setTray(currentTray);
      else {
        TRAYS.set(sessionId, images);
        setTray(images);
      }
    });
    return () => { current = false; };
  }, [sessionId]);

  const write = useCallback<Dispatch<SetStateAction<DraftImage[]>>>(
    (next) => {
      setTray((was) => {
        const now = typeof next === 'function' ? next(was) : next;
        TRAYS.set(sessionId, now);
        void writeImages(sessionId, now);
        return now;
      });
    },
    [sessionId],
  );

  return [tray, write];
}

/** Clear everything this module stores. Only used by tests. */
export function forgetEveryDraft(): void {
  TRAYS.clear();
  OURS.clear();
  for (const watching of WATCHERS.values()) for (const told of watching) told();
  if (typeof indexedDB !== 'undefined') {
    indexedDB.deleteDatabase(IMAGES);
    indexedDB.deleteDatabase(OLD_UNSENT_IMAGES_DATABASE);
  }
  const kept = store();
  if (!kept) return;
  const gone: string[] = [ORDER];
  for (let i = 0; i < kept.length; i += 1) {
    const key = kept.key(i);
    if (key?.startsWith(LINE)) gone.push(key);
  }
  // Collected first and removed after: taking a key out while walking the store
  // moves every key behind it down one, and the walk then skips the next.
  for (const key of gone) kept.removeItem(key);
}
