/** What a press on the image does: with the mouse, and with a finger. */
'use client';

import { useEffect, useRef, useState, type PointerEvent } from 'react';

import { FastForward, Rewind, Sun, Volume1, Volume2, VolumeX } from 'lucide-react';

import { ON_BLACK } from '@/components/ui/media-controls';
import { Progress } from '@/components/ui/progress';
import { useSteadyCallback } from '@/hooks/use-steady-callback';
import { cn } from '@/lib/utils';
import { usePlayer, type Player } from '@/sift/player/player';
import type { Pull } from '@/sift/player/sheet';

/** Two taps on this share of the width, at either side, jump. Where the player can be pulled down, the middle does that in full screen. */
const SIDE = 0.35;
/** The second of two taps comes within this time. */
const TWICE = 280;
const JUMP = 10;
/** After a jump each further tap adds to it, for as long as it is shown. */
const JUMP_SHOWN = 750;
/** A finger that moved less than this is tapping. */
export const STILL = 12;
/** A finger that stays longer is not tapping. */
const LONG = 500;
/** A slide from the edge of the screen belongs to the phone. */
const EDGE = 28;
/** A slide over this share of the height goes through the whole range, and never needs more than `REACH`. */
const SHARE = 0.7;
const REACH = 320;
const LEVEL_SHOWN = 700;

type Way = 'back' | 'ahead';
type What = 'brightness' | 'volume';

interface Jump {
  way: Way;
  seconds: number;
  /** Where the finger was, for the ripple. */
  x: number;
  y: number;
  turn: number;
}

/** A finger on the image. */
interface Press {
  x: number;
  y: number;
  at: number;
  moved: boolean;
  /** What a slide from here changes. */
  slide: {
    what: What;
    /** Before rounding, so that a slow slide counts too. */
    value: number;
    /** How far the finger goes for the whole range. */
    reach: number;
  } | null;
  /** Whether it may pull the player down, and once it moved, whether it does. */
  pulls: boolean;
}

/** An iPhone keeps the volume to its buttons: what a page sets has no effect. */
let volumeCanBeSet: boolean | undefined;
const canSetVolume = (): boolean => {
  if (volumeCanBeSet === undefined) {
    const trial = document.createElement('audio');
    trial.volume = 0.5;
    volumeCanBeSet = trial.volume === 0.5;
  }
  return volumeCanBeSet;
};

function JumpNote({ jump }: { jump: Jump }) {
  const back = jump.way === 'back';
  const Icon = back ? Rewind : FastForward;
  return (
    <div
      data-testid="jump"
      className={cn(
        'pointer-events-none absolute inset-y-0 w-[35%] overflow-hidden bg-black/45 text-white duration-150 animate-in fade-in motion-reduce:animate-none',
        back ? 'left-0 rounded-r-[50%]' : 'right-0 rounded-l-[50%]',
      )}
    >
      <span
        key={jump.turn}
        aria-hidden="true"
        className="absolute size-32 rounded-full bg-white/30 duration-500 ease-out animate-out fade-out zoom-out-150 fill-mode-forwards motion-reduce:hidden"
        style={{ left: jump.x - 64, top: jump.y - 64 }}
      />
      <span role="status" className="absolute inset-0 flex flex-col items-center justify-center gap-1 text-sm font-medium tabular-nums">
        <Icon aria-hidden="true" className="size-6 fill-current" />
        {back ? '−' : '+'}
        {jump.seconds} s
      </span>
    </div>
  );
}

/** How bright or loud it is, while a finger changes it. */
function Level({ player, what }: { player: Player; what: What }) {
  const value = usePlayer(player, (state) => (what === 'volume' ? (state.muted ? 0 : state.volume) : state.brightness));
  const Icon = what === 'brightness' ? Sun : value === 0 ? VolumeX : value < 0.5 ? Volume1 : Volume2;
  const name = what === 'brightness' ? 'Brightness' : 'Volume';
  const percent = `${Math.round(value * 100)}%`;
  return (
    <div data-testid="level" className="pointer-events-none absolute inset-0 grid place-content-center">
      <div className={cn(ON_BLACK.box, 'flex items-center gap-3 px-4 py-3 text-sm font-medium duration-150 animate-in fade-in motion-reduce:animate-none')}>
        <Icon aria-hidden="true" className="size-5" />
        {what === 'volume' && !canSetVolume() ? (
          <span role="status">Use the volume buttons</span>
        ) : (
          <>
            <Progress aria-label={name} value={value} max={1} size="sm" className="w-40 bg-white/25 [&>*]:bg-white [&>*]:transition-none" />
            <span className="w-10 text-right tabular-nums">{percent}</span>
          </>
        )}
      </div>
    </div>
  );
}

interface SurfaceProps {
  player: Player;
  full: boolean;
  onClick: () => void;
  onDoubleClick: () => void;
  /** One tap with a finger. */
  onTap: () => void;
  /** Brings the player down. Without it nothing does. */
  pull: Pull | null;
}

/**
 * The image as something to press. With a finger, two taps on a side jump, and
 * in full screen a slide on the left changes the brightness and one on the right
 * the volume. On a phone a slide down brings the player down, in full screen one
 * from the middle.
 */
