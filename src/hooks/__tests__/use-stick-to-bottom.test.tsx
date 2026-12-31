/**
 * Stick-to-bottom auto-scroll for a scrolling pane.
 *
 * The chat used to scroll to the bottom on every transcript change, so the user
 * was pulled back down while reading history (bw-n6yh). Auto-scroll is now on
 * only while the pane is at the bottom. These tests cover: the user scrolls
 * up, the user scrolls back down, the app scrolls to its own target, and the
 * pane mounts after the first render.
 */
import { act, renderHook } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { useStickToBottom } from '../use-stick-to-bottom';

/** How tall the conversation is, and how much of it can be seen at once. */
let tall = 1000;
let seen = 400;
/** Where the pane sits when its end is in view, as things stand. */
const end = () => tall - seen;
const END = 600;

let box: HTMLDivElement;
let at = 0;
/** The chat's pane ref, passed to the hook as the chat passes it. */
let paneRef: { current: HTMLElement | null };
/** Frames the browser has been asked for and has not yet drawn. */
let frames: FrameRequestCallback[] = [];

/** The browser draws the frame it was asked for. */
function frame() {
  const owed = frames;
  frames = [];
  owed.forEach((f) => f(0));
}

/**
 * A pane with a size. jsdom lays nothing out, so every measurement a real pane
 * answers is answered here instead, including scrollTop, which jsdom otherwise
 * keeps at zero.
 */
function pane(): HTMLDivElement {
  const made = document.createElement('div');
  at = 0;
  Object.defineProperty(made, 'scrollHeight', { get: () => tall });
  Object.defineProperty(made, 'clientHeight', { get: () => seen });
  Object.defineProperty(made, 'scrollTop', { get: () => at, set: (to: number) => (at = to) });
  // A pane can only go as far as it can go: asked past its own end, the browser
  // stops at the end and says so when it arrives.
  Object.assign(made, {
    scrollTo: ({ top }: ScrollToOptions) => {
      at = Math.min(Math.max(0, top ?? 0), end());
      made.dispatchEvent(new Event('scroll'));
    },
  });
  document.body.appendChild(made);
  return made;
}

/**
 * The hook, with the pane put on it the way React puts it on: not on the first
 * render, because a chat draws its 'pick a project' line before it has a pane
 * at all.
 */
function watching() {
  const watch = renderHook(() => useStickToBottom(paneRef));
  act(() => watch.result.current.paneRef(box));
  return watch;
}

/** The user scrolls the pane with the mouse wheel. */
function scrolls(to: number) {
  act(() => {
    box.dispatchEvent(new Event('wheel'));
    at = to;
    box.dispatchEvent(new Event('scroll'));
  });
}

beforeEach(() => {
  document.body.innerHTML = '';
  tall = 1000;
  seen = 400;
  frames = [];
  vi.stubGlobal('requestAnimationFrame', (f: FrameRequestCallback) => {
    frames.push(f);
    return frames.length;
  });
  vi.stubGlobal('cancelAnimationFrame', (id: number) => {
    if (id > 0 && id <= frames.length) frames[id - 1] = () => {};
  });
  box = pane();
  paneRef = { current: null };
});

afterEach(() => { vi.unstubAllGlobals(); });

describe('manual transcript scrolling', () => {
  it.each(['wheel', 'keyboard', 'touch'])('keeps a small upward %s movement through a live update', (input) => {
    const { rerender } = watching();
    act(() => {
      if (input === 'wheel') box.dispatchEvent(new WheelEvent('wheel', { deltaY: -12 }));
      if (input === 'keyboard') box.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowUp' }));
      if (input === 'touch') {
        box.dispatchEvent(new Event('touchstart'));
        box.dispatchEvent(new Event('touchmove'));
      }
    });
    act(() => {
      at = END - 12;
      box.dispatchEvent(new Event('scroll'));
    });
    tall += 160;
    rerender();
    expect(at, 'auto-follow overrode manual movement').toBe(END - 12);
  });

  it('keeps a scrollbar drag during position restoration', () => {
    const { result } = watching();
    act(() => { result.current.stand(() => 320); });
    expect(at).toBe(320);
    act(() => {
      at = 255;
      box.dispatchEvent(new Event('scroll'));
    });
    act(frame);
    expect(at, 'restoration undid a scrollbar drag').toBe(255);
  });

  it('continues restoring after a tap and releases the position on a touch drag', () => {
    const { result } = watching();
    let target = 320;
    act(() => { result.current.stand(() => target); });
    box.dispatchEvent(new Event('touchstart'));
    box.dispatchEvent(new Event('touchend'));
    target += 40;
    act(frame);
    expect(at).toBe(360);
    act(() => {
      box.dispatchEvent(new Event('touchstart'));
      box.dispatchEvent(new Event('touchmove'));
      at = 250;
      box.dispatchEvent(new Event('scroll'));
    });
    act(frame);
    expect(at).toBe(250);
  });

  it('resumes following when the user reaches the end again', () => {
    const { rerender } = watching();
    scrolls(150);
    tall += 80;
    rerender();
    expect(at).toBe(150);
    scrolls(end());
    tall += 60;
    seen -= 30;
    rerender();
    expect(at).toBe(end());
  });

  it('lets a wheel interrupt a smooth return to the latest message', () => {
    const { result, rerender } = watching();
    scrolls(200);
    act(() => result.current.toTheEnd('smooth'));
    act(() => {
      box.dispatchEvent(new WheelEvent('wheel', { deltaY: -50 }));
      at = 150;
      box.dispatchEvent(new Event('scroll'));
    });
    act(frame);
    act(() => { box.dispatchEvent(new Event('scrollend')); });
    tall += 100;
    rerender();
    expect(at).toBe(150);
  });

  it('continues following when the wheel moves inside command output', () => {
    const { rerender } = watching();
    const output = document.createElement('div');
    output.style.overflowY = 'auto';
    output.scrollTop = 120;
    box.appendChild(output);
    act(() => output.dispatchEvent(new WheelEvent('wheel', { bubbles: true, deltaY: -30 })));
    tall += 100;
    rerender();
    expect(at).toBe(end());
  });

  it('follows a taller initial page when a measurement moved the pane before the first scroll event', () => {
    const { result } = watching();
    act(() => result.current.toTheEnd());
    act(() => {
      at += 40;
      result.current.onAdjusted(at);
      tall += 350;
      box.dispatchEvent(new Event('scroll'));
    });
    expect(at).toBe(end());
    expect(result.current.atBottom).toBe(true);
  });

  it('continues restoring a linked row through a measurement adjustment', () => {
    const { result } = watching();
    let target = 330;
    act(() => { result.current.stand(() => target); });
    act(() => {
      at += 76;
      result.current.onAdjusted(at);
      box.dispatchEvent(new Event('scroll'));
    });
    target = 420;
    act(frame);
    expect(at).toBe(target);
  });

  it('stays at the end when a touch moves horizontally or toward the end', () => {
    const { rerender } = watching();
    const touch = (type: string, x: number, y: number) => {
      const event = Object.assign(new Event(type), { touches: [{ clientX: x, clientY: y }] });
      act(() => box.dispatchEvent(event));
    };
    touch('touchstart', 50, 50);
    touch('touchmove', 75, 51);
    touch('touchmove', 75, 30);
    tall += 100;
    rerender();
    expect(at).toBe(end());
  });
});

