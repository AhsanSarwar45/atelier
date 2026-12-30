/**
 * The long lists of videos and creators.
 *
 * A list outlives its page: opened again it draws at once what it showed, where
 * it was left. While the user reads one, a change updates its cards where they
 * are and never moves them.
 */
'use client';

import { useCallback, useEffect, useMemo, useSyncExternalStore } from 'react';

import type { ListPlace } from '@/hooks/use-drawn-rows';
import { api, type Card, type Creator, type Page, type Query } from '@/sift/api';
import { why } from '@/sift/ask';
import { about } from '@/sift/live';
import { syncedStore, type Synced } from '@/workbench/synced';

/** How many are loaded at a time, and the most one request answers. */
const PAGE = 30;
const MOST = 100;
/** Scrolled further than this, the user is reading. */
const READING = 200;
/** How many lists are kept, and how many of them over a reload. */
const KEPT = 20;
const OVER_RELOAD = 5;
const STORED = 'sift.lists';

export interface Results<T> {
  items: T[];
  total: number;
  /** Among creators, the average reputation. */
  average?: number | null;
  /** Loading more, or why that failed. */
  more: 'idle' | 'loading' | { failed: string };
}

interface Source<T> {
  id: (item: T) => string;
  page: (offset: number, limit: number) => Promise<Page<T> & { average?: number | null }>;
  /** These items as they are now. */
  these: (ids: string[]) => Promise<T[]>;
}

export interface List<T> {
  key: string;
  store: Synced<Results<T> | null>;
  place: ListPlace;
  more: () => void;
  /** Starts at the top with the first page, as when it is opened by name. */
  rewind: () => void;
  shown: (first: number, last: number) => void;
}

const lists = new Map<string, List<unknown>>();

interface Stored {
  key: string;
  top: number;
  count: number;
  heights: [string, number][];
}

/** The user went back, so the list opens where it was left. */
let wentBack = false;
/** The Back whose list is already drawn. */
let drawn: Event | undefined;
/** The router may draw the page while the browser still reports the Back, before the listener below is called. */
const backNow = (): Event | undefined => (window.event?.type === 'popstate' ? window.event : undefined);
/** The places from before a reload, each used once. */
let before: Stored[] = [];
if (typeof window !== 'undefined') {
  window.addEventListener('popstate', (event) => {
    if (event !== drawn) wentBack = true;
  });
  const how = (performance.getEntriesByType('navigation')[0] as PerformanceNavigationTiming | undefined)?.type;
  if (how === 'reload' || how === 'back_forward') {
    wentBack = true;
    try {
      before = JSON.parse(sessionStorage.getItem(STORED) ?? '[]') as Stored[];
    } catch {
      // Nothing usable was stored.
    }
  }
  window.addEventListener('pagehide', () => {
    const places = Array.from(lists).slice(-OVER_RELOAD).flatMap(([key, list]): Stored[] => {
      const count = list.store.get()?.items.length ?? 0;
      return count > 0 ? [{ key, top: list.place.top, count, heights: Array.from(list.place.heights) }] : [];
    });
    try {
      sessionStorage.setItem(STORED, JSON.stringify(places));
    } catch {
      // Without storage the list opens at its top.
    }
  });
}

/** What Back opened is drawn, and only that starts where it was left. */
export function drawnAlready(): void {
  wentBack = false;
  drawn = backNow();
}

/** The user chose a page by name, so it opens at its top. */
export function openedByName(): void {
  wentBack = false;
}

/** `next`, with the objects of `was` where nothing changed, so their cards are not drawn again. */
function keeping<T>(was: T[], next: T[], id: (item: T) => string): T[] {
  const old = new Map(was.map((item) => [id(item), item]));
  return next.map((item) => {
    const same = old.get(id(item));
    return same && JSON.stringify(same) === JSON.stringify(item) ? same : item;
  });
}

