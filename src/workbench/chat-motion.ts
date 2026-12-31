'use client';

import { createContext, useContext, useLayoutEffect, useMemo, useRef, type RefObject } from 'react';

import { motionAllowed as canAnimate } from '@/lib/interaction-motion';
import type { Media } from '@/lib/media-motion';

import styles from './chat-motion.module.css';

import type { ComparisonSource } from './comparison-motion';

type Arrival = 'attachment' | 'sent' | 'queued' | 'stopped' | 'confirmed' | 'setting';
type Effect = Arrival | 'pasted' | 'picked';

// A local action can arrive before the server acknowledges it or in a later
// update. Only its first matching mount should move, even if the transcript
// virtualizer subsequently unmounts and restores that row.
function createMotion() {
  const pending = new Map<string, { expiry: number; effect: Effect }>();
  return {
    comparison: { current: null as ComparisonSource | null },
    thumbnail: { current: null as Media | null },
    expect(kind: Arrival, id: string, effect: Effect = kind) {
      if (!canAnimate()) return;
      const now = performance.now();
      for (const [key, entry] of pending) if (entry.expiry < now) pending.delete(key);
      const key = `${kind}:${id}`;
      const attempt = { expiry: now + 5000, effect };
      pending.set(key, attempt);
      return () => {
        if (pending.get(key) === attempt) pending.delete(key);
      };
    },
    take(kind: Arrival, id: string) {
      const key = `${kind}:${id}`;
      const entry = pending.get(key);
      if (!entry) return;
      pending.delete(key);
      return entry.expiry >= performance.now() ? entry.effect : undefined;
    },
  };
}

export const ChatMotion = createContext<ReturnType<typeof createMotion> | null>(null);

export function useChatMotion(session: string) {
  return useMemo(createMotion, [session]);
}

// A child icon or pseudo-element can finish well before the card itself.
function play(node: HTMLElement, name: string) {
  function clear(event?: AnimationEvent) {
    if (event && (event.target !== node || event.pseudoElement)) return;
    node.classList.remove(name);
    node.removeEventListener('animationend', clear);
    node.removeEventListener('animationcancel', clear);
    node.style.removeProperty('--send-y');
    node.style.removeProperty('--drop-x');
    node.style.removeProperty('--drop-y');
  }
  node.addEventListener('animationend', clear);
  node.addEventListener('animationcancel', clear);
  node.classList.add(name);
  return () => clear();
}

export function useArrival<T extends HTMLElement = HTMLDivElement>(
  kind: Arrival, id?: string, existing?: RefObject<T>,
) {
  const motion = useContext(ChatMotion);
  const local = useRef<T>(null);
  const ref = existing ?? local;
  // Strict Mode can run setup twice for one mount. A remount gets a new ref.
  const claimed = useRef<{ motion: typeof motion; id: string; kind: Arrival; effect: Effect } | null>(null);
  useLayoutEffect(() => {
    const node = ref.current;
    const prior = claimed.current;
    claimed.current = null;
    if (!node || !id || !motion) return;
    const effect = prior?.motion === motion && prior.id === id && prior.kind === kind
      ? prior.effect : motion.take(kind, id);
    if (!effect || !canAnimate()) return;
    claimed.current = { motion, id, kind, effect };
    if (effect === 'sent') {
      // Limit the translation to the space below the message so the
      // transcript keeps its scroll height and position.
      const pane = node.closest('[data-transcript]');
      if (pane) {
        const space = pane.getBoundingClientRect().bottom - node.getBoundingClientRect().bottom;
        node.style.setProperty('--send-y', `${Math.max(0, Math.min(220, space - 2))}px`);
      }
    }
    if (effect === 'attachment') {
      const pane = node.closest('[data-drop-target]');
      if (pane) {
        const box = pane.getBoundingClientRect();
        const end = node.getBoundingClientRect();
        node.style.setProperty('--drop-x', `${box.left + box.width / 2 - end.left - end.width / 2}px`);
        node.style.setProperty('--drop-y', `${box.top + box.height / 2 - end.top - end.height / 2}px`);
      }
    }
    return play(node, styles[effect]!);
  }, [motion, id, kind, ref]);
  return ref;
}

// An initial read of a task can replace an old transcript snapshot. It is
// only a completion if both states came from the same live task.
export function useTaskCompletion(key: string, done: boolean, ready = true) {
  const ref = useRef<HTMLDivElement>(null);
  const last = useRef({ key, done, ready });
  useLayoutEffect(() => {
    const previous = last.current;
    last.current = { key, done, ready };
    if (!ready || !previous.ready || previous.key !== key || previous.done || !done) return;
    if (ref.current && canAnimate()) return play(ref.current, styles.complete!);
  }, [key, done, ready]);
  return ref;
}

// Compare the whole set. A second request can arrive while the first is
// still pinned, and answering either one must not animate the survivor.
export function useNewBlocker(keys: string[] | null) {
  const motion = useContext(ChatMotion);
  const ref = useRef<HTMLDivElement>(null);
  const last = useRef({ motion, keys });
  // The store can refresh the same requests while the highlight is playing.
  const stop = useRef<(() => void) | undefined>();
  useLayoutEffect(() => () => {
    stop.current?.();
    stop.current = undefined;
  }, [motion]);
  useLayoutEffect(() => {
    const previous = last.current;
    last.current = { motion, keys };
    if (!keys?.length) {
      stop.current?.();
      stop.current = undefined;
      return;
    }
    if (!motion || previous.motion !== motion || !previous.keys) return;
    const known = previous.keys;
    if (!keys.some((key) => !known.includes(key))) return;
    if (ref.current && canAnimate()) {
      stop.current?.();
      stop.current = play(ref.current, styles.question!);
    }
  }, [motion, keys]);
  return ref;
}