describe('stick-to-bottom auto-scroll', () => {
  it('opens at the bottom with auto-scroll on', () => {
    const { result } = watching();
    expect(at).toBe(END);
    expect(result.current.atBottom).toBe(true);
  });

  it('turns auto-scroll off when the user scrolls up', () => {
    const { result } = watching();
    scrolls(0);
    expect(result.current.atBottom).toBe(false);
  });

  it('turns auto-scroll off on an upward wheel even when the pane cannot scroll yet', () => {
    tall = seen;
    const { result, rerender } = watching();
    expect(at).toBe(0);
    expect(result.current.atBottom).toBe(true);

    act(() => box.dispatchEvent(new WheelEvent('wheel', { deltaY: -120 })));
    expect(result.current.atBottom).toBe(false);

    tall += 400;
    act(() => rerender());
    expect(at).toBe(0);
  });

  it('keeps auto-scroll on while the user is within NEAR of the bottom', () => {
    const { result } = watching();
    scrolls(END - 40);
    expect(result.current.atBottom).toBe(true);
  });

  it('turns auto-scroll back on when the user scrolls to the bottom', () => {
    const { result } = watching();
    scrolls(0);
    expect(result.current.atBottom).toBe(false);
    scrolls(END);
    expect(result.current.atBottom).toBe(true);
  });

  it('ignores a scroll that lands on the app\'s own target', () => {
    const { result } = watching();
    // Auto-scroll between two frames: the app scrolls the pane, and the
    // resulting scroll event is not the user's.
    act(() => {
      result.current.toTheEnd();
      box.dispatchEvent(new Event('scroll'));
    });
    expect(result.current.atBottom).toBe(true);
  });

  it('treats a scroll that lands off the app\'s target as the user\'s', () => {
    const { result } = watching();
    // Dragging the scrollbar: no wheel, no key, nothing but the pane ending up
    // somewhere nobody aimed it.
    act(() => {
      at = 0;
      box.dispatchEvent(new Event('scroll'));
    });
    expect(result.current.atBottom).toBe(false);
  });

  it('toTheEnd scrolls to the bottom and turns auto-scroll back on', () => {
    const { result } = watching();
    scrolls(0);
    expect(result.current.atBottom).toBe(false);
    act(() => result.current.toTheEnd());
    expect(at).toBe(END);
    expect(result.current.atBottom).toBe(true);
  });

  it('a smooth scroll reaches the bottom after the bottom moves up, and auto-scroll continues', () => {
    // The "scroll to bottom" button hides as the smooth scroll starts, so the
    // pane grows taller and the bottom moves up mid-scroll. Targeting the old
    // bottom left the scroll unfinished and auto-scroll stuck off until the
    // user scrolled again (bw-n6yh.10).
    const { result, rerender } = watching();
    scrolls(0);
    act(() => result.current.toTheEnd('smooth'));
    seen += 48;
    act(() => frame());
    expect(at).toBe(end());
    expect(result.current.atBottom).toBe(true);
    // And a word arriving after it is followed, which is what being left
    // gliding took away.
    tall += 100;
    act(() => rerender());
    expect(at).toBe(end());
  });

  it('tracks the user even when the pane mounts after the first render', () => {
    // The whole hook was silently dead this way: a chat has no pane on its
    // first render, and everything here waited on that render alone.
    const { result } = renderHook(() => useStickToBottom(paneRef));
    expect(paneRef.current).toBeNull();
    act(() => result.current.paneRef(box));
    expect(paneRef.current).toBe(box);
    scrolls(0);
    expect(result.current.atBottom).toBe(false);
  });
});