export function Surface({ player, full, onClick, onDoubleClick, onTap, pull }: SurfaceProps) {
  const [jump, setJump] = useState<Jump | null>(null);
  const [level, setLevel] = useState<What | null>(null);
  const finger = useRef(false);
  const press = useRef<Press | null>(null);
  const first = useRef<{ way: Way; timer: ReturnType<typeof setTimeout> } | null>(null);
  const timers = useRef<{ jump?: ReturnType<typeof setTimeout>; level?: ReturnType<typeof setTimeout> }>({});

  useEffect(
    () => () => {
      clearTimeout(first.current?.timer);
      clearTimeout(timers.current.jump);
      clearTimeout(timers.current.level);
    },
    [],
  );

  const jumpTo = (way: Way, x: number, y: number) => {
    player.seek(player.at() + (way === 'back' ? -JUMP : JUMP));
    setJump((now) => ({ way, x, y, seconds: now?.way === way ? now.seconds + JUMP : JUMP, turn: (now?.turn ?? 0) + 1 }));
    clearTimeout(timers.current.jump);
    timers.current.jump = setTimeout(() => setJump(null), JUMP_SHOWN);
  };

  // The page may have changed since the first tap.
  const tap = useSteadyCallback(onTap);

  const onFinger = (event: PointerEvent) => {
    const box = event.currentTarget.getBoundingClientRect();
    const [x, y] = [event.clientX - box.left, event.clientY - box.top];
    const way: Way | null = x < box.width * SIDE ? 'back' : x > box.width * (1 - SIDE) ? 'ahead' : null;
    const before = first.current;
    clearTimeout(before?.timer);
    first.current = null;
    // Nothing else is meant by the middle, so it answers at once.
    if (!way) return tap();
    if (jump || before?.way === way) return jumpTo(way, way === 'back' ? x : x - box.width * (1 - SIDE), y);
    if (before) tap();
    first.current = {
      way,
      timer: setTimeout(() => {
        first.current = null;
        tap();
      }, TWICE),
    };
  };

  const release = (): Press | null => {
    const now = press.current;
    press.current = null;
    if (now?.moved && now.slide) timers.current.level = setTimeout(() => setLevel(null), LEVEL_SHOWN);
    if (now?.moved && now.pulls) pull?.end();
    return now;
  };

  const onPointerDown = (event: PointerEvent) => {
    finger.current = event.pointerType !== 'mouse';
    release();
    // A second finger makes it neither a tap nor a slide.
    if (!finger.current || !event.isPrimary) return;
    const box = event.currentTarget.getBoundingClientRect();
    const inside = event.clientY - box.top >= EDGE && box.bottom - event.clientY >= EDGE;
    const across = (event.clientX - box.left) / box.width;
    const pulls = pull !== null && (!full || (inside && across > SIDE && across < 1 - SIDE));
    const slides = full && inside && !pulls;
    const { volume, muted, brightness } = player.state();
    const what: What = across < 0.5 ? 'brightness' : 'volume';
    const value = what === 'brightness' ? brightness : muted ? 0 : volume;
    press.current = { x: event.clientX, y: event.clientY, at: event.timeStamp, moved: false, pulls, slide: slides ? { what, value, reach: Math.min(REACH, box.height * SHARE) } : null };
  };

  const onPointerMove = (event: PointerEvent) => {
    const now = press.current;
    if (!now || !event.isPrimary) return;
    if (!now.moved) {
      const [across, along] = [Math.abs(event.clientX - now.x), Math.abs(event.clientY - now.y)];
      if (Math.max(across, along) < STILL) return;
      now.moved = true;
      if (across > along) now.slide = null;
      now.pulls &&= along > across && event.clientY > now.y;
      if (now.pulls) {
        // A flick can be a single move, so all of it counts.
        now.y += STILL;
        pull?.move(0, now.at);
        pull?.move(event.clientY - now.y, event.timeStamp);
        return;
      }
      now.y = event.clientY;
      if (!now.slide) return;
      clearTimeout(timers.current.level);
      setLevel(now.slide.what);
      return;
    }
    if (now.pulls) pull?.move(event.clientY - now.y, event.timeStamp);
    const { slide } = now;
    if (!slide) return;
    // Kept inside the range, so that turning around at an end answers at once.
    slide.value = Math.max(0, Math.min(1, slide.value + (now.y - event.clientY) / slide.reach));
    now.y = event.clientY;
    if (slide.what === 'brightness') player.setBrightness(slide.value);
    else if (canSetVolume()) player.setVolume(slide.value);
  };

  const onPointerUp = (event: PointerEvent) => {
    const now = release();
    if (now && !now.moved && event.timeStamp - now.at < LONG) onFinger(event);
  };

  return (
    <>
      <div
        data-testid="surface"
        // Without this a slide would scroll the page or leave full screen, and two taps would zoom.
        className={cn('absolute inset-0 select-none', full || pull ? 'touch-none' : 'touch-manipulation')}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onPointerCancel={release}
        // Browsers leave out the click of a tap shortly after a slide, so taps are told by the finger.
        // Its click would only follow later, on a control that the tap has just shown.
        onTouchEnd={(event) => event.cancelable && event.preventDefault()}
        onClick={() => !finger.current && onClick()}
        onDoubleClick={() => !finger.current && onDoubleClick()}
      />
      {jump && <JumpNote jump={jump} />}
      {level && <Level player={player} what={level} />}
    </>
  );
}
