/** The buttons of the player. */
'use client';

import { memo, useCallback, useMemo, useState, type ReactNode } from 'react';

import {
  AudioLines, Captions as CaptionsIcon, CaptionsOff, Headphones, Maximize, Minimize, Pause, PictureInPicture2, Play, RectangleHorizontal, RotateCcw, RotateCw, Settings2, SkipForward,
  Tv, Volume1, Volume2, VolumeX,
} from 'lucide-react';

import {
  DropdownMenu, DropdownMenuCheckboxItem, DropdownMenuContent, DropdownMenuItem, DropdownMenuLabel, DropdownMenuRadioGroup, DropdownMenuRadioItem, DropdownMenuSeparator,
  DropdownMenuTrigger,
} from '@/components/ui/dropdown-menu';
import { MediaButton, ON_BLACK } from '@/components/ui/media-controls';
import { SeekBar, type SeekRange } from '@/components/ui/seek-bar';
import { Slider } from '@/components/ui/slider';
import { cn } from '@/lib/utils';
import type { Card, Chapter } from '@/sift/api';
import { SPEEDS, useMoment, usePlayer, type Player, type Segment } from '@/sift/player/player';
import { clock, language, named, SEGMENT } from '@/sift/words';

const nameOfHeight = (height: number): string => (height >= 2160 ? `${Math.round(height / 540)}K` : `${height}p`);

interface Common {
  player: Player;
}

/** Where a video is, with its sections and segments. */
export const Timeline = memo(function Timeline({ player, chapters, segments, className }: Common & { chapters: Chapter[]; segments: Segment[]; className?: string }) {
  const total = usePlayer(player, (state) => state.total);
  const marks = useMemo(() => chapters.map((chapter) => chapter.at), [chapters]);
  const ranges = useMemo(() => segments.map(({ start, end, action }): SeekRange => ({ start, end, tone: action === 'skip' ? 'skipped' : 'shown' })), [segments]);
  const valueText = useCallback((at: number) => `${clock(at)} of ${clock(total)}`, [total]);
  const describe = useCallback(
    (at: number): ReactNode => {
      const segment = segments.find((one) => at >= one.start && at < one.end);
      return [clock(at), chapters.findLast((one) => one.at <= at)?.name, segment && named(SEGMENT, segment.category)].filter(Boolean).join(' · ');
    },
    [chapters, segments],
  );
  return <SeekBar clock={player.clock} total={total} marks={marks} ranges={ranges} valueText={valueText} describe={describe} onSeek={player.seek} onDrag={player.drag} className={className} />;
});

function Time({ player, chapters }: Common & { chapters: Chapter[] }) {
  const total = usePlayer(player, (state) => state.total);
  const at = useMoment(player, Math.floor);
  const chapter = useMoment(player, (now) => chapters.findLast((one) => one.at <= now + 0.05)?.name ?? null);
  return (
    <>
      <span className="shrink-0 text-sm tabular-nums">
        {clock(at)} <span className={ON_BLACK.quiet}>/ {clock(total)}</span>
      </span>
      {chapter && <span className={cn('min-w-0 truncate text-sm', ON_BLACK.quiet)}>{chapter}</span>}
    </>
  );
}

function PlayButton({ player }: Common) {
  const paused = usePlayer(player, (state) => state.paused);
  return (
    <MediaButton label={paused ? 'Play' : 'Pause'} keys="K" onClick={player.toggle}>
      {paused ? <Play className="fill-current" /> : <Pause className="fill-current" />}
    </MediaButton>
  );
}

function Volume({ player }: Common) {
  const volume = usePlayer(player, (state) => state.volume);
  const muted = usePlayer(player, (state) => state.muted);
  const none = muted || volume === 0;
  const Icon = none ? VolumeX : volume < 0.5 ? Volume1 : Volume2;
  return (
    <div className="flex items-center [@media(pointer:coarse)]:hidden">
      <MediaButton label={muted ? 'Unmute' : 'Mute'} keys="M" onClick={player.toggleMuted}>
        <Icon />
      </MediaButton>
      <Slider aria-label="Volume" min={0} max={1} step={0.05} value={muted ? 0 : volume} onChange={(event) => player.setVolume(Number(event.target.value))} className="mr-2 w-20 flex-none accent-white" />
    </div>
  );
}

function SpeedChoices({ player, inside = false }: Common & { inside?: boolean }) {
  const speed = usePlayer(player, (state) => state.speed);
  return (
    <DropdownMenuRadioGroup value={String(speed)} onValueChange={(value) => player.setSpeed(Number(value))}>
      {SPEEDS.map((one) => (
        <DropdownMenuRadioItem key={one} value={String(one)} className="tabular-nums" onSelect={inside ? (event) => event.preventDefault() : undefined}>
          {one === 1 ? 'Normal' : one}
        </DropdownMenuRadioItem>
      ))}
    </DropdownMenuRadioGroup>
  );
}

