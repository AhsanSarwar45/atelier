'use client';

import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';

/**
 * Stick-to-bottom auto-scroll for a scrolling pane.
 *
 * While the user is at the bottom of the pane, new content keeps the pane
 * scrolled to the bottom. As soon as the user scrolls up, auto-scroll stops,
 * and it resumes only when the user scrolls back to the bottom. Earlier, the
 * chat scrolled to the bottom on every transcript change, which pulled the
 * user back down several times a second while reading history (bw-n6yh).
 *
 * Whether the pane is at the bottom is computed from its scroll position
 * (distance from the bottom), not stored as a mode, so it cannot get out of
 * sync with what is on screen.
 *
 * The app also scrolls the pane: to stay at the bottom, and to keep the
 * user's position when older messages are prepended. Those scrolls record
 * their target; a scroll event that lands on the target is ignored. A scroll
 * that lands anywhere else is treated as the user's, which is how dragging
 * the scrollbar (no wheel or key event) is detected.
 *
 * The pane mounts late: a chat renders its "pick a project" line first and
 * the scrolling pane only once it knows which conversation to show. So the
 * hook waits on the node itself (`paneRef`) rather than the first render.
 * Reading a ref in a run-once effect previously left the hook with no
 * listeners at all.
 */

/** Distance from the bottom, in pixels, that still counts as at the bottom. */
export const NEAR = 64;

export interface StickToBottom {
  /**
   * Whether the pane is in the page. Rows that measure it are rendered from
   * then on: rows that are mounted together with it would find no pane, and a
   * virtualizer without one draws nothing.
   */
  mounted: boolean;
  /** Whether the pane is at the bottom, so auto-scroll is on. */
  atBottom: boolean;
  /** Scroll to the bottom and turn auto-scroll back on. */
  toTheEnd: (how?: ScrollBehavior) => void;
  /**
   * Turn auto-scroll off and keep the pane at the position `where` returns,
   * frame after frame, while the rows around it are measured. Returns a
   * function that stops early.
   */
  stand: (where: () => number | undefined) => () => void;
  /** Ref callback for the scrolling pane. */
  paneRef: (node: HTMLElement | null) => void;
  /** Ref callback for the element that contains the rows, so its size changes are observed. */
  contentRef: (node: HTMLElement | null) => void;
}

/** The scrollTop at which the pane is scrolled to the bottom. */
function end(box: HTMLElement): number {
  return box.scrollHeight - box.clientHeight;
}

