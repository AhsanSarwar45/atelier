/**
 * The page of a video on a phone as a sheet over the lists. Brought down, only
 * its image is left, as a mini player that floats in a corner. A finger moves it
 * to another corner, two change its size, and a tap brings the page up again.
 */
'use client';

import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';

import { useSteadyCallback } from '@/hooks/use-steady-callback';
import { isPhoneScreen } from '@/lib/screen-width';

/** The mini player, in points. The margin is to the edges, the top bar and the sections. */
const MINI = { width: 208, least: 160, margin: 8, radius: 12 } as const;
const heightOf = (width: number) => (width * 9) / 16;
/** What a list leaves free at its end for a mini player of a width. */
const roomFor = (width: number) => Math.ceil(heightOf(width)) + MINI.margin;
export const ROOM = roomFor(MINI.width);
/** What the sections take at the lower edge of an upright phone, and the top bar without and with them. */
const SECTIONS_HEIGHT = 56;
const BAR_HEIGHT = { upright: 56, wide: 96 } as const;
/** Pulled over this share of the way, the sheet goes the rest by itself. */
const FAR = 0.25;
/** So does a finger that is lifted while it moves faster than this, in points per millisecond. */
const FAST = 0.5;
/** The speed is taken from this last part of the pull, in milliseconds. */
const LATELY = 80;
/** A mini player that is let go would slide on for this long, which decides the corner. */
const SLIDE = 150;
const SETTLE = 280;
const TRANSITION = ['transform', 'clip-path', 'opacity'].map((name) => `${name} ${SETTLE}ms cubic-bezier(0.2, 0, 0, 1)`).join();
/** The mini player's buttons appear over the last part of the way, from here. */
const BUTTONS_FROM = 0.6;

const within = (value: number) => Math.min(1, Math.max(0, value));

/** A finger that pulls the page down, told by how far it is from where it began, and when it was there. */
export interface Pull {
  move: (by: number, at: number) => void;
  end: () => void;
}

/** What fingers do with the mini player. */
export interface Hold {
  move: (across: number, along: number, at: number) => void;
  /** To this many times the width it had. */
  size: (times: number) => void;
  end: () => void;
}

/** How fast a finger went over what is left of its track, in points per millisecond. */
function speedOf<Key extends string>(track: (Record<Key, number> & { at: number })[], key: Key): number {
  const last = track[track.length - 1];
  if (track.length < 2 || performance.now() - last.at > LATELY) return 0;
  return (last[key] - track[0][key]) / Math.max(1, last.at - track[0].at);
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
  /** Told what the lists leave free for the mini player, once its size changed. */
  onRoom: (room: number) => void;
}

