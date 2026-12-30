/**
 * What lies along the upper and the lower edge of the window on the page that
 * is open: its bars, a chat's message box. What floats over every page keeps
 * clear of them, without knowing the pages.
 */
'use client';

import { useEffect, useState } from 'react';

const parts = new Set<HTMLElement>();
const listeners = new Set<() => void>();
const tell = () => {
  for (const listener of Array.from(listeners)) listener();
};
let sizes: ResizeObserver | null = null;

/** The `ref` of a part that reaches from one side of the window to the other along an edge. */
export function useWindowEdge(): (part: HTMLElement | null) => void {
  const [part, setPart] = useState<HTMLElement | null>(null);
  useEffect(() => {
    if (!part) return;
    // It is told of a new part as well, once that has its size.
    sizes ??= new ResizeObserver(tell);
    parts.add(part);
    sizes.observe(part);
    return () => {
      parts.delete(part);
      sizes?.unobserve(part);
      // The next page has its own parts by then.
      requestAnimationFrame(tell);
    };
  }, [part]);
  return setPart;
}

/** Calls `listener` when such a part comes, goes or changes its size, until the returned function is called. */
export function onWindowEdges(listener: () => void): () => void {
  listeners.add(listener);
  return () => void listeners.delete(listener);
}

/** Where the free part of what fills the window begins and ends. Its own parts do not count, nor one that is not drawn. */
export function betweenEdges(filling: HTMLElement): { from: number; to: number } {
  const height = filling.offsetHeight;
  let [from, to] = [0, height];
  for (const part of Array.from(parts)) {
    if (filling.contains(part)) continue;
    const { top, bottom } = part.getBoundingClientRect();
    if (bottom === top) continue;
    if (top + bottom < height) from = Math.max(from, bottom);
    else to = Math.min(to, top);
  }
  return { from, to };
}