export function useStickToBottom(pane: React.MutableRefObject<HTMLElement | null>, near = NEAR): StickToBottom {
  const [atBottom, setAtBottom] = useState(true);
  /** The same value, readable from listeners without re-subscribing them. */
  const sticking = useRef(true);
  /** The scrollTop the app last scrolled to, or null once the user has scrolled. */
  const aimed = useRef<number | null>(null);
  /** Whether a smooth scroll is in progress; its scroll events are not the user's. */
  const gliding = useRef(false);
  /** The last scrollTop and bottom position seen. */
  const left = useRef({ top: 0, end: 0 });
  /** The pending animation frame that restores a pinned position, or 0. */
  const standing = useRef(0);
  /** Increments on every pin, so stopping one pin never stops a later one. */
  const stood = useRef(0);
  const [box, setBox] = useState<HTMLElement | null>(null);
  const [content, setContent] = useState<HTMLElement | null>(null);

  const stick = useCallback((now: boolean) => {
    if (sticking.current === now) return;
    sticking.current = now;
    setAtBottom(now);
  }, []);

  const still = useCallback(() => {
    stood.current += 1;
    cancelAnimationFrame(standing.current);
    standing.current = 0;
  }, []);

  const toTheEnd = useCallback(
    (how: ScrollBehavior = 'auto') => {
      const there = pane.current;
      if (!there) return;
      still();
      stick(true);
      const top = end(there);
      aimed.current = top;
      left.current = { top, end: top };
      // Smooth only for the "scroll to bottom" button. Everything else is
      // instant: it happens between two frames, and animating it would move
      // the text while the user is reading it.
      if (how === 'smooth' && typeof there.scrollTo === 'function') {
        gliding.current = true;
        // Turning auto-scroll on hides the "scroll to bottom" button, which
        // makes the pane taller and moves the bottom up. Compute the target
        // after the browser has laid that out, or the scroll targets a
        // position the pane can no longer reach and never completes.
        requestAnimationFrame(() => {
          const there2 = pane.current;
          if (!there2 || !gliding.current) return;
          const now = end(there2);
          aimed.current = now;
          left.current = { top: now, end: now };
          there2.scrollTo({ top: now, behavior: 'smooth' });
        });
      } else {
        there.scrollTop = top;
      }
    },
    [pane, stick, still],
  );

  // Pins the pane to a row rather than the bottom: a search result, the row a
  // chat was last scrolled to, or the row being read when older rows are
  // prepended. Rows render with an estimated height and are measured a frame
  // or two later, so the position is restored until it is stable for three
  // frames, for two seconds at most. Any other scroll (the user, or
  // `toTheEnd`) cancels it.
  const stand = useCallback(
    (where: () => number | undefined) => {
      still();
      const run = stood.current;
      const stop = () => {
        if (stood.current === run) still();
      };
      const there = pane.current;
      if (!there) return stop;
      stick(false);
      aimed.current = null;
      gliding.current = false;
      const until = performance.now() + 2000;
      let steady = 0;
      const put = () => {
        const want = where();
        if (want === undefined) steady = 0;
        else if (Math.abs(there.scrollTop - want) > 0.5) {
          there.scrollTop = want;
          steady = 0;
        } else steady += 1;
        if (steady < 3 && performance.now() <= until) {
          standing.current = requestAnimationFrame(put);
          return;
        }
        standing.current = 0;
        stick(end(there) - there.scrollTop <= near);
      };
      put();
      return stop;
    },
    [pane, stick, still, near],
  );

  const read = useCallback(() => {
    if (!box) return;
    const now = { top: box.scrollTop, end: end(box) };
    // While pinned to a row, scrolls come from the app. The rows around it are
    // still being measured, so reaching the bottom on the way does not mean
    // the user scrolled there; the position after the pin ends decides.
    if (standing.current) {
      left.current = now;
      return;
    }
    // At the target, or at the bottom. A scroll aimed past a bottom that has
    // since moved up ends when the pane runs out of room; waiting for the
    // exact target would leave the smooth scroll unfinished forever.
    const landed =
      (aimed.current !== null && Math.abs(now.top - aimed.current) <= 1) || now.top >= now.end - 1;
    // A smooth scroll fires many scroll events short of its target. None of
    // them are the user's; only arriving ends it.
    if (gliding.current && !landed) return;
    aimed.current = null;
    if (landed) {
      gliding.current = false;
      left.current = now;
      // At the bottom, whether the app or the user scrolled there.
      stick(true);
      // A smooth scroll targets the bottom as it was when it started, and the
      // content keeps growing (streamed text, the "scroll to bottom" button
      // being hidden). Scroll to the current bottom.
      if (sticking.current && now.end - now.top > 1) toTheEnd();
      return;
    }
    // Same scrollTop, different size: the window was resized or content grew.
    // The distance to the bottom changed without the user scrolling, so it
    // must not turn auto-scroll off.
    if (Math.abs(now.top - left.current.top) <= 1 && now.end !== left.current.end) {
      if (sticking.current) {
        toTheEnd();
        return;
      }
      left.current = now;
      return;
    }
    left.current = now;
    stick(now.end - now.top <= near);
  }, [box, near, stick, toTheEnd]);

  // After every render, while auto-scroll is on. Streamed content renders
  // piece by piece, so the pane must be scrolled between layout and paint;
  // scrolling after paint shows the top of the conversation for one frame on
  // every open.
  useLayoutEffect(() => {
    if (box && sticking.current && !gliding.current) toTheEnd();
  });

  // Track the user's scrolling. The browser fires scroll at most once per
  // frame, so no throttling is needed.
  useEffect(() => {
    if (!box) return;
    read();
    /** The user has taken over scrolling; drop any app scroll target. */
    const userScrolled = () => {
      aimed.current = null;
      gliding.current = false;
    };
    // At scrollTop 0 an upward wheel may not scroll until the older page
    // loads, so there is no scroll event. The wheel itself means the user
    // wants history: turning auto-scroll off here stops the layout effect
    // above from scrolling the prepended page back to the bottom.
    const wheeled = (event: WheelEvent) => {
      userScrolled();
      still();
      if (event.deltaY < 0) stick(false);
    };
    const keyed = (event: KeyboardEvent) => {
      userScrolled();
      still();
      if (['ArrowUp', 'PageUp', 'Home'].includes(event.key)) stick(false);
    };
    // A smooth scroll that ended early. Rows measured during it adjust
    // scrollTop, which stops a smooth scroll where it is, short of the
    // bottom. The user asked for the bottom, so continue there.
    const ended = () => {
      if (!gliding.current) return;
      gliding.current = false;
      aimed.current = null;
      if (sticking.current) toTheEnd('smooth');
    };
    // `touchmove`, not `touchstart`, cancels a pin: every touch scroll starts
    // with touchstart, including the tap that requested the pin (bw-ad3r.15).
    // Only a drag means the user wants to scroll elsewhere.
    box.addEventListener('scroll', read, { passive: true });
    box.addEventListener('scrollend', ended, { passive: true });
    box.addEventListener('wheel', wheeled, { passive: true });
    box.addEventListener('touchstart', userScrolled, { passive: true });
    box.addEventListener('touchmove', still, { passive: true });
    box.addEventListener('keydown', keyed);
    return () => {
      box.removeEventListener('scroll', read);
      box.removeEventListener('scrollend', ended);
      box.removeEventListener('wheel', wheeled);
      box.removeEventListener('touchstart', userScrolled);
      box.removeEventListener('touchmove', still);
      box.removeEventListener('keydown', keyed);
    };
  }, [box, stick, read, still, toTheEnd]);

  // Size changes that happen without a render: an image that loads late, the
  // message input growing, the window being resized.
  useEffect(() => {
    if (!box || typeof ResizeObserver !== 'function') return;
    const grew = () => {
      if (sticking.current && !gliding.current) toTheEnd();
    };
    const watch = new ResizeObserver(grew);
    watch.observe(box);
    // Its padding counts as well: that grows when a video plays over the page.
    if (content) watch.observe(content, { box: 'border-box' });
    return () => watch.disconnect();
  }, [box, content, toTheEnd]);

  const paneRef = useCallback(
    (node: HTMLElement | null) => {
      pane.current = node;
      setBox(node);
    },
    [pane],
  );
  const contentRef = useCallback((node: HTMLElement | null) => setContent(node), []);

  return { mounted: box !== null, atBottom, toTheEnd, stand, paneRef, contentRef };
}
