/** What lies on the image once it is the mini player: how much was watched, and after a tap Play or Pause, Close and Expand. */
'use client';

import { useEffect, useRef, useState, type FocusEvent, type MouseEvent, type PointerEvent } from 'react';

import { Maximize2, Pause, Play, X } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { MediaButton } from '@/components/ui/media-controls';
import { cn } from '@/lib/utils';
import type { Card } from '@/sift/api';
import { IDLE } from '@/sift/player/idle';
import { useMoment, usePlayer, type Player } from '@/sift/player/player';
import type { Hold } from '@/sift/player/sheet';
import { STILL } from '@/sift/player/surface';
import { titleOf } from '@/sift/words';

interface MiniPlayerProps {
  player: Player;
  video: Card | null;
  /** Neither the mini player nor on the way to it. */
  hidden: boolean;
  /** Without the player's own Play and Pause, as over YouTube's player. */
  passive: boolean;
  hold: Hold;
  onExpand: () => void;
  onClose: () => void;
  setBar: (bar: HTMLElement | null) => void;
}

/** How much of the video was watched, along the lower edge. */
function Watched({ player }: { player: Player }) {
  const total = usePlayer(player, (state) => state.total);
  const share = useMoment(player, (at) => (total > 0 ? Math.round(Math.min(1, at / total) * 1000) / 1000 : 0));
  return <div aria-hidden="true" className="absolute inset-x-0 bottom-0 h-0.5 origin-left bg-primary" style={{ transform: `scaleX(${share})` }} />;
}

/**
 * Whether the controls show: for a while after `wake`, and for as long as
 * `stays`. They are hidden again each time the video becomes the mini player.
 */
function useControls(hidden: boolean, stays: boolean) {
  const [awake, setAwake] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout>>();
  const wake = () => {
    clearTimeout(timer.current);
    setAwake(true);
    timer.current = setTimeout(() => setAwake(false), IDLE);
  };
  useEffect(() => {
    setAwake(false);
    return () => clearTimeout(timer.current);
  }, [hidden]);
  return { shown: !hidden && (awake || stays), wake };
}

export function MiniPlayer({ player, video, hidden, passive, hold, onExpand, onClose, setBar }: MiniPlayerProps) {
  const paused = usePlayer(player, (state) => state.paused);
  /** The keyboard is on one of the controls. */
  const [focused, setFocused] = useState(false);
  const { shown, wake } = useControls(hidden, focused || (paused && !passive));
  /** The fingers on it, by their pointers, and how far apart two were at first. */
  const fingers = useRef(new Map<number, { x: number; y: number }>());
  const press = useRef({ x: 0, y: 0, apart: 0, moved: false });
  const apart = () => {
    const [one, other] = [...fingers.current.values()];
    return Math.hypot(one.x - other.x, one.y - other.y);
  };
  const onPointerDown = (event: PointerEvent) => {
    if (fingers.current.size === 2) return;
    if (event.pointerType === 'mouse') return void (press.current.moved = false);
    const at = { x: event.clientX, y: event.clientY };
    fingers.current.set(event.pointerId, at);
    if (fingers.current.size === 1) press.current = { ...at, apart: 0, moved: false };
    else Object.assign(press.current, { apart: Math.max(1, apart()), moved: true });
  };
  const onPointerMove = (event: PointerEvent) => {
    const finger = fingers.current.get(event.pointerId);
    if (!finger) return;
    Object.assign(finger, { x: event.clientX, y: event.clientY });
    const now = press.current;
    if (fingers.current.size === 2) return hold.size(apart() / now.apart);
    now.moved ||= Math.hypot(finger.x - now.x, finger.y - now.y) >= STILL;
    if (now.moved) hold.move(finger.x - now.x, finger.y - now.y, event.timeStamp);
  };
  const onPointerEnd = (event: PointerEvent) => {
    if (fingers.current.delete(event.pointerId) && fingers.current.size === 0 && press.current.moved) hold.end();
  };
  // The first tap shows the controls, also where one of them lies. The keyboard and a screen reader press without a pointer, and need no first tap.
  const onImage = (event: MouseEvent) => {
    if (shown || event.detail === 0) onExpand();
  };
  const Icon = paused ? Play : Pause;
  return (
    <div
      ref={setBar}
      role="group"
      aria-label={video ? `Mini player: ${titleOf(video)}` : 'Mini player'}
      className={cn('absolute left-0 top-0 z-30 touch-none overflow-hidden rounded-xl text-white opacity-0', hidden && 'invisible')}
      onPointerDown={onPointerDown}
      onPointerMove={(event) => {
        if (event.pointerType === 'mouse') wake();
        onPointerMove(event);
      }}
      onPointerUp={onPointerEnd}
      onPointerCancel={onPointerEnd}
      onClickCapture={(event) => {
        // Moving it is not a press on what the finger was on.
        if (event.detail > 0 && press.current.moved) event.stopPropagation();
      }}
      onClick={wake}
      onFocus={(event: FocusEvent) => setFocused(event.target.matches(':focus-visible'))}
      onBlur={() => setFocused(false)}
    >
      <Button variant="foreground" aria-label="Expand" className="absolute inset-0 size-full rounded-xl focus-visible:ring-inset focus-visible:ring-white focus-visible:ring-offset-0" onClick={onImage} />
      <div
        data-testid="mini-player-controls"
        data-shown={shown ? 'yes' : 'no'}
        // Hidden controls take no touch, but the keyboard and a screen reader still reach them.
        onFocus={wake}
        className={cn('pointer-events-none absolute inset-0 bg-black/45 transition-opacity duration-200 motion-reduce:transition-none', shown ? '[&>button]:pointer-events-auto' : 'opacity-0')}
      >
        {!passive && (
          <MediaButton label={paused ? 'Play' : 'Pause'} onClick={player.toggle} className="absolute left-0 top-0 size-11">
            <Icon className="fill-current" />
          </MediaButton>
        )}
        <MediaButton label="Close" onClick={onClose} className="absolute right-0 top-0 size-11">
          <X />
        </MediaButton>
        <span data-testid="mini-player-expand-icon" aria-hidden="true" className="absolute inset-0 m-auto flex size-10 items-center justify-center rounded-full bg-black/60">
          <Maximize2 className="size-5" />
        </span>
      </div>
      <Watched player={player} />
      {/* Its edge, over a list that can be as dark or as light as the video. */}
      <div aria-hidden="true" className="pointer-events-none absolute inset-0 rounded-xl ring-1 ring-inset ring-white/25" />
    </div>
  );
}
