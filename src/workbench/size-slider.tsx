'use client';

/**
 * The size of a brush, set by sliding up and down.
 *
 * The line is thin at the bottom and thick at the top, which tells it from a
 * slider for volume or zoom. While the knob moves, a dot beside it, clear of
 * the finger, has the real size and colour.
 */

import { useEffect, useRef, useState, type KeyboardEvent, type PointerEvent as ReactPointerEvent } from 'react';

/** The knob's diameter, in pixels. */
const KNOB = 26;

/** How long the dot stays once the size stops changing. */
const DOT_MS = 700;

const KEYS: Record<string, number> = { ArrowUp: 5, ArrowRight: 5, ArrowDown: -5, ArrowLeft: -5, PageUp: 20, PageDown: -20, Home: -100, End: 100 };

/** So that white shows on a white image. The line's follows its shape, which a box shadow would not. */
const EDGE = 'shadow-[0_0_0_1px_rgb(0_0_0/0.35),0_1px_4px_rgb(0_0_0/0.4)]';
const LINE_EDGE = '[filter:drop-shadow(0_0_1px_rgb(0_0_0/0.7))]';

export function SizeSlider({ label, level, size, colour, onLevel }: {
  label: string;
  /** From 0 to 100. */
  level: number;
  /** What the level comes to, in screen pixels. */
  size: number;
  /** The brush's colour, or null for one that removes. */
  colour: string | null;
  onLevel: (level: number) => void;
}) {
  const track = useRef<HTMLDivElement>(null);
  /** How far above the knob's middle the pointer took hold of it. Null when nothing holds it. */
  const held = useRef<number | null>(null);
  const [changing, setChanging] = useState(false);

  useEffect(() => {
    if (!changing) return;
    const timer = setInterval(() => { if (held.current === null) setChanging(false); }, DOT_MS);
    return () => clearInterval(timer);
  }, [changing, level]);

  const set = (next: number) => {
    setChanging(true);
    onLevel(Math.round(Math.min(100, Math.max(0, next))));
  };

  /** The level at a height on the screen, and how many pixels one level takes. */
  const levelAt = (y: number) => {
    const box = track.current?.getBoundingClientRect();
    return box && box.height > 0 ? { at: ((box.bottom - y) / box.height) * 100, pixels: box.height / 100 } : null;
  };

  const take = (event: ReactPointerEvent) => {
    if (event.button !== 0 || held.current !== null) return;
    const pressed = levelAt(event.clientY);
    if (!pressed) return;
    event.currentTarget.setPointerCapture?.(event.pointerId);
    // The knob stays where it is when it is taken off its middle. Elsewhere on the line, it comes to the pointer.
    const off = pressed.at - level;
    held.current = Math.abs(off * pressed.pixels) <= KNOB ? off : 0;
    set(pressed.at - held.current);
  };

  const slide = (event: ReactPointerEvent) => {
    const now = held.current === null ? null : levelAt(event.clientY);
    if (now) set(now.at - held.current!);
  };

  const letGo = () => { held.current = null; };

  const onKeyDown = (event: KeyboardEvent) => {
    const by = KEYS[event.key];
    if (by === undefined || event.ctrlKey || event.metaKey || event.altKey) return;
    event.preventDefault();
    set(level + by);
  };

  return (
    <div
      role="slider"
      tabIndex={0}
      aria-label={label}
      aria-orientation="vertical"
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={level}
      aria-valuetext={`${Math.round(size)} pixels`}
      data-testid="markup-size"
      className="group absolute left-3 top-1/2 h-60 max-h-[90%] w-12 -translate-y-1/2 cursor-ns-resize touch-none select-none py-6 outline-none"
      onPointerDown={take}
      onPointerMove={slide}
      onPointerUp={letGo}
      onPointerCancel={letGo}
      onKeyDown={onKeyDown}
    >
      <div ref={track} className="relative h-full">
        <div className={`absolute inset-y-0 left-1/2 w-2.5 -translate-x-1/2 ${LINE_EDGE}`}>
          <div data-testid="markup-size-line" className="size-full rounded-t-full bg-white/80 [clip-path:polygon(0_0,100%_0,60%_100%,40%_100%)]" />
        </div>
        <div
          data-testid="markup-size-knob"
          className={`absolute left-1/2 -translate-x-1/2 translate-y-1/2 rounded-full bg-white group-focus-visible:outline group-focus-visible:outline-2 group-focus-visible:outline-offset-4 group-focus-visible:outline-white ${EDGE}`}
          style={{ width: KNOB, height: KNOB, bottom: `${level}%` }}
        />
        {changing && (
          <div
            aria-hidden
            data-testid="markup-size-shown"
            className={`pointer-events-none absolute left-24 -translate-x-1/2 translate-y-1/2 rounded-full ${colour ? '' : 'border-2 border-white'} ${EDGE}`}
            style={{ width: size, height: size, bottom: `${level}%`, background: colour ?? 'transparent' }}
          />
        )}
      </div>
    </div>
  );
}