function make<T>(key: string, source: Source<T>): List<T> {
  const stored = before.find((one) => one.key === key);
  before = before.filter((one) => one !== stored);
  const place: ListPlace = { top: stored?.top ?? 0, heights: new Map(stored?.heights) };
  let wanted = stored?.count ?? PAGE;
  let seen: [number, number] = [0, PAGE];
  // One request after the other, so that no answer undoes a later one.
  let last: Promise<unknown> = Promise.resolve();
  const inTurn = <R,>(job: () => Promise<R>): Promise<R> => {
    const next = last.then(job, job);
    last = next.catch(() => {});
    return next;
  };

  const first = async (): Promise<Results<T>> => {
    let page = await source.page(0, Math.min(MOST, wanted));
    while (page.items.length < Math.min(wanted, page.total)) {
      const next = await source.page(page.items.length, Math.min(MOST, wanted - page.items.length));
      if (next.items.length === 0) break;
      page = { ...next, items: [...page.items, ...next.items] };
    }
    return { ...page, more: 'idle' };
  };

  const refresh = async (): Promise<Results<T>> => {
    const current = store.get();
    let next: Results<T>;
    if (!current || (place.top <= READING && current.items.length <= PAGE)) {
      if (current) wanted = PAGE;
      const fresh = await first();
      next = { ...fresh, items: keeping(current?.items ?? [], fresh.items, source.id) };
    } else {
      const near = current.items.slice(Math.max(0, seen[0] - 10), seen[1] + 10).slice(0, MOST);
      const fresh = new Map((await source.these(near.map(source.id))).map((item) => [source.id(item), item]));
      const now = store.get() ?? current;
      next = { ...now, items: keeping(now.items, now.items.map((item) => fresh.get(source.id(item)) ?? item), source.id) };
    }
    store.replace(next);
    return next;
  };

  const store: Synced<Results<T> | null> = syncedStore<Results<T> | null>({ matches: about('videos'), read: () => inTurn(refresh), initial: null });

  const more = () => {
    const current = store.get();
    if (!current || current.more === 'loading' || current.items.length >= current.total) return;
    store.replace({ ...current, more: 'loading' });
    void inTurn(async () => {
      const from = (store.get() ?? current).items.length;
      try {
        const page = await source.page(from, PAGE);
        const now = store.get() ?? current;
        const known = new Set(now.items.map(source.id));
        const items = [...now.items, ...page.items.filter((item) => !known.has(source.id(item)))];
        // A page without anything new is the end, whatever the total says.
        store.replace({ ...now, items, total: page.items.length > 0 ? page.total : items.length, more: 'idle' });
      } catch (error) {
        store.replace({ ...(store.get() ?? current), more: { failed: why(error) } });
      }
    });
  };

  return {
    key,
    store,
    place,
    more,
    rewind: () => {
      place.top = 0;
      wanted = PAGE;
      const current = store.get();
      if (current && current.items.length > PAGE) store.replace({ ...current, items: current.items.slice(0, PAGE) });
    },
    shown: (from, to) => {
      seen = [from, to];
    },
  };
}

function useList<T>(key: string, source: Source<T>) {
  const list = useMemo(() => {
    const back = wentBack || backNow();
    let found = lists.get(key) as List<T> | undefined;
    if (found) {
      lists.delete(key);
      if (!back) found.rewind();
    } else {
      if (!back) before = before.filter((one) => one.key !== key);
      found = make(key, source);
    }
    lists.set(key, found as List<unknown>);
    if (lists.size > KEPT) lists.delete(Array.from(lists.keys())[0]);
    return found;
    // The key names everything the source depends on.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key]);
  useEffect(drawnAlready, [key]);
  const state = useSyncExternalStore(list.store.subscribe, list.store.state, list.store.state);
  const refetch = useCallback(() => list.store.refresh(), [list]);
  return { ...state, list, refetch };
}

const keyOf = (query: Query): string => JSON.stringify(Object.entries(query).filter(([, value]) => value !== null && value !== undefined && value !== '').sort());

const videosOf = (query: Query): Source<Card> => ({
  id: (card) => card.id,
  page: (offset, limit) => api.videos({ ...query, offset, limit }),
  these: async (ids) => (ids.length > 0 ? (await api.videos({ ids: ids.join(',') })).items : []),
});

export const useVideos = (query: Query) => useList(`videos${keyOf(query)}`, videosOf(query));

export const useCreators = (query: Query) =>
  useList<Creator>(`creators${keyOf(query)}`, {
    id: (creator) => creator.key,
    page: (offset, limit) => api.creators({ ...query, offset, limit }),
    these: async () => [],
  });

/**
 * Shows a change of one video in every list before the server is asked. Returns
 * how to undo it: what left a list returns to its place.
 */
export function changed(card: Partial<Card> & { id: string }): () => void {
  const back: (() => void)[] = [];
  lists.forEach((list, key) => {
    if (!key.startsWith('videos')) return;
    const { store } = list as List<Card>;
    const current = store.get();
    const at = current?.items.findIndex((item) => item.id === card.id) ?? -1;
    if (!current || at < 0) return;
    const was = current.items[at];
    const leaves = key.includes('"forYou"') && (card.watched || card.rating === -1);
    const put = (items: Card[], total: number) => store.replace({ ...(store.get() ?? current), items, total });
    put(leaves ? current.items.filter((item) => item !== was) : current.items.map((item) => (item === was ? { ...was, ...card } : item)), current.total - (leaves ? 1 : 0));
    back.push(() => {
      const now = store.get();
      if (!now) return;
      const there = now.items.some((item) => item.id === was.id);
      if (there) put(now.items.map((item) => (item.id === was.id ? was : item)), now.total);
      else if (leaves) put([...now.items.slice(0, at), was, ...now.items.slice(at)], now.total + 1);
    });
  });
  return () => back.forEach((undo) => undo());
}

/** The list the user opened a video from, for what comes next. */
let source: string | null = null;
export const openedFrom = (query: Query): void => {
  source = `videos${keyOf(query)}`;
};
/** The scored videos after `id` in that list, and from its start again. */
export function following(id: string, many: number): Card[] | null {
  const items = source ? (lists.get(source) as List<Card> | undefined)?.store.get()?.items : undefined;
  const at = items?.findIndex((item) => item.id === id) ?? -1;
  if (!items || at < 0) return null;
  return [...items.slice(at + 1), ...items.slice(0, at)].filter((item) => item.status === 'scored' && !item.watched).slice(0, many);
}