export function useSheet({ on, mini, full, onMoving, onMinimise, onExpand, onRoom }: SheetProps) {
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

  /** The mini player: its width, its corner, and where a finger holds it instead. */
  const card = useRef<{ width: number; right: boolean; low: boolean; held: { x: number; y: number } | null }>({ width: MINI.width, right: true, low: true, held: null });
  const holding = useRef<{ width: number; x: number; y: number; track: { across: number; along: number; at: number }[]; sized: boolean } | null>(null);

  const spot = () => {
    const { right, low, held } = card.current;
    const upright = isPhoneScreen();
    const width = Math.min(card.current.width, root!.offsetWidth - 2 * MINI.margin);
    const x = right ? root!.offsetWidth - MINI.margin - width : MINI.margin;
    const y = low ? root!.offsetHeight - MINI.margin - heightOf(width) - (upright ? SECTIONS_HEIGHT : 0) : MINI.margin + (upright ? BAR_HEIGHT.upright : BAR_HEIGHT.wide);
    return { width, height: heightOf(width), ...(held ?? { x, y }) };
  };

  const draw = (at: number, transition = '') => {
    if (!root || !image || !bar) return;
    place.current = at;
    const { x, y, width, height } = spot();
    for (const part of [root, image, bar]) {
      part.style.transition = transition;
      part.style.transformOrigin = '0 0';
    }
    // The image begins in the middle at the top. The rest is cut off around it.
    const left = (root.offsetWidth - image.offsetWidth) / 2;
    const scale = 1 - at * (1 - width / image.offsetWidth);
    root.style.transform = `translateY(${at * y}px)`;
    root.style.clipPath = `inset(0 ${at * (root.offsetWidth - x - width)}px ${at * (root.offsetHeight - height)}px ${at * x}px round ${at * MINI.radius}px)`;
    image.style.transform = `translateX(${at * (x - left)}px) scale(${scale})`;
    bar.style.width = `${width}px`;
    bar.style.height = `${height}px`;
    bar.style.transform = `translateX(${left + at * (x - left)}px) scale(${(scale * image.offsetWidth) / width})`;
    bar.style.opacity = `${within((at - BUTTONS_FROM) / (1 - BUTTONS_FROM))}`;
  };
  /** Open, nothing is left of it: a transform would hold a player that fills the window inside the sheet. The way down is to a lower corner. */
  const clear = () => {
    place.current = 0;
    card.current.low = true;
    for (const part of [root, image, bar]) {
      for (const name of ['transition', 'transform', 'transform-origin', 'clip-path', 'opacity', 'width', 'height']) part?.style.removeProperty(name);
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
    if (!on || full || pulled.current.length > 0 || holding.current) return;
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
    if (mini || goal.current !== null || !root || !image) return;
    if (pulled.current.length === 0) {
      from.current = far;
      if (!full) onMoving(true);
    }
    const by = far - from.current;
    pulled.current = [...pulled.current.filter((one) => at - one.at < LATELY), { by, at }];
    if (full) {
      image.style.transition = '';
      image.style.transform = `translateY(${Math.max(0, by)}px)`;
    } else draw(within(by / spot().y));
  });
  const end = useSteadyCallback(() => {
    const track = pulled.current;
    pulled.current = [];
    const last = track[track.length - 1];
    if (!last || !image) return;
    const speed = speedOf(track, 'by');
    const goes = speed > FAST || (speed > -FAST && last.by > FAR * spot().y);
    if (full) {
      image.style.transition = goes ? '' : TRANSITION;
      image.style.transform = '';
    }
    if (goes) minimise();
    else if (!full) settle(0);
  });
  const pull = useMemo<Pull>(() => ({ move, end }), [move, end]);

  /** Where the fingers took hold of it, which can be on its way to a corner. */
  const held = () => {
    if (!mini || goal.current !== null || !root || !image) return null;
    if (!holding.current) {
      const { x, y } = image.getBoundingClientRect();
      holding.current = { width: spot().width, x, y, track: [], sized: false };
    }
    return holding.current;
  };
  const carry = useSteadyCallback((across: number, along: number, at: number) => {
    const hold = held();
    if (!hold || hold.sized) return;
    hold.track = [...hold.track.filter((one) => at - one.at < LATELY), { across, along, at }];
    card.current.held = { x: hold.x + across, y: hold.y + along };
    draw(1);
  });
  const size = useSteadyCallback((times: number) => {
    const hold = held();
    if (!hold) return;
    hold.sized = true;
    card.current.held = null;
    card.current.width = Math.max(MINI.least, Math.min(root!.offsetWidth - 2 * MINI.margin, hold.width * times));
    draw(1);
  });
  const letGo = useSteadyCallback(() => {
    const hold = holding.current;
    holding.current = null;
    if (!hold || !root) return;
    if (hold.sized) onRoom(roomFor(card.current.width));
    else if (hold.track.length > 0) {
      const { x, y, width, height } = spot();
      card.current.right = x + width / 2 + speedOf(hold.track, 'across') * SLIDE > root.offsetWidth / 2;
      card.current.low = y + height / 2 + speedOf(hold.track, 'along') * SLIDE > root.offsetHeight / 2;
      card.current.held = null;
      draw(1, window.matchMedia('(prefers-reduced-motion: reduce)').matches ? '' : TRANSITION);
    }
  });
  const hold = useMemo<Hold>(() => ({ move: carry, size, end: letGo }), [carry, size, letGo]);

  return { setRoot, setImage, setBar, pull, hold, minimise, expand };
}
