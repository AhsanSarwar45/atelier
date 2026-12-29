/**
 * The page of a video on a phone as a sheet over the lists. Brought down, it
 * becomes a mini player at the lower edge, which a tap or a pull brings up again.
 */
'use client';

import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';

import { useSteadyCallback } from '@/hooks/use-steady-callback';
import { isPhoneScreen } from '@/lib/screen-width';

export const MINI_HEIGHT = 64;
/** What the sections take at the lower edge of an upright phone. */
const SECTIONS_HEIGHT = 56;
/** Pulled over this share of the way, the sheet goes the rest by itself. */
const FAR = 0.25;
/** So does a finger that is lifted while it moves faster than this, in points per millisecond. */
const FAST = 0.5;
/** The speed is taken from this last part of the pull, in milliseconds. */
const LATELY = 80;
const SETTLE = 280;
const TRANSITION = ['transform', 'clip-path', 'opacity'].map((name) => `${name} ${SETTLE}ms cubic-bezier(0.2, 0, 0, 1)`).join();
/** The mini player's title appears over the last part of the way, from here. */
const TITLE_FROM = 0.6;

const within = (value: number) => Math.min(1, Math.max(0, value));

/** A finger that pulls the sheet, told by how far it is from where it began, and when it was there. */
export interface Pull {
  move: (by: number, at: number) => void;
  end: () => void;
}

interface SheetProps {
  /** Off on a wide screen, where a video has a page of its own. */
  on: boolean;
  mini: boolean;
  /** In full screen only the image follows the finger. */
  full: boolean;
  onMoving: (moving: boolean) => void;
  onMinimise: () => void;
  onExpand: () => void;
}

export function useSheet({ on, mini, full, onMoving, onMinimise, onExpand }: SheetProps) {
  const [root, setRoot] = useState<HTMLElement | null>(null);
  const [image, setImage] = useState<HTMLElement | null>(null);
  const [bar, setBar] = useState<HTMLElement | null>(null);
  /** 0 is open and 1 the mini player. */
  const place = useRef(mini ? 1 : 0);
  /** Where it moves to by itself. */
  const goal = useRef<0 | 1 | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout>>();
  const pulled = useRef<{ by: number; at: number }[]>([]);
  /** How far the finger was when the sheet began to follow it, which it does not while it settles. */
  const from = useRef(0);

  const way = () => root!.offsetHeight - MINI_HEIGHT - (isPhoneScreen() ? SECTIONS_HEIGHT : 0);

  const draw = (at: number, transition = '') => {
    if (!root || !image || !bar) return;
    place.current = at;
    for (const part of [root, image, bar]) part.style.transition = transition;
    root.style.transform = `translateY(${at * way()}px)`;
    root.style.clipPath = `inset(0 0 ${at * (root.offsetHeight - MINI_HEIGHT)}px 0)`;
    image.style.transformOrigin = '0 0';
    image.style.transform = `translateX(${(-at * (root.offsetWidth - image.offsetWidth)) / 2}px) scale(${1 - at * (1 - MINI_HEIGHT / image.offsetHeight)})`;
    bar.style.opacity = `${within((at - TITLE_FROM) / (1 - TITLE_FROM))}`;
  };
  /** Open, nothing is left of it: a transform would hold a player that fills the window inside the sheet. */
  const clear = () => {
    place.current = 0;
    for (const part of [root, image, bar]) {
      for (const name of ['transition', 'transform', 'transform-origin', 'clip-path', 'opacity']) part?.style.removeProperty(name);
    }
  };
  const arrive = useSteadyCallback((to: 0 | 1) => {
    goal.current = null;
    if (to === 0) clear();
    else draw(1);
    onMoving(false);
  });
  const settle = useSteadyCallback((to: 0 | 1) => {
    if (goal.current === to || !root || !image || !bar) return;
    if (goal.current === null && place.current === to) return arrive(to);
    clearTimeout(timer.current);
    if (window.matchMedia('(prefers-reduced-motion: reduce)').matches) return arrive(to);
    onMoving(true);
    if (goal.current === null) draw(place.current);
    goal.current = to;
    // The browser moves it from where it was drawn last.
    root.getBoundingClientRect();
    draw(to, TRANSITION);
    timer.current = setTimeout(() => arrive(to), SETTLE);
  });

  useLayoutEffect(() => {
    if (on && !full) settle(mini ? 1 : 0);
    if (on) return;
    clearTimeout(timer.current);
    goal.current = null;
    clear();
    // The parts are here from the first time on.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [on, mini, full, settle, root, image, bar]);
  useEffect(() => () => clearTimeout(timer.current), []);

  const resized = useSteadyCallback(() => {
    if (!on || full || pulled.current.length > 0) return;
    if (goal.current !== null) draw(goal.current, TRANSITION);
    else if (place.current === 1) draw(1);
  });
  useEffect(() => {
    if (!root || !image) return;
    const watcher = new ResizeObserver(resized);
    watcher.observe(root);
    watcher.observe(image);
    return () => watcher.disconnect();
  }, [root, image, resized]);

  const minimise = useSteadyCallback(() => {
    if (!full) settle(1);
    onMinimise();
  });
  const expand = useSteadyCallback(() => {
    settle(0);
    onExpand();
  });

  const move = useSteadyCallback((far: number, at: number) => {
    if (goal.current !== null || !root || !image) return;
    if (pulled.current.length === 0) {
      from.current = far;
      if (!full) onMoving(true);
    }
    const by = far - from.current;
    pulled.current = [...pulled.current.filter((one) => at - one.at < LATELY), { by, at }];
    if (full) {
      image.style.transition = '';
      image.style.transform = `translateY(${Math.max(0, by)}px)`;
    } else draw(within((mini ? 1 : 0) + by / way()));
  });
  const end = useSteadyCallback(() => {
    const track = pulled.current;
    pulled.current = [];
    const last = track[track.length - 1];
    if (!last || !image) return;
    const held = performance.now() - last.at > LATELY;
    const to = mini ? -1 : 1;
    const speed = held || track.length < 2 ? 0 : (to * (last.by - track[0].by)) / Math.max(1, last.at - track[0].at);
    const goes = speed > FAST || (speed > -FAST && to * last.by > FAR * way());
    if (full) {
      image.style.transition = goes ? '' : TRANSITION;
      image.style.transform = '';
    }
    if (goes) (mini ? expand : minimise)();
    else if (!full) settle(mini ? 1 : 0);
  });
  const pull = useMemo<Pull>(() => ({ move, end }), [move, end]);

  return { setRoot, setImage, setBar, pull, minimise, expand };
}
