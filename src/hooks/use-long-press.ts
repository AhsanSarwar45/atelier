'use client';

import { useCallback, useEffect, useRef, type PointerEvent as ReactPointerEvent } from 'react';

/** How long a touch must last before it counts as a long press (right-click). */
const LONG_PRESS_MS = 500;

/** How far a finger may move, in pixels, and still be pressing rather than scrolling. */
const STEADY_WITHIN = 10;

export interface LongPress<T> {
  /** Call from the box's `onPointerDown` with what was pressed, or null when nothing here was. */
  press: (event: ReactPointerEvent, on: T | null) => void;
  /** Forget the press, because something else has answered it. */
  letGo: () => void;
  /** Spread onto the same box. */
  handlers: {
    onPointerUp: () => void;
    onPointerCancel: () => void;
    onPointerMove: (event: ReactPointerEvent) => void;
  };
}

/**
 * Keeps the finger that is down from being a tap as well when it is lifted. A
 * browser follows a touch with a mouse press and a click, which would open what
 * was pressed, and take the focus from a menu that the long press has opened.
 */
function ignoreLift(): void {
  const lifted = new AbortController();
  const { signal } = lifted;
  window.addEventListener('touchend', (event) => {
    lifted.abort();
    event.preventDefault();
  }, { capture: true, passive: false, signal });
  window.addEventListener('touchcancel', () => lifted.abort(), { capture: true, signal });
  // A pen may send no touches, and the next one to come is a tap of its own.
  window.addEventListener('pointerdown', (event) => event.isPrimary && lifted.abort(), { capture: true, signal });
}

/**
 * The right-click of a touch screen: a finger that stays where it is. A mouse
 * has its own, and a second finger is a pinch.
 */
export function useLongPress<T>(onLongPress: (at: { x: number; y: number }, on: T) => void): LongPress<T> {
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  /** Where the finger went down, so a scroll can be told from a press. */
  const from = useRef<{ x: number; y: number } | null>(null);
  const latest = useRef(onLongPress);
  latest.current = onLongPress;

  const letGo = useCallback(() => {
    from.current = null;
    if (timer.current === null) return;
    clearTimeout(timer.current);
    timer.current = null;
  }, []);
  useEffect(() => letGo, [letGo]);

  const press = useCallback((event: ReactPointerEvent, on: T | null) => {
    letGo();
    if (event.pointerType === 'mouse' || event.isPrimary === false || on === null) return;
    const at = { x: event.clientX, y: event.clientY };
    from.current = at;
    timer.current = setTimeout(() => {
      timer.current = null;
      ignoreLift();
      latest.current(at, on);
    }, LONG_PRESS_MS);
  }, [letGo]);

  const moved = useCallback((event: ReactPointerEvent) => {
    const start = from.current;
    if (start === null) return;
    if (Math.abs(event.clientX - start.x) + Math.abs(event.clientY - start.y) > STEADY_WITHIN) letGo();
  }, [letGo]);

  return { press, letGo, handlers: { onPointerUp: letGo, onPointerCancel: letGo, onPointerMove: moved } };
}
