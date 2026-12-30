/** What lies on the image once it is the mini player: Play or Pause, Close, and how much was watched. */
'use client';

import { useRef, type PointerEvent } from 'react';

import { Pause, Play, X } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { MediaButton } from '@/components/ui/media-controls';
import { cn } from '@/lib/utils';
import type { Card } from '@/sift/api';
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

export function MiniPlayer({ player, video, hidden, passive, hold, onExpand, onClose, setBar }: MiniPlayerProps) {
  const paused = usePlayer(player, (state) => state.paused);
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
  const Icon = paused ? Play : Pause;
  return (
    <div
      ref={setBar}
      role="group"
      aria-label={video ? `Mini player: ${titleOf(video)}` : 'Mini player'}
      className={cn('absolute left-0 top-0 z-30 touch-none overflow-hidden rounded-xl text-white opacity-0', hidden && 'invisible')}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={onPointerEnd}
      onPointerCancel={onPointerEnd}
      onClickCapture={(event) => {
        // Moving it is not a press on what the finger was on.
        if (event.detail > 0 && press.current.moved) event.stopPropagation();
      }}
    >
      <Button variant="foreground" aria-label="Expand" className="absolute inset-0 size-full rounded-xl focus-visible:ring-inset focus-visible:ring-white focus-visible:ring-offset-0" onClick={onExpand} />
      <div className="pointer-events-none absolute inset-x-0 top-0 flex justify-between bg-gradient-to-b from-black/80 to-transparent pb-3 [&>button]:pointer-events-auto">
        {passive ? (
          <span />
        ) : (
          <MediaButton label={paused ? 'Play' : 'Pause'} onClick={player.toggle} className="size-11">
            <Icon className="fill-current" />
          </MediaButton>
        )}
        <MediaButton label="Close" onClick={onClose} className="size-11">
          <X />
        </MediaButton>
      </div>
      <Watched player={player} />
      {/* Its edge, over a list that can be as dark or as light as the video. */}
      <div aria-hidden="true" className="pointer-events-none absolute inset-0 rounded-xl ring-1 ring-inset ring-white/25" />
    </div>
  );
}
