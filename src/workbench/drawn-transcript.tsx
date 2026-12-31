/**
 * A bounded DOM window over the transcript.
 *
 * Storage hands this component complete forty-item pages. The virtualizer is a
 * separate bound: only rows in or near the viewport are mounted, regardless of
 * how far through history the user has travelled. Approaching the loaded
 * head while scrolling upward asks for exactly one older page.
 */
'use client';

import { memo, useCallback, useImperativeHandle, useLayoutEffect, useMemo, useRef, useState, type SyntheticEvent } from 'react';

import { defaultRangeExtractor, useVirtualizer, type VirtualItem } from '@tanstack/react-virtual';

import type { Mentions } from '@/components/markdown-body';
import { NEAR, scrollsInside, type StickToBottom } from '@/hooks/use-stick-to-bottom';
import { measureList, motionAllowed, revealTranscriptRow } from '@/lib/interaction-motion';
import styles from '@/workbench/chat-motion.module.css';
import { itemKeysFor } from '@/workbench/item-links';
import type { OnLook } from '@/workbench/protocol';
import type { DrawnRow } from '@/workbench/system-messages';
import { SystemMessageLine, TranscriptRow } from '@/workbench/transcript-rows';

/** Two ordinary screens of complete transcript items per storage request. */
export const SCREENFUL = 40;
/** Rows just outside the viewport, mounted before they are seen. */
export const OVERSCAN = 8;

/** The rows of a chat whose control the user has used, by key. */
type UsedRows = Set<string>;

/**
 * Refresh untouched controls on a new snapshot. Once the user interacts,
 * preserve their input and any pending sign-in across reconnects.
 */
export function useUsedControls(sessionId: string | null, snapshotSeq: number | null): { used: UsedRows; snapshot: number | null } {
  const kept = useRef({ sessionId, used: new Set<string>(), snapshot: snapshotSeq });
  if (kept.current.sessionId !== sessionId) kept.current = { sessionId, used: new Set(), snapshot: snapshotSeq };
  if (kept.current.used.size === 0) kept.current.snapshot = snapshotSeq;
  return kept.current;
}

interface DrawnTranscriptProps {
  rows: DrawnRow[];
  loadedItems: number;
  primaryItems?: number;
  sessionId: string;
  snapshot?: number | null;
  mentions: Mentions;
  onLook: OnLook;
  pane: React.RefObject<HTMLElement | null>;
  atBottom?: boolean;
  onOlder?: (() => Promise<{ added: number; hasOlder: boolean }>) | null;
  /** An item to open the chat at, from a link or a search, named as a link names it. */
  target?: string | null;
  /** Told once the chat has gone to `target`, or found it is not there. */
  onArrived?: () => void;
  /** What moves the pane: to the end, or onto a row. */
  toTheEnd: StickToBottom['toTheEnd'];
  stand: StickToBottom['stand'];
  onAdjusted?: StickToBottom['onAdjusted'];
  /** Update the virtual range after a layout correction outside the transcript. */
  syncPane?: React.Ref<() => void>;
  /** These rows stay mounted out of view. */
  used: UsedRows;
}

const rowKey = (row: DrawnRow): string => row.row === 'machine'
  ? `machine:${row.id}`
  : `${row.item.kind}:${row.item.id}`;

/** The keys of the items a row draws: its own, or each notice folded into it. */
const itemKeys = (row: DrawnRow): string[] => row.row === 'machine'
  ? row.lines.flatMap((line) => itemKeysFor(line.linkId))
  : [rowKey(row)];

/** A row, and how far below the top of the pane it sits. */
interface Place {
  key: string;
  at: number;
}

/**
 * Where each chat was left, for as long as the page lives: the row at the top
 * of the pane. A chat left watching its end has no place, and nor does one
 * never opened — both open at the end.
 */
const places = new Map<string, Place>();

/**
 * The row heights each chat's rows were measured at, kept with its place. A
 * chat opened again is drawn at its real heights from the first frame, rather
 * than at guesses measured over the next few — each of which would move the
 * row it opens on.
 */
const heights = new Map<string, VirtualItem[]>();

