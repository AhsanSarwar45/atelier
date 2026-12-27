/** The timeline of a recording: where playback is, what is loaded, and how to go elsewhere. */
'use client';

import { memo, useCallback, useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent, type PointerEvent, type ReactNode } from 'react';

import { ON_BLACK_TONE } from '@/components/ui/media-controls';
import { cn } from '@/lib/utils';

/** The moment of playback, which changes far more often than a page is drawn. */
export interface PlaybackClock {
  subscribe: (listener: () => void) => () => void;
  at: () => number;
  /** Until where the recording is loaded from there on. */
  loaded: () => number;
}

export interface SeekRange {
  start: number;
  end: number;
  tone: 'skipped' | 'shown';
}

/** A single moment worth finding. */
export interface SeekPoint {
  at: number;
  tone: keyof typeof ON_BLACK_TONE;
}

interface SeekBarProps {
  clock: PlaybackClock;
  total: number;
  /** Where sections begin. */
  marks?: number[];
  ranges?: SeekRange[];
  points?: SeekPoint[];
  /** A moment as a screen reader says it. */
  valueText: (at: number) => string;
  /** What the tooltip says about a moment. */
  describe: (at: number) => ReactNode;
  onSeek: (at: number) => void;
  onDrag?: (dragging: boolean) => void;
  className?: string;
}

const STEP = 5;
const PAGE = 30;
const percent = (at: number, total: number): string => `${total > 0 ? Math.min(100, Math.max(0, (at / total) * 100)) : 0}%`;

const Track = memo(function Track({ total, marks, ranges }: { total: number; marks: number[]; ranges: SeekRange[] }) {
  return (
    <>
      {ranges.map(({ start, end, tone }) => (
        <span
          key={`${start}-${end}-${tone}`}
          className={cn('absolute inset-y-0 min-w-0.5', tone === 'skipped' ? 'bg-success' : 'bg-warning')}
          style={{ left: percent(start, total), width: percent(end - start, total) }}
        />
      ))}
      {marks.filter((at) => at > 0 && at < total).map((at) => (
        <span key={at} className="absolute inset-y-0 w-0.5 -translate-x-1/2 bg-black" style={{ left: percent(at, total) }} />
      ))}
    </>
  );
});

const Points = memo(function Points({ total, points }: { total: number; points: SeekPoint[] }) {
  return points.map(({ at, tone }, index) => (
    <span
      key={index}
      data-testid="seek-point"
      className={cn('pointer-events-none absolute size-2 -translate-x-1/2 rounded-full bg-current ring-2 ring-black', ON_BLACK_TONE[tone])}
      style={{ left: percent(at, total) }}
    />
  ));
});

const NONE: never[] = [];

export function SeekBar({ clock, total, marks = NONE, ranges = NONE, points = NONE, valueText, describe, onSeek, onDrag, className }: SeekBarProps) {
  const bar = useRef<HTMLDivElement>(null);
  const played = useRef<HTMLSpanElement>(null);
  const loaded = useRef<HTMLSpanElement>(null);
  const knob = useRef<HTMLSpanElement>(null);
  const label = useRef<HTMLSpanElement>(null);
  const dragged = useRef<number | null>(null);
  const [pointed, setPointed] = useState<number | null>(null);

  // Drawn without React, up to sixty times a second.
  const draw = useCallback(() => {
    if (!bar.current || !played.current || !loaded.current || !knob.current) return;
    const at = dragged.current ?? clock.at();
    played.current.style.width = percent(at, total);
    loaded.current.style.width = percent(clock.loaded(), total);
    knob.current.style.left = percent(at, total);
    const [now, text] = [String(Math.floor(at)), valueText(at)];
    if (bar.current.getAttribute('aria-valuenow') !== now) bar.current.setAttribute('aria-valuenow', now);
    if (bar.current.getAttribute('aria-valuetext') !== text) bar.current.setAttribute('aria-valuetext', text);
  }, [clock, total, valueText]);
  useLayoutEffect(draw, [draw]);
  useEffect(() => clock.subscribe(draw), [clock, draw]);

  // The tooltip stays between the two ends of the bar.
  useLayoutEffect(() => {
    if (pointed === null || !label.current || !bar.current) return;
    const [half, width] = [label.current.offsetWidth / 2, bar.current.offsetWidth];
    label.current.style.left = `${Math.max(half, Math.min(width - half, (pointed / (total || 1)) * width))}px`;
  });

  const momentOf = (event: PointerEvent): number => {
    const box = event.currentTarget.getBoundingClientRect();
    return Math.min(1, Math.max(0, (event.clientX - box.left) / box.width)) * total;
  };
  const drop = (at: number | null) => {
    if (dragged.current === null) return;
    dragged.current = null;
    onDrag?.(false);
    if (at !== null) onSeek(at);
    draw();
  };
  const onKeyDown = (event: KeyboardEvent) => {
    if (event.shiftKey || event.ctrlKey || event.altKey || event.metaKey) return;
    const at = clock.at();
    const to = { ArrowLeft: at - STEP, ArrowDown: at - STEP, ArrowRight: at + STEP, ArrowUp: at + STEP, PageDown: at - PAGE, PageUp: at + PAGE, Home: 0, End: total }[event.key];
    if (to === undefined) return;
    event.preventDefault();
    onSeek(Math.min(total, Math.max(0, to)));
  };

  return (
    <div
      ref={bar}
      role="slider"
      tabIndex={0}
      aria-label="Seek"
      aria-valuemin={0}
      aria-valuemax={Math.floor(total)}
      aria-valuenow={0}
      className={cn('group/seek relative flex h-8 cursor-pointer touch-none select-none items-center rounded-sm focus-visible:outline-2 focus-visible:outline-offset-[-2px] focus-visible:outline-white', className)}
      onKeyDown={onKeyDown}
      onPointerDown={(event) => {
        if (event.button !== 0) return;
        event.currentTarget.setPointerCapture(event.pointerId);
        dragged.current = momentOf(event);
        onDrag?.(true);
        setPointed(dragged.current);
        draw();
      }}
      onPointerMove={(event) => {
        const at = momentOf(event);
        setPointed(at);
        if (dragged.current === null) return;
        dragged.current = at;
        draw();
      }}
      onPointerUp={(event) => {
        drop(momentOf(event));
        if (event.pointerType !== 'mouse') setPointed(null);
      }}
      onPointerCancel={() => {
        drop(null);
        setPointed(null);
      }}
      onPointerLeave={() => dragged.current === null && setPointed(null)}
    >
      <span className="relative h-1 w-full overflow-hidden rounded-full bg-white/25 transition-[height] duration-100 group-hover/seek:h-1.5">
        <span ref={loaded} className="absolute inset-y-0 left-0 bg-white/35" />
        <span ref={played} className="absolute inset-y-0 left-0 bg-white" />
        <Track total={total} marks={marks} ranges={ranges} />
      </span>
      {total > 0 && <Points total={total} points={points} />}
      <span ref={knob} className="pointer-events-none absolute size-3 -translate-x-1/2 rounded-full bg-white shadow" />
      {pointed !== null && (
        <span ref={label} role="tooltip" className="pointer-events-none absolute bottom-full z-10 max-w-[min(20rem,90%)] -translate-x-1/2 truncate rounded-md bg-black/85 px-2 py-1 text-xs text-white">
          {describe(pointed)}
        </span>
      )}
    </div>
  );
}
