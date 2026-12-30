'use client';

import { useLayoutEffect, useRef } from 'react';

export function motionAllowed() {
  return !document.hidden && !window.matchMedia?.('(prefers-reduced-motion: reduce)').matches;
}

const playing = new WeakMap<Element, Animation>();

/** Only interrupt our own feedback. Keep the DOM in its final state so
 * cancellation and reduced motion leave controls immediately usable. */
export function animateAction(
  node: Element | null | undefined, action: string, frames: Keyframe[], duration = 280,
) {
  if (!node?.animate || !motionAllowed()) return;
  playing.get(node)?.cancel();
  const animation = node.animate(frames, {
    id: `atelier-${action}`, duration, easing: 'cubic-bezier(.2,.75,.2,1)',
  });
  playing.set(node, animation);
  animation.onfinish = animation.oncancel = () => {
    if (playing.get(node) === animation) playing.delete(node);
  };
  return animation;
}

/** Run only on a change to the same item, never the initial render. */
export function useMotionChange<T>(id: string, value: T, changed: (previous: T) => void) {
  const last = useRef({ id, value });
  useLayoutEffect(() => {
    const previous = last.current;
    last.current = { id, value };
    if (previous.id === id && !Object.is(previous.value, value) && motionAllowed()) changed(previous.value);
  }, [id, value, changed]);
}

export function reveal(node: Element | null | undefined, action: string, x = 0, y = 12) {
  return animateAction(node, action, [
    { opacity: .24, translate: `${x}px ${y}px` },
    { opacity: 1, translate: '0 0' },
  ]);
}

export function accent(node: Element | null | undefined, action: string) {
  return animateAction(node, action, [
    { opacity: .4, scale: '.62' },
    { opacity: 1, scale: '1.18', offset: .55 },
    { scale: '1' },
  ], 310);
}

/** Capture a small, soon-to-be removed tile or row while it still has a
 * position. Show the outgoing copy only once the action succeeds. */
export function prepareExit(node: HTMLElement | null | undefined, action: string, frames: Keyframe[]) {
  if (!node?.animate || !motionAllowed()) return;
  const { left, top, width, height } = node.getBoundingClientRect();
  if (!width || !height || top + height < 0 || top > window.innerHeight) return;
  const copy = node.cloneNode(true) as HTMLElement;
  copy.inert = true;
  copy.setAttribute('aria-hidden', 'true');
  for (const element of [copy, ...copy.querySelectorAll('[id], [data-testid]')]) {
    element.removeAttribute('id');
    element.removeAttribute('data-testid');
  }
  Object.assign(copy.style, {
    position: 'fixed', margin: '0', inset: 'auto', pointerEvents: 'none', zIndex: '49',
    left: left + 'px', top: top + 'px', width: width + 'px', height: height + 'px',
  });
  return () => {
    if (!motionAllowed()) return;
    document.body.appendChild(copy);
    const animation = animateAction(copy, action, frames, 220);
    if (animation) {
      animation.addEventListener('finish', () => copy.remove(), { once: true });
      animation.addEventListener('cancel', () => copy.remove(), { once: true });
    } else copy.remove();
  };
}

/** Measure only around an explicit move. Read every position before
 * starting animations so the browser can lay out the list once. */
export function measureList(parent: HTMLElement | null, attribute: string) {
  if (!parent || !motionAllowed()) return;
  const positions = () => Array.from(parent.querySelectorAll<HTMLElement>(`[${attribute}]`),
    node => ({ key: node.getAttribute(attribute)!, node, box: node.getBoundingClientRect() }));
  const before = new Map(positions().map(({ key, box }) => [key, box]));
  return (action: string) => {
    const bounds = parent.getBoundingClientRect();
    for (const { key, node, box } of positions()) {
      if (box.bottom < bounds.top || box.top > bounds.bottom || box.right < bounds.left || box.left > bounds.right) continue;
      const old = before.get(key);
      if (!old) {
        reveal(node, action);
        continue;
      }
      const x = old.left - box.left;
      const y = old.top - box.top;
      if (!x && !y) continue;
      if (Math.abs(y) > bounds.height || Math.abs(x) > bounds.width) reveal(node, action);
      else animateAction(node, action, [{ translate: `${x}px ${y}px` }, { translate: '0 0' }]);
    }
  };
}

/** Move just the selection indicator. Text and buttons keep their hit areas. */
export function slideSelection(from: HTMLElement | null, to: HTMLElement | null, action: string) {
  if (!to?.animate || !motionAllowed()) return;
  const distance = from ? from.getBoundingClientRect().top - to.getBoundingClientRect().top : -14;
  const marker = document.createElement('span');
  marker.setAttribute('aria-hidden', 'true');
  marker.className = 'pointer-events-none absolute inset-0 rounded-[inherit] border-l-2 border-info bg-info/15';
  to.appendChild(marker);
  const slide = animateAction(marker, action, [
    { translate: `0 ${Math.max(-180, Math.min(180, distance))}px`, opacity: .45 },
    { translate: '0 0', opacity: 1, offset: .65 },
    { translate: '0 0', opacity: 0 },
  ], 360);
  if (!slide) return marker.remove();
  slide.addEventListener('finish', () => marker.remove(), { once: true });
  slide.addEventListener('cancel', () => marker.remove(), { once: true });
}