/**
 * The topmost row that begins at or below the top of the pane: the first row
 * the user can see a whole line of, and so the one to keep in place.
 * Chosen by where it is and not by where it comes in the document — the
 * virtualiser reuses its rows, so the order they are written in is not the
 * order they are read in.
 *
 * How far below the top is worked out from the row's own place in the
 * conversation, which each row carries, less where the pane stands. The browser
 * would answer the same question with two rectangles, but that answer only
 * makes sense while it is read together with the pane's present position — and
 * the putting back happens frames later, when that position has moved on.
 */
function readingRow(box: HTMLElement): Place | null {
  let found: Place | null = null;
  for (const row of box.querySelectorAll<HTMLElement>('[data-transcript-key]')) {
    const key = row.dataset.transcriptKey;
    const start = Number(row.dataset.start);
    if (!key || !Number.isFinite(start)) continue;
    const at = start - box.scrollTop;
    if (at < -0.5) continue;
    if (!found || at < found.at) found = { key, at };
  }
  return found;
}

/** Loading a parent can hide its previously orphaned child. In that case
 * the virtualizer's top key no longer exists. Keep the next visible row. */
function survivingRow(box: HTMLElement, rows: DrawnRow[]): Place | null {
  const keys = new Set(rows.map(rowKey));
  const top = box.scrollTop;
  let first: Place | null = null;
  let next: Place | null = null;
  for (const node of box.querySelectorAll<HTMLElement>('[data-transcript-key]')) {
    const key = node.dataset.transcriptKey!;
    const at = Number(node.dataset.start) - top;
    if (at <= 0) {
      if (!first || at > first.at) first = { key, at };
    } else if (at < box.clientHeight && keys.has(key) && (!next || at < next.at)) {
      next = { key, at };
    }
  }
  return first && !keys.has(first.key) ? next : null;
}

/**
 * The conversation, drawn.
 *
 * Remembered against its props, because the component that renders it also
 * holds the line being typed: without this, every character the manager types
 * redrew the whole transcript — the virtualiser measured its rows again and
 * every visible message was rebuilt — before the character itself could be
 * drawn. Typing cost the conversation rather than the word (bw-zez4).
 *
 * Every prop it is given is already stable across a keystroke: `rows` and
 * `mentions` are memoised by the parent, `pane` is a ref, `onLook` and
 * `onOlder` are stable callbacks, and the rest are numbers and strings.
 */