function QualityChoices({ player }: Common) {
  const quality = usePlayer(player, (state) => state.quality);
  const heights = usePlayer(player, (state) => state.heights);
  const height = usePlayer(player, (state) => state.height);
  // A choice made for another video may not exist here; the best below it plays.
  const chosen = quality === 0 ? 0 : (heights.find((one) => one <= quality) ?? heights.at(-1) ?? 0);
  return (
    <DropdownMenuRadioGroup value={String(chosen)} onValueChange={(value) => player.setQuality(Number(value))}>
      <DropdownMenuRadioItem value="0" aria-label="Auto">
        Auto{quality === 0 && height > 0 && <span className="ml-2 text-t-tertiary">{nameOfHeight(height)}</span>}
      </DropdownMenuRadioItem>
      {heights.map((one) => (
        <DropdownMenuRadioItem key={one} value={String(one)}>
          {nameOfHeight(one)}
        </DropdownMenuRadioItem>
      ))}
    </DropdownMenuRadioGroup>
  );
}

const MENU = { side: 'top', align: 'end', className: 'min-w-36' } as const;

export type MenuName = 'speed' | 'quality' | 'audio' | 'settings';
interface Menus {
  open: MenuName | null;
  setOpen: (menu: MenuName | null) => void;
}
const menuProps = ({ open, setOpen }: Menus, name: MenuName) => ({ modal: false, open: open === name, onOpenChange: (next: boolean) => setOpen(next ? name : null) });

