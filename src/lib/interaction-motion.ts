'use client';

import { useCallback, useLayoutEffect, useRef, type RefObject } from 'react';

export function motionAllowed() {
  return !document.hidden && !window.matchMedia?.('(prefers-reduced-motion: reduce)').matches;
}

// Durations are milliseconds. Keep bespoke choreography in the component's CSS.
export const motionDuration = { feedback: 160, exit: 220, move: 280, accent: 310 } as const;
const playing = new WeakMap<Element, Animation>();

/** Only interrupt our own feedback. Keep the DOM in its final state so
 * cancellation and reduced motion leave controls immediately usable. */
export function animateAction(
  node: Element | null | undefined, action: string, frames: Keyframe[], duration: number = motionDuration.move, delay = 0,
) {
  return play(node, action, frames, 'replace', duration, delay);
}

function play(
  node: Element | null | undefined, action: string, frames: Keyframe[], composite: 'add' | 'replace',
  duration: number = motionDuration.move, delay = 0,
) {
  if (!node?.animate || !motionAllowed()) return;
  if (composite === 'replace') playing.get(node)?.cancel();
  const animation = node.animate(frames, {
    composite,
    // The compositor can assign a start time just after the current frame,
    // even with zero delay. Keep the first keyframe visible until then.
    id: `atelier-${action}`, duration, delay, fill: 'backwards', easing: 'cubic-bezier(.2,.75,.2,1)',
  });
  if (composite === 'add') return animation;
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

export function reveal(node: Element | null | undefined, action: string, x = 0, y = 12, duration?: number) {
  return animateAction(node, action, [
    { opacity: .24, translate: `${x}px ${y}px` },
    { opacity: 1, translate: '0 0' },
  ], duration);
}

// Horizontal translation leaves the virtualizer's vertical transform alone.
export function revealTranscriptRow(node: Element, outgoing = false, shift = 0) {
  const x = outgoing ? 10 : -8;
  if (!shift) return reveal(node, 'transcript-row', x, 0, motionDuration.feedback);
  // Reveal only the space vacated by the preceding rows. Otherwise two
  // consecutive replies share a line for the first few frames.
  return animateAction(node, 'transcript-row', [
    { opacity: .24, translate: `${x}px 0`, clipPath: `inset(${shift}px -16px 0)` },
    { opacity: 1, translate: '0 0', clipPath: 'inset(0 -16px 0)' },
  ]);
}

export function accent(node: Element | null | undefined, action: string) {
  return animateAction(node, action, [
    { opacity: .4, scale: '.62' },
    { opacity: 1, scale: '1.18', offset: .55 },
    { scale: '1' },
  ], motionDuration.accent);
}

// A list or thumbnail can outlive several temporary elements. Interrupt the
// previous one before the browser paints the next selection or image.
const overlays = new WeakMap<Element, HTMLElement>();

export function cancelOverlay(owner: Element) {
  const previous = overlays.get(owner);
  if (!previous) return;
  overlays.delete(owner);
  playing.get(previous)?.cancel();
  previous.remove();
}

function removeAfter(owner: Element, node: HTMLElement, animation: Animation | undefined) {
  if (!animation) return node.remove();
  overlays.set(owner, node);
  const remove = () => {
    if (overlays.get(owner) === node) overlays.delete(owner);
    node.remove();
  };
  animation.addEventListener('finish', remove, { once: true });
  animation.addEventListener('cancel', remove, { once: true });
}

/** Capture a small, soon-to-be removed tile or row while it still has a
 * position. Show the outgoing copy only once the action succeeds. */
export function prepareExit(node: HTMLElement | null | undefined, action: string, frames: Keyframe[], duration: number = motionDuration.exit) {
  if (!node?.animate || !motionAllowed()) return;
  const box = node.getBoundingClientRect();
  if (!box.width || !box.height || box.bottom < 0 || box.top > window.innerHeight) return;
  const copy = node.cloneNode(true) as HTMLElement;
  for (const element of [copy, ...copy.querySelectorAll('[id], [data-testid]')]) {
    element.removeAttribute('id');
    element.removeAttribute('data-testid');
  }
  return () => playExit(node, copy, box, action, frames, duration);
}

/** Animate a detached snapshot while the actual control closes immediately. */
export function playExit(
  owner: Element, copy: HTMLElement, box: DOMRect,
  action: string, frames: Keyframe[], duration: number,
) {
  cancelOverlay(owner);
  if (!motionAllowed()) return;
  const { left, top, width, height } = box;
  copy.inert = true;
  copy.setAttribute('aria-hidden', 'true');
  Object.assign(copy.style, {
    position: 'fixed', margin: '0', inset: 'auto', pointerEvents: 'none', zIndex: '49',
    left: left + 'px', top: top + 'px', width: width + 'px', height: height + 'px',
  });
  document.body.appendChild(copy);
  removeAfter(owner, copy, animateAction(copy, action, frames, duration));
}

/** Measure only around an explicit move. Read every position before
 * starting animations so the browser can lay out the list once. */
export function measureList(parent: HTMLElement | null, attribute: string, arriving?: ReadonlySet<string>) {
  if (!parent || !motionAllowed()) return;
  const positions = () => Array.from(parent.querySelectorAll<HTMLElement>(`[${attribute}]`),
    node => ({ key: node.getAttribute(attribute)!, node, box: node.getBoundingClientRect() }))
    .filter(({ key }) => !arriving?.has(key));
  const original = positions();
  const before = new Map(original.map(({ key, box }) => [key, box]));
  return (action: string) => {
    // Reorders replace one another. Each append adds only its own distance
    // so a reply never restarts the send or interrupts its entrance.
    if (!arriving) for (const { node } of original) playing.get(node)?.cancel();
    const bounds = parent.getBoundingClientRect();
    const visible = (rect: DOMRect) => rect.bottom >= bounds.top && rect.top <= bounds.bottom &&
      rect.right >= bounds.left && rect.left <= bounds.right;
    let shift = 0;
    for (const { key, node, box } of positions()) {
      const old = before.get(key);
      if (!visible(box) && !(arriving && old && visible(old))) continue;
      if (!old) {
        if (!arriving) reveal(node, action);
        continue;
      }
      const x = old.left - box.left;
      const y = old.top - box.top;
      if (!x && !y) continue;
      if (Math.abs(y) > bounds.height || Math.abs(x) > bounds.width) reveal(node, action);
      else {
        play(node, action, [{ translate: `${x}px ${y}px` }, { translate: '0 0' }], arriving ? 'add' : 'replace');
        shift = Math.max(0, y);
      }
    }
    return shift;
  };
}

/** Call before changing the order. Only the next commit may consume a measurement. */
export function useListMotion(parent: RefObject<HTMLElement>, attribute: string) {
  const pending = useRef<(() => void) | undefined>();
  useLayoutEffect(() => {
    const play = pending.current;
    pending.current = undefined;
    play?.();
  });
  return useCallback((action: string) => {
    const move = measureList(parent.current, attribute);
    pending.current = move && (() => move(action));
  }, [parent, attribute]);
}

/** Move just the selection indicator. Text and buttons keep their hit areas. */
export function slideSelection(list: HTMLElement | null, from: HTMLElement | null, to: HTMLElement | null, action: string) {
  if (!list) return;
  if (!to?.animate || !motionAllowed()) return cancelOverlay(list);
  const top = (overlays.get(list) ?? from)?.getBoundingClientRect().top;
  const distance = top === undefined ? -14 : top - to.getBoundingClientRect().top;
  cancelOverlay(list);
  const marker = document.createElement('span');
  marker.setAttribute('aria-hidden', 'true');
  marker.className = 'pointer-events-none absolute inset-0 rounded-[inherit] border-l-2 border-info bg-info/15';
  to.appendChild(marker);
  const slide = animateAction(marker, action, [
    { translate: `0 ${Math.max(-180, Math.min(180, distance))}px`, opacity: .45 },
    { translate: '0 0', opacity: 1, offset: .65 },
    { translate: '0 0', opacity: 0 },
  ], 360);
  removeAfter(list, marker, slide);
}
