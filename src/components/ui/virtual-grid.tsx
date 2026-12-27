/**
 * A long grid of cards that scrolls in its own pane and draws only what is
 * near the screen.
 *
 * The cards of one line are one row to `useDrawnRows`, which measures it, so
 * cards may be of any height. A line is known by its first card and the number
 * of columns: a changed card is measured again, and a changed width starts over.
 */
'use client';

import { useCallback, useEffect, useLayoutEffect, useMemo, useState, type ReactNode } from 'react';

import { useDrawnRows, type ListPlace } from '@/hooks/use-drawn-rows';
import { cn } from '@/lib/utils';

/** How far beyond the pane cards are drawn. */
const AHEAD = 500;
/** How many lines before the end the next cards are asked for. */
const EARLY = 3;

interface Line<T> {
  key: string;
  items: T[];
  /** The number of the first item. */
  from: number;
  lead: boolean;
}

function linesOf<T>(items: readonly T[], keyOf: (item: T) => string, columns: number, large: boolean): Line<T>[] {
  const lines: Line<T>[] = [];
  let at = 0;
  if (large && columns > 1 && items.length > 0) {
    // The large card, with two lines of cards beside it where there is room.
    at = columns > 2 ? 1 + (columns - 2) * 2 : 1;
    lines.push({ key: `${columns}+${keyOf(items[0])}`, items: items.slice(0, at), from: 0, lead: true });
  }
  for (; at < items.length; at += columns) {
    lines.push({ key: `${columns}:${keyOf(items[at])}`, items: items.slice(at, at + columns), from: at, lead: false });
  }
  return lines;
}

export function VirtualGrid<T>({ items, itemKey, children, columnWidth, cardHeight, gap = 20, large = false, onEnd, onShown, footer, place, label, className }: {
  items: readonly T[];
  itemKey: (item: T) => string;
  children: (item: T, at: { index: number; large: false | 'alone' | 'beside' }) => ReactNode;
  /** The least width of a card. */
  columnWidth: number;
  /** The usual height of a card of this width, until it is measured. */
  cardHeight: (width: number) => number;
  gap?: number;
  /**
   * The first card takes two columns: `beside` two lines of other cards, or
   * `alone` where two columns are all there are.
   */
  large?: boolean;
  /** The end is near: load more. */
  onEnd?: () => void;
  /** Which items are drawn now. */
  onShown?: (first: number, last: number) => void;
  footer?: ReactNode;
  place?: ListPlace;
  label?: string;
  className?: string;
}) {
  const [box, setBox] = useState<HTMLDivElement | null>(null);
  const [width, setWidth] = useState(0);
  useLayoutEffect(() => {
    if (!box) return;
    const measure = () => setWidth(box.clientWidth);
    measure();
    const sized = new ResizeObserver(measure);
    sized.observe(box);
    return () => sized.disconnect();
  }, [box]);

  const columns = Math.max(1, Math.floor((width + gap) / (columnWidth + gap)));
  const lines = useMemo(() => (width > 0 ? linesOf(items, itemKey, columns, large) : []), [items, itemKey, columns, large, width]);
  const keys = useMemo(() => lines.map((line) => line.key), [lines]);
  const card = cardHeight((width - gap * (columns - 1)) / columns);
  const estimate = useCallback((key: string) => (key.includes('+') ? card * 2 + gap : card), [card, gap]);
  const { rows, height, paneRef, rowRef } = useDrawnRows(keys, { estimate, gap, overscan: AHEAD, place });

  const last = rows.length > 0 ? rows[rows.length - 1].index : -1;
  const nearEnd = last >= 0 && last >= lines.length - EARLY;
  useEffect(() => {
    if (nearEnd) onEnd?.();
  }, [nearEnd, items.length, onEnd]);

  const first = rows.length > 0 ? lines[rows[0].index].from : 0;
  const end = last >= 0 ? lines[last].from + lines[last].items.length : 0;
  useEffect(() => onShown?.(first, end), [first, end, onShown]);

  return (
    <div ref={paneRef} className={cn('min-h-0 flex-1 overflow-y-auto overscroll-contain', className)}>
      <div className="px-4 py-4 sm:px-6">
        <div ref={setBox} aria-label={label} role={label ? 'group' : undefined} className="relative" style={{ height }}>
          {rows.map(({ key, index, top }) => {
            const line = lines[index];
            return (
              <div
                key={key}
                ref={rowRef(key)}
                className="absolute inset-x-0 grid"
                style={{ top, gap, gridTemplateColumns: `repeat(${columns}, minmax(0, 1fr))` }}
              >
                {line.items.map((item, at) => {
                  const lead = line.lead && at === 0 && (columns > 2 ? 'beside' : 'alone');
                  return (
                    <div key={itemKey(item)} className="min-w-0" style={lead ? { gridColumn: 'span 2', gridRow: lead === 'beside' ? 'span 2' : undefined } : undefined}>
                      {children(item, { index: line.from + at, large: lead })}
                    </div>
                  );
                })}
              </div>
            );
          })}
        </div>
        {footer}
      </div>
    </div>
  );
}