function SpeedMenu({ player, menus }: Common & { menus: Menus }) {
  const speed = usePlayer(player, (state) => state.speed);
  return (
    <DropdownMenu {...menuProps(menus, 'speed')}>
      <DropdownMenuTrigger asChild>
        <MediaButton label="Speed" value={speed === 1 ? 'normal' : `${speed}×`} keys="< >" className="w-auto min-w-9 px-2 tabular-nums">
          {speed}×
        </MediaButton>
      </DropdownMenuTrigger>
      <DropdownMenuContent {...MENU}>
        <SpeedChoices player={player} />
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

function QualityMenu({ player, menus }: Common & { menus: Menus }) {
  const none = usePlayer(player, (state) => state.heights.length === 0);
  const height = usePlayer(player, (state) => state.height);
  return (
    <DropdownMenu {...menuProps(menus, 'quality')}>
      <DropdownMenuTrigger asChild>
        <MediaButton label="Quality" keys="Q" disabled={none} className="w-auto min-w-9 px-2 tabular-nums">
          {height > 0 ? nameOfHeight(height) : <Settings2 />}
        </MediaButton>
      </DropdownMenuTrigger>
      <DropdownMenuContent {...MENU}>
        <QualityChoices player={player} />
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

function AudioMenu({ player, card, menus }: Common & { card: Card; menus: Menus }) {
  const dubbed = usePlayer(player, (state) => state.dubbed);
  const voice = usePlayer(player, (state) => state.voice);
  const spoken = usePlayer(player, (state) => state.spokenCaptions);
  if (!dubbed) return null;
  return (
    <DropdownMenu {...menuProps(menus, 'audio')}>
      <DropdownMenuTrigger asChild>
        <MediaButton label="Audio" value={voice === 'english' ? 'English' : 'original'} keys="V">
          <AudioLines />
        </MediaButton>
      </DropdownMenuTrigger>
      <DropdownMenuContent {...MENU}>
        <DropdownMenuRadioGroup value={voice} onValueChange={(value) => player.setVoice(value as 'english' | 'original')}>
          <DropdownMenuRadioItem value="english">English</DropdownMenuRadioItem>
          <DropdownMenuRadioItem value="original">Original</DropdownMenuRadioItem>
        </DropdownMenuRadioGroup>
        <DropdownMenuSeparator />
        <DropdownMenuCheckboxItem checked={spoken} onCheckedChange={player.setSpokenCaptions}>
          Captions in {card.language ? language(card.language) : 'the spoken language'}
        </DropdownMenuCheckboxItem>
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

function CaptionsButton({ player, card, none }: Common & { card: Card; none: boolean }) {
  const foreign = card.subtitleStatus !== null;
  const shown = usePlayer(player, (state) => (foreign ? state.foreignCaptions : state.captions));
  return (
    <MediaButton label="Captions" value={none ? 'not available' : undefined} keys={none ? undefined : 'C'} aria-pressed={shown} onClick={() => player.setCaptions(!shown, foreign)}>
      {none ? <CaptionsOff /> : <CaptionsIcon />}
    </MediaButton>
  );
}

function ListenButton({ player }: Common) {
  const listening = usePlayer(player, (state) => state.listening);
  return (
    <MediaButton label={listening ? 'Watch' : 'Listen'} onClick={() => player.setListening(!listening)}>
      {listening ? <Tv /> : <Headphones />}
    </MediaButton>
  );
}

/** Speed and quality on a small screen, one level down in a single menu. */
function SettingsMenu({ player, menus }: Common & { menus: Menus }) {
  const [level, setLevel] = useState<'speed' | 'quality' | null>(null);
  const speed = usePlayer(player, (state) => state.speed);
  const quality = usePlayer(player, (state) => state.quality);
  const heights = usePlayer(player, (state) => state.heights);
  const { modal, open, onOpenChange } = menuProps(menus, 'settings');
  const go = (to: typeof level) => (event: Event) => {
    event.preventDefault();
    setLevel(to);
  };
  return (
    <DropdownMenu
      modal={modal}
      open={open}
      onOpenChange={(next) => {
        setLevel(null);
        onOpenChange(next);
      }}
    >
      <DropdownMenuTrigger asChild>
        <MediaButton label="Playback settings">
          <Settings2 />
        </MediaButton>
      </DropdownMenuTrigger>
      <DropdownMenuContent {...MENU} className="min-w-52">
        {level === null ? (
          <>
            <DropdownMenuItem onSelect={go('speed')}>
              Speed<span className="ml-auto pl-4 text-t-tertiary">{speed === 1 ? 'Normal' : `${speed}×`}</span>
            </DropdownMenuItem>
            {heights.length > 0 && (
              <DropdownMenuItem onSelect={go('quality')}>
                Quality<span className="ml-auto pl-4 text-t-tertiary">{quality ? nameOfHeight(quality) : 'Auto'}</span>
              </DropdownMenuItem>
            )}
            {player.canFloat() && heights.length > 0 && <DropdownMenuItem onSelect={player.float}>Picture-in-picture</DropdownMenuItem>}
          </>
        ) : (
          <>
            <DropdownMenuLabel>{level === 'speed' ? 'Speed' : 'Quality'}</DropdownMenuLabel>
            {level === 'speed' ? <SpeedChoices player={player} /> : <QualityChoices player={player} />}
          </>
        )}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}

export interface ControlsProps extends Common {
  card: Card;
  chapters: Chapter[];
  segments: Segment[];
  /** The video has nothing to show as captions. */
  noCaptions: boolean;
  /** Too narrow for a button for everything. */
  narrow: boolean;
  full: boolean;
  menus: Menus;
  onFull: () => void;
  onNext: (() => void) | null;
}

export const Controls = memo(function Controls({ player, card, chapters, segments, noCaptions, narrow, full, menus, onFull, onNext }: ControlsProps) {
  const theater = usePlayer(player, (state) => state.theater);
  const listening = usePlayer(player, (state) => state.listening);
  const fullButton = (
    <MediaButton label={full ? 'Exit full screen' : 'Full screen'} keys="F" onClick={onFull}>
      {full ? <Minimize /> : <Maximize />}
    </MediaButton>
  );
  return (
    <div className="px-2 pb-1 sm:px-3">
      <Timeline player={player} chapters={chapters} segments={segments} />
      {narrow && (
        <div className="flex min-w-0 items-center gap-2 px-1">
          <Time player={player} chapters={chapters} />
        </div>
      )}
      <div className="flex items-center">
        <PlayButton player={player} />
        {narrow ? (
          <>
            <MediaButton label="Back 10 seconds" keys="J" onClick={() => player.skip(-10)}>
              <RotateCcw />
            </MediaButton>
            <MediaButton label="Forward 10 seconds" keys="L" onClick={() => player.skip(10)}>
              <RotateCw />
            </MediaButton>
          </>
        ) : (
          <>
            {onNext && (
              <MediaButton label="Next video" keys="Shift + N" onClick={onNext}>
                <SkipForward className="fill-current" />
              </MediaButton>
            )}
            <Volume player={player} />
            <div className="flex min-w-0 items-center gap-3 px-1">
              <Time player={player} chapters={chapters} />
            </div>
          </>
        )}
        <span className="min-w-0 flex-1" />
        <CaptionsButton player={player} card={card} none={noCaptions} />
        <AudioMenu player={player} card={card} menus={menus} />
        {narrow ? (
          <>
            <ListenButton player={player} />
            <SettingsMenu player={player} menus={menus} />
          </>
        ) : (
          <>
            <SpeedMenu player={player} menus={menus} />
            <QualityMenu player={player} menus={menus} />
            <ListenButton player={player} />
            {player.canFloat() && !listening && (
              <MediaButton label="Picture-in-picture" keys="I" onClick={player.float}>
                <PictureInPicture2 />
              </MediaButton>
            )}
            {!full && (
              <MediaButton label="Theater" keys="T" aria-pressed={theater} className="hidden lg:inline-flex" onClick={() => player.setTheater(!theater)}>
                <RectangleHorizontal />
              </MediaButton>
            )}
          </>
        )}
        {fullButton}
      </div>
    </div>
  );
});