export const DrawnTranscript = memo(function DrawnTranscript({
  rows,
  loadedItems,
  primaryItems = loadedItems,
  sessionId,
  mentions,
  onLook,
  pane,
  atBottom = false,
  onOlder = null,
  target = null,
  onArrived,
  toTheEnd,
  stand,
  onAdjusted,
  syncPane,
  snapshot,
  used,
}: DrawnTranscriptProps) {
  const loading = useRef(false);
  const historyRequest = useRef(0);
  const [loadingOlder, setLoadingOlder] = useState(false);
  const lastTop = useRef(0);
  /** A page has been asked for and the rows it adds have not arrived yet. */
  const awaiting = useRef(false);
  /** Stops anchoring the scroll position to a row, when this chat is closed. */
  const stopStanding = useRef<() => void>(() => {});
  /** The timer that decides a page is slow enough to be worth announcing. */
  const announcing = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const previousSession = useRef(sessionId);
  const previousSnapshot = useRef(snapshot);
  /** The newest row list, for the settling below to find its anchor in. */
  const latest = useRef(rows);
  const groupKeys = useRef(new Map<string, string>());
  const previousHead = latest.current[0];
  const sameChat = previousSession.current === sessionId;
  const changedHead = sameChat && previousHead && rows[0] && rowKey(previousHead) !== rowKey(rows[0]);
  // An older page can extend the first group of notices. The oldest ID
  // changes, but the same group should remain open.
  const keys = useMemo(() => {
    if (!sameChat) return new Map<string, string>();
    const previous = groupKeys.current;
    if (!changedHead || previousHead.row !== 'machine') return previous;
    const link = previousHead.lines[0]!.linkId;
    const joined = rows.find(row => row.row === 'machine' && row.id !== previousHead.id &&
      row.lines.some(line => line.linkId === link));
    if (!joined) return previous;
    const oldKey = rowKey(previousHead);
    return new Map(previous).set(rowKey(joined), previous.get(oldKey) ?? oldKey);
  }, [sameChat, changedHead, previousHead, rows]);
  const getItemKey = useCallback((index: number) => {
    const key = rowKey(rows[index]!);
    return keys.get(key) ?? key;
  }, [keys, rows]);
  const fallback = changedHead && pane.current && keys === groupKeys.current ? survivingRow(pane.current, rows) : null;

  const adjust = (box: HTMLElement, top: number) => {
    box.scrollTop = top;
    // A measurement correction is not a request for another page.
    lastTop.current = box.scrollTop;
    onAdjusted?.(box.scrollTop);
  };

  const virtual = useVirtualizer({
    count: rows.length,
    getScrollElement: () => pane.current,
    estimateSize: (index) => {
      const row = rows[index];
      if (row?.row === 'other' && row.item.kind === 'message') {
        // A short line occupies about the same space as a notice. Treating
        // those as paragraphs overestimates whole pages of short replies.
        const { text, images } = row.item;
        if (images.length || text.length > 32 || text.includes('\n')) return 112;
      }
      if (row?.row === 'other' && (row.item.kind === 'question' || row.item.kind === 'plan')) return 180;
      return 52;
    },
    getItemKey,
    // Resolve the visible key before rendering the new range. Restoring the
    // offset after mounting a different range would discard open widgets.
    anchorTo: 'end',
    // Only useStickToBottom knows whether to follow the end of the whole
    // pane, including the status and padding below the virtual rows.
    scrollEndThreshold: -1,
    scrollToFn: (offset, { adjustments = 0 }, instance) => {
      const box = instance.scrollElement;
      if (!box) return;
      adjust(box, offset + adjustments);
    },
    overscan: OVERSCAN,
    rangeExtractor: (range) => {
      // Avoid parsing a screen of offscreen Markdown while following the
      // newest reply. Restore the full buffer as soon as the reader scrolls.
      const following = atBottom && !target && range.endIndex === range.count - 1;
      const seen = defaultRangeExtractor(following ? { ...range, overscan: 2 } : range);
      if (!used.size) return seen;
      const kept = rows.flatMap((row, index) => (used.has(rowKey(row)) ? index : []));
      return [...new Set([...seen, ...kept])].sort((a, b) => a - b);
    },
    initialMeasurementsCache: heights.get(sessionId),
  });

  // Correct estimates above the viewport in both scroll directions. Once
  // measured, a row spanning the top can grow below the line being read.
  virtual.shouldAdjustScrollPositionOnItemSizeChange = (item, _delta, instance) => {
    const top = instance.scrollOffset ?? 0;
    return instance.itemSizeCache.has(item.key) ? item.end <= top : item.start < top;
  };

  // Match the virtualizer's keyed prepend: select the new range before
  // drawing its children, then move the pane once its spacer has grown.
  if (fallback) {
    virtual.getTotalSize();
    const index = rows.findIndex(row => rowKey(row) === fallback.key);
    virtual.scrollOffset = Math.max(0, virtual.measurementsCache[index]!.start - fallback.at);
  }

  // A new tail can mount a render later when the pane follows the end.
  // Ignore initial snapshots, earlier pages and remounts after scrolling.
  const arrivals = useRef(new Map<string, number>());
  const followingAppend = useRef(false);
  useLayoutEffect(() => {
    historyRequest.current++;
    awaiting.current = false;
    loading.current = false;
    clearTimeout(announcing.current);
    setLoadingOlder(false);
  }, [sessionId, snapshot]);

  useLayoutEffect(() => {
    const pending = arrivals.current;
    const previous = latest.current;
    if (!sameChat || snapshot !== previousSnapshot.current) {
      previousSnapshot.current = snapshot;
      followingAppend.current = false;
      return pending.clear();
    }
    let move: ReturnType<typeof measureList>;
    if (rows.length > previous.length && motionAllowed()) {
      const tail = previous.at(-1);
      let start = rows.length;
      while (start && (!tail || rowKey(rows[start - 1]!) !== rowKey(tail))) start--;
      if ((!tail || start) && start < rows.length) {
        const until = performance.now() + 800;
        for (let i = start; i < rows.length; i++) pending.set(rowKey(rows[i]!), until);
        if (atBottom && !target) move = measureList(pane.current, 'data-transcript-key', new Set(pending.keys()));
      }
    }
    if (!pending.size) return;
    const now = performance.now();
    const mounted: { node: Element; outgoing: boolean }[] = [];
    for (const [key, until] of pending) if (until < now) pending.delete(key);
    for (const item of virtual.getVirtualItems()) {
      const row = rows[item.index]!;
      const key = rowKey(row);
      if (!pending.has(key)) continue;
      const node = virtual.elementsCache.get(item.key);
      if (!node?.firstElementChild) continue;
      pending.delete(key);
      // While scrolling, the virtualizer can defer measurement until the
      // next ResizeObserver delivery. A fast reply must use its real height
      // before we calculate how far the preceding rows moved.
      if (atBottom && !target && node instanceof HTMLElement) {
        const size = node.offsetHeight;
        if (size && size !== item.size) virtual.resizeItem(item.index, size);
        followingAppend.current = true;
      }
      const outgoing = row.row === 'other' && row.item.kind === 'message' && row.item.role === 'user';
      if (outgoing && node.getElementsByClassName(styles.sent!).length) continue;
      mounted.push({ node, outgoing });
    }
    // The parent follows the end after this layout effect. Let the
    // virtualizer replace its estimates and the composer resize before
    // animating the displacement. Never write a scroll position here.
    const play = () => {
      if (!pane.current) return;
      const shift = move?.('transcript-shift');
      for (const { node, outgoing } of mounted) revealTranscriptRow(node, outgoing, shift);
    };
    if (move) queueMicrotask(play);
    else play();
  });

  useLayoutEffect(() => {
    latest.current = rows;
    groupKeys.current = keys;
    if (fallback && pane.current && virtual.scrollOffset !== null) adjust(pane.current, virtual.scrollOffset);
  });

  if (previousSession.current !== sessionId) {
    previousSession.current = sessionId;
    lastTop.current = 0;
  }

  /**
   * Where a row starts, straight out of the virtualiser's measurements —
   * `getOffsetForIndex` answers a different question, rounding its answer to
   * somewhere the pane could sensibly be put. `getTotalSize` is what brings
   * those measurements up to date.
   */
  const startOf = (key: string): number | undefined => {
    virtual.getTotalSize();
    const index = latest.current.findIndex((row) => rowKey(row) === key);
    return index < 0 ? undefined : virtual.measurementsCache[index]?.start;
  };

  /** Holds a row where it is, while the rows around it are measured. */
  const standOn = (place: Place) => {
    stopStanding.current();
    stopStanding.current = stand(() => {
      const start = startOf(place.key);
      if (start === undefined) return undefined;
      // A whole position, not a distance from wherever the pane is now, so
      // asking twice leaves them in the same place. Written down as where the
      // pane last was, so the move is not read as them travelling upward,
      // which would ask for another page.
      lastTop.current = start - place.at;
      return lastTop.current;
    });
  };
  // Laid out, so it is stopped before the next chat's first place is taken.
  useLayoutEffect(
    () => () => {
      stopStanding.current();
      // Only measured rows are safe to reuse. Saving estimates as measurements
      // would defer their first real measurement until after the switch.
      heights.set(sessionId, virtual.takeSnapshot());
    },
    // One chat's for its whole life, like the virtualiser it reads.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [],
  );

  // A page may add items without adding visible rows when notices fold
  // together. Keep the request guard separate from scroll positioning.
  useLayoutEffect(() => {
    awaiting.current = false;
  }, [loadedItems]);

  // Loading is caused only by the user travelling or wheeling upward.
  // A page already at scrollTop 0 cannot emit upward scroll movement, so its
  // wheel intent is the only signal available. Merely opening or laying out a
  // short page still never walks history automatically.
  useLayoutEffect(() => {
    const box = pane.current;
    if (!box) return;
    lastTop.current = box.scrollTop;
    const requestOlder = (now: number) => {
      // Keep the gesture consumed until the page it asked for has arrived. A
      // fast local response can finish before the browser emits the scroll
      // event paired with the same wheel input; without this guard that one
      // gesture asks for two pages.
      if (now > box.clientHeight || !onOlder || loading.current || awaiting.current) return;
      loading.current = true;
      const request = ++historyRequest.current;
      awaiting.current = true;
      // The notice waits, and usually never comes. A page arrives in a few tens
      // of milliseconds, and saying so every time turned scrolling back through
      // a long chat into a banner blinking on and off at every flick — which
      // read as a 'load more' control interrupting what is meant to be one
      // continuous transcript (bw-ad3r.14). It is worth showing only when the
      // wait is long enough that silence would look like nothing happening.
      clearTimeout(announcing.current);
      announcing.current = setTimeout(() => setLoadingOlder(true), 450);
      void onOlder()
        .then(({ added }) => {
          // A cursor that failed or is spent must not leave the chat waiting on
          // an unrelated live row. A page that did arrive releases this in the
          // layout effect above, once React has committed the rows it added.
          if (request === historyRequest.current && added === 0) awaiting.current = false;
        })
        .catch(() => {
          if (request === historyRequest.current) awaiting.current = false;
        })
        .finally(() => {
          if (request !== historyRequest.current) return;
          clearTimeout(announcing.current);
          loading.current = false;
          setLoadingOlder(false);
        });
    };
    const scrolled = () => {
      const now = box.scrollTop;
      const upward = now < lastTop.current - 1;
      lastTop.current = now;
      if (upward) requestOlder(now);
    };
    const wheeled = (event: WheelEvent) => {
      if (event.deltaY < 0 && !event.ctrlKey && !scrollsInside(box, event.target, event.deltaY)) {
        requestOlder(box.scrollTop);
      }
    };
    box.addEventListener('scroll', scrolled, { passive: true });
    box.addEventListener('wheel', wheeled, { passive: true });
    return () => {
      box.removeEventListener('scroll', scrolled);
      box.removeEventListener('wheel', wheeled);
      clearTimeout(announcing.current);
    };
  }, [sessionId, pane, onOlder]);

  // Where the user leaves the chat is where it opens next time: the row they
  // is reading, or nowhere while they are watching the end. Laid out before the
  // next chat's first scroll, so this one never writes down that chat's place.
  useLayoutEffect(() => {
    const box = pane.current;
    if (!box) return;
    const keep = () => {
      // Hidden behind the diff, the pane has no height and no place in it.
      if (box.clientHeight === 0) return;
      const place = box.scrollHeight - box.clientHeight - box.scrollTop <= NEAR ? null : readingRow(box);
      if (place) places.set(sessionId, place);
      else places.delete(sessionId);
    };
    box.addEventListener('scroll', keep, { passive: true });
    return () => box.removeEventListener('scroll', keep);
  }, [sessionId, pane]);

  // Only an explicit search can fetch pages to find a row. Restore the
  // saved position when that row is still loaded, otherwise open at the end.
  const [left, setLeft] = useState(() => {
    const saved = places.get(sessionId);
    return saved && rows.some(row => rowKey(row) === saved.key) ? saved : null;
  });
  const goal = useMemo(
    () => (target ? { keys: itemKeysFor(target), at: null } : left && { keys: [left.key], at: left.at }),
    [target, left],
  );
  const [found, setFound] = useState<string | null>(null);
  const [seek, setSeek] = useState<'looking' | 'found' | 'missing' | null>(null);
  const seeking = useRef<{ goal: NonNullable<typeof goal>; busy: boolean; done: boolean } | null>(null);
  const [pages, setPages] = useState(0);
  const [, refreshRange] = useState(0);
  const opening = useRef(true);
  const height = virtual.getTotalSize();

  // Scroll events arrive after layout. Measurements in this frame must
  // already use the corrected position, even during a wheel gesture.
  const syncRange = useCallback(() => {
    const box = pane.current;
    if (!box) return false;
    lastTop.current = box.scrollTop;
    if (box.scrollTop === virtual.scrollOffset) return false;
    virtual.scrollOffset = box.scrollTop;
    refreshRange(n => n + 1);
    return true;
  }, [pane, virtual]);
  useImperativeHandle(syncPane, () => syncRange, [syncRange]);

  // Commit the measured spacer before following a newly appended tail.
  useLayoutEffect(() => {
    if (!followingAppend.current) return;
    if (atBottom && !target && height !== virtual.getTotalSize()) {
      refreshRange(n => n + 1);
      return;
    }
    followingAppend.current = false;
    if (atBottom && !target) {
      toTheEnd();
      syncRange();
    }
  }, [rows, atBottom, target, height, virtual, toTheEnd, syncRange]);

  // The first rows can be taller than the spacer that React just committed.
  // Finish the opening layout with the measured spacer before handing
  // control to ordinary scrolling. Search and saved positions own their
  // own restoration from the first commit.
  useLayoutEffect(() => {
    if (!opening.current) return;
    opening.current = false;
    if (goal?.at == null) {
      toTheEnd();
      const moved = syncRange();
      opening.current = !goal && (moved || height !== virtual.getTotalSize());
    }
  });

  useLayoutEffect(() => {
    if (!goal) {
      seeking.current = null;
      return;
    }
    if (seeking.current?.goal !== goal) {
      seeking.current = { goal, busy: false, done: false };
      setSeek('looking');
    }
    const state = seeking.current;
    if (state.done || state.busy) return;
    const arrive = (how: 'found' | 'missing') => {
      state.done = true;
      setSeek(how);
      setLeft(null);
      if (goal.at === null) onArrived?.();
      // The row it was left on has been removed, so it opens where any other chat does.
      else if (how === 'missing') toTheEnd();
    };
    const row = rows.find((one) => goal.keys.includes(rowKey(one)) || itemKeys(one).some((key) => goal.keys.includes(key)));
    if (row) {
      const key = rowKey(row);
      // A search's message is put a third of the way down, where the eye
      // starts reading, and marked for a moment.
      const place = { key, at: goal.at ?? Math.round((pane.current?.clientHeight ?? 0) / 3) };
      places.set(sessionId, place);
      standOn(place);
      syncRange();
      if (goal.at === null) {
        setFound(key);
        setTimeout(() => setFound((now) => (now === key ? null : now)), 6000);
      }
      arrive('found');
      return;
    }
    if (!onOlder) return;
    state.busy = true;
    void onOlder()
      .then(({ added, hasOlder }) => {
        state.busy = false;
        if (!added && !hasOlder) {
          arrive('missing');
          return;
        }
        // Look again: the rows this page added were drawn while it was still
        // marked busy, and a page already on its way added none of its own.
        setTimeout(() => seeking.current === state && setPages((n) => n + 1), added ? 0 : 60);
      })
      .catch(() => {
        state.busy = false;
        arrive('missing');
      });
    // `standOn`, `toTheEnd` and `onArrived` are read, not waited on.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [goal, rows, onOlder, pages]);

  const draw = (row: DrawnRow) => row.row === 'machine' ? (
    <SystemMessageLine row={row} />
  ) : (
    <TranscriptRow item={row.item} sessionId={sessionId} mentions={mentions} onLook={onLook} />
  );

  return (
    <div
      data-testid="virtual-transcript"
      data-total-items={rows.length}
      data-loaded-items={loadedItems}
      data-primary-items={primaryItems}
      data-mounted-items={virtual.getVirtualItems().length}
      data-can-load-older={Boolean(onOlder)}
      data-seek={seek ?? undefined}
      className="relative w-full overflow-y-clip"
      style={{ height: `${height}px` }}
    >
      {loadingOlder && (
        <div
          data-testid="older-loading"
          role="status"
          aria-live="polite"
          className="pointer-events-none absolute left-0 right-0 top-1 z-10 text-center text-xs text-muted-foreground"
        >
          Loading earlier messages…
        </div>
      )}
      {virtual.getVirtualItems().map((item) => {
        const row = rows[item.index]!;
        // Also heard from the dialogs a control opens, which are its children to React.
        const touched = (event: SyntheticEvent<HTMLElement>) => {
          if (event.currentTarget.querySelector('[data-control]')) used.add(rowKey(row));
        };
        return (
          <div
            key={item.key}
            ref={virtual.measureElement}
            data-index={item.index}
            data-start={item.start}
            data-transcript-key={rowKey(row)}
            data-found={found === rowKey(row) || undefined}
            onPointerDownCapture={touched}
            onFocusCapture={touched}
            className="absolute left-0 top-0 w-full pb-3 transition-colors data-[found]:rounded-md data-[found]:bg-amber-400/10 data-[found]:ring-1 data-[found]:ring-amber-400/40"
            style={{ transform: `translateY(${item.start}px)` }}
          >
            {draw(row)}
          </div>
        );
      })}
    </div>
  );
});
