/** The mini player on a phone: the image, the title, and what can be done with it. */
'use client';

import { useRef, type PointerEvent } from 'react';

import { Pause, Play, X } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { cn } from '@/lib/utils';
import type { Card } from '@/sift/api';
import { useMoment, usePlayer, type Player } from '@/sift/player/player';
import type { Pull } from '@/sift/player/sheet';
import { STILL } from '@/sift/player/surface';
import { titleOf } from '@/sift/words';

interface MiniPlayerProps {
  player: Player;
  video: Card | null;
  /** Neither the mini player nor on the way to it. */
  hidden: boolean;
  /** Without the player's own Play and Pause, as over YouTube's player. */
  passive: boolean;
  pull: Pull;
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

/** Lies under the image, which leaves the presses on it to this. */
export function MiniPlayer({ player, video, hidden, passive, pull, onExpand, onClose, setBar }: MiniPlayerProps) {
  const paused = usePlayer(player, (state) => state.paused);
  const press = useRef<{ y: number; at: number; moved: boolean } | null>(null);
  const onPointerDown = (event: PointerEvent) => {
    press.current = event.pointerType !== 'mouse' && event.isPrimary ? { y: event.clientY, at: event.timeStamp, moved: false } : null;
  };
  const onPointerMove = (event: PointerEvent) => {
    const now = press.current;
    if (!now || !event.isPrimary) return;
    if (!now.moved) {
      const by = event.clientY - now.y;
      if (Math.abs(by) < STILL) return;
      now.moved = true;
      now.y += Math.sign(by) * STILL;
      pull.move(0, now.at);
    }
    pull.move(event.clientY - now.y, event.timeStamp);
  };
  const end = () => press.current?.moved && pull.end();
  const Icon = paused ? Play : Pause;
  return (
    <div ref={setBar} className={cn('absolute inset-0 z-10 bg-surface-raised text-t-primary opacity-0', hidden && 'invisible')}>
      <div role="group" aria-label="Mini player" className="relative flex h-16 items-center border-t border-t-default pl-[7.75rem] pr-1">
        <button
          type="button"
          aria-label="Expand"
          className="absolute inset-0 touch-none focus-visible:outline-2 focus-visible:outline-ring"
          onPointerDown={onPointerDown}
          onPointerMove={onPointerMove}
          onPointerUp={end}
          onPointerCancel={end}
          onClick={() => !press.current?.moved && onExpand()}
        />
        <div className="pointer-events-none min-w-0 flex-1 text-sm">
          <p className="truncate font-medium">{video && titleOf(video)}</p>
          <p className="truncate text-xs text-t-tertiary">{video?.channel}</p>
        </div>
        {!passive && (
          <Button variant="ghost" size="icon" className="relative size-11 shrink-0" aria-label={paused ? 'Play' : 'Pause'} onClick={player.toggle}>
            <Icon aria-hidden="true" className="size-5 fill-current" />
          </Button>
        )}
        <Button variant="ghost" size="icon" className="relative size-11 shrink-0" aria-label="Close" onClick={onClose}>
          <X aria-hidden="true" className="size-5" />
        </Button>
        <Watched player={player} />
      </div>
    </div>
  );
}
