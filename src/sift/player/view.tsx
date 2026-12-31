/** The player of a video: the image, what lies on it, and the controls below it. */
'use client';

import { useEffect, useRef, useState, type MouseEvent } from 'react';

import { ChevronDown, Headphones, ListVideo } from 'lucide-react';

import { FloatingLayer } from '@/components/ui/floating';
import { MediaButton, ON_BLACK } from '@/components/ui/media-controls';
import { useFillsWindow } from '@/hooks/use-fills-window';
import { useSteadyCallback } from '@/hooks/use-steady-callback';
import { cn } from '@/lib/utils';
import { api, type Claim, type Video } from '@/sift/api';
import type { Spoken } from '@/sift/captions';
import { thumbnail } from '@/sift/card';
import { ClaimNote } from '@/sift/player/claim-note';
import { Controls, type MenuName } from '@/sift/player/controls';
import { MiniPlayer } from '@/sift/player/mini';
import { lightOf, usePlayer, type Player, type Segment } from '@/sift/player/player';
import { useMediaSession } from '@/sift/player/session';
import type { useSheet } from '@/sift/player/sheet';
import { ShortcutList, shortcutsOf, useShortcuts } from '@/sift/player/shortcuts';
import { Captions, Failed, hasSubstitute, Said, SegmentNote, SoundOff, Substitute, SubstituteNote, Waiting } from '@/sift/player/stage';
import { Surface } from '@/sift/player/surface';

/** Below this width the controls share one menu. */
const NARROW = 640;
/** What lies on the image goes away after this long without a movement: on a phone, and in full screen. */
const IDLE = 2600;
const NO_CLAIMS: Claim[] = [];
const NO_SHORTCUTS: ReturnType<typeof shortcutsOf> = [];

/** Whether an element is narrower than `width`. */
function useNarrow(element: HTMLElement | null, width: number): boolean {
  const [narrow, setNarrow] = useState(false);
  useEffect(() => {
    if (!element) return;
    const watcher = new ResizeObserver(([entry]) => setNarrow(entry.contentRect.width < width));
    watcher.observe(element);
    return () => watcher.disconnect();
  }, [element, width]);
  return narrow;
}

/** True after a while without `wake`, as long as `may` allows it. */
function useIdle(may: boolean) {
  const [idle, setIdle] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout>>();
  const wake = useSteadyCallback(() => {
    clearTimeout(timer.current);
    setIdle(false);
    if (may) timer.current = setTimeout(() => setIdle(true), IDLE);
  });
  useEffect(() => {
    wake();
    return () => clearTimeout(timer.current);
  }, [may, wake]);
  return { idle: may && idle, wake, rest: () => setIdle(true) };
}

interface VideoPlayerProps {
  player: Player;
  video: Video | null;
  spoken: Spoken;
  onNext: (() => void) | null;
  onSave: () => void;
  /** Told when the player covers the whole window. */
  onFull: (full: boolean) => void;
  /** The image has all of the window, and nothing lies on it. */
  floats: boolean;
  /** On a phone, what brings the player down and up again. */
  sheet: (ReturnType<typeof useSheet> & { mini: boolean; moving: boolean; close: () => void; /** Opens the videos, where the page below is another one. */ toVideos: (() => void) | null }) | null;
}

export function VideoPlayer({ player, video, spoken, onNext, onSave, onFull, floats, sheet }: VideoPlayerProps) {
  const [region, setRegion] = useState<HTMLElement | null>(null);
  const [menu, setMenu] = useState<MenuName | null>(null);
  const [help, setHelp] = useState(false);
  const [segments, setSegments] = useState<Segment[]>([]);
  const [stopped, setStopped] = useState(false);
  const { full, toggle, leave } = useFillsWindow(region);
  const narrow = useNarrow(region, NARROW);
  const paused = usePlayer(player, (state) => state.paused);
  const failure = usePlayer(player, (state) => state.failure);
  const drawn = usePlayer(player, (state) => state.drawn);
  const listening = usePlayer(player, (state) => state.listening);
  const light = usePlayer(player, (state) => lightOf(state.brightness));
  const id = video?.id ?? null;
  const foreign = video !== null && video.subtitleStatus !== null;
  const chapters = video?.chapters ?? [];
  const claims = video?.claims ?? NO_CLAIMS;
  const substitute = video !== null && hasSubstitute(video, failure);
  const noCaptions = spoken.lines !== null && spoken.lines.length === 0;

  const mini = sheet?.mini ?? false;
  const { idle, wake, rest } = useIdle((full || (sheet !== null && !mini)) && !paused && !menu && !help && !failure);
  /** The controls lie on the image in full screen only. */
  const hidesControls = full && idle;
  const away = mini && !sheet!.moving;
  const bare = mini || floats;

  useEffect(() => onFull(full), [full, onFull]);
  useEffect(() => {
    if (mini && full) leave();
  }, [mini, full, leave]);
  useEffect(() => setStopped(false), [id, failure]);

  useEffect(() => {
    setSegments([]);
    if (!id) return;
    let here = true;
    api.segments(id).then(
      (found) => {
        if (!here) return;
        setSegments(found);
        player.setSegments(found);
      },
      // The video plays without them.
      () => {},
    );
    return () => {
      here = false;
    };
  }, [player, id]);

  useMediaSession(player, video, onNext);

  const shortcuts = shortcutsOf(player, chapters, {
    captions: () => {
      const { foreignCaptions, captions } = player.state();
      const shown = !(foreign ? foreignCaptions : captions);
      player.setCaptions(shown, foreign);
      player.say(noCaptions ? 'No captions' : shown ? 'Captions on' : 'Captions off');
    },
    voice: () => {
      if (!player.state().dubbed) return;
      const voice = player.state().voice === 'english' ? 'original' : 'english';
      player.setVoice(voice);
      player.say(voice === 'english' ? 'English audio' : 'Original audio');
    },
    quality: () => setMenu((now) => (now ? null : narrow ? 'settings' : 'quality')),
    full: toggle,
    theater: () => player.setTheater(!player.state().theater),
    next: () => onNext?.(),
    save: onSave,
    help: () => setHelp(true),
  });
  useShortcuts(mini ? NO_SHORTCUTS : shortcuts, () => {
    if (full) leave();
    return full;
  });

  // After a press with the pointer the keys belong to the player again.
  const giveBackFocus = (event: MouseEvent<HTMLElement>) => {
    const pressed = (event.target as Element).closest('button');
    if (event.detail > 0 && pressed && !pressed.hasAttribute('aria-haspopup')) region?.focus({ preventScroll: true });
  };

  const press = () => {
    region?.focus({ preventScroll: true });
    player.toggle();
  };
  // A finger has nothing to move over the image, so a tap shows what lies on it.
  const showControls = () => {
    region?.focus({ preventScroll: true });
    if (idle) wake();
    else rest();
  };

  const poster = video && thumbnail(video, true);
  return (
    <section
      ref={setRegion}
      tabIndex={-1}
      aria-label="Video player"
      data-full={full || undefined}
      className={cn(ON_BLACK.bar, 'relative flex w-full flex-col outline-none', full && 'fixed inset-0 z-50 h-full', hidesControls && 'cursor-none')}
      onPointerMove={(event) => event.pointerType === 'mouse' && wake()}
      onKeyDown={wake}
      // A press on a control below the image is not meant for what lies on it.
      onFocus={(event) => (full || event.target.matches(':focus-visible')) && wake()}
      onClick={giveBackFocus}
    >
      <FloatingLayer container={full ? region : null}>
        <div
          ref={sheet?.setImage}
          className={cn(
            'relative overflow-hidden',
            full ? 'min-h-0 w-full flex-1' : 'mx-auto aspect-video',
            // As wide as the image itself, which is all that the mini player shows.
            !full && (sheet ? 'z-20 w-[min(100%,calc(var(--stage-height)*16/9))]' : 'max-h-[var(--stage-height)] w-full'),
            mini && 'pointer-events-none',
            floats && 'visible fixed inset-0 z-20 !size-full !transform-none !transition-none',
          )}
        >
          <div data-player-media="" className={cn('absolute inset-0', floats && 'bg-black')} style={full && light !== 1 ? { filter: `brightness(${light})` } : undefined}>
            {poster && (listening || !drawn) && !substitute && (
              // eslint-disable-next-line @next/next/no-img-element
              <img src={poster} alt="" referrerPolicy="no-referrer" className={cn('absolute inset-0 size-full object-contain', listening && 'opacity-40')} />
            )}
            <div ref={player.attach} className={cn('absolute inset-0 [&>video]:size-full [&>video]:object-contain', !drawn && 'opacity-0')} />
          </div>
          {listening && <Headphones aria-hidden="true" className="absolute inset-0 m-auto size-16 text-white/80" />}
          <Surface player={player} full={full} onClick={press} onDoubleClick={toggle} onTap={full || sheet ? showControls : press} pull={sheet?.pull ?? null} />
          {video && (
            <>
              {!bare && (
                <>
                  <Captions player={player} card={video} spoken={spoken} raised={full && !idle} />
                  <Waiting player={player} card={video} />
                  <SegmentNote player={player} raised={full && !idle} />
                  {!failure && <ClaimNote key={video.id} player={player} claims={claims} />}
                </>
              )}
              {failure && !substitute && <Failed player={player} card={video} failure={failure} />}
              {substitute && !stopped && <Substitute key={video.id} card={video} player={player} onStopped={() => setStopped(true)} />}
            </>
          )}
          {!bare && (
            // One below the other, which leaves a phone room for a claim beside them.
            <div className="pointer-events-none absolute left-2 top-2 flex flex-col gap-2 [&>*]:pointer-events-auto sm:left-3 sm:top-3">
              {video && !failure && !hidesControls && <SoundOff player={player} always={narrow} />}
              {sheet && (
                // Out of sight, but not gone: a screen reader has no image to tap.
                <div className={cn('flex flex-col gap-2 transition-opacity duration-200 motion-reduce:transition-none', idle && '!pointer-events-none opacity-0')}>
                  <MediaButton label="Minimize" onClick={sheet.minimise} className={ON_BLACK.box}>
                    <ChevronDown />
                  </MediaButton>
                  {sheet.toVideos && (
                    <MediaButton label="Videos" onClick={sheet.toVideos} className={ON_BLACK.box}>
                      <ListVideo />
                    </MediaButton>
                  )}
                </div>
              )}
            </div>
          )}
          <Said player={player} />
        </div>
        {sheet && (
          <MiniPlayer player={player} video={video} hidden={!mini && !sheet.moving} passive={failure !== null} hold={sheet.hold} onExpand={sheet.expand} onClose={sheet.close} setBar={sheet.setBar} />
        )}
        {video && substitute && failure ? (
          !away && <SubstituteNote player={player} card={video} failure={failure} stopped={stopped} />
        ) : (
          <div className={cn(full ? cn(ON_BLACK.over, 'absolute inset-x-0 bottom-0 pt-10 transition-opacity duration-200') : ON_BLACK.bar, hidesControls && 'pointer-events-none opacity-0', away && 'invisible')}>
            {video && (
              <Controls
                player={player}
                card={video}
                chapters={chapters}
                segments={segments}
                claims={claims}
                noCaptions={noCaptions}
                narrow={narrow}
                full={full}
                menus={{ open: menu, setOpen: setMenu }}
                onFull={toggle}
                onNext={onNext}
              />
            )}
          </div>
        )}
        <ShortcutList shortcuts={shortcuts} open={help} onOpenChange={setHelp} />
      </FloatingLayer>
    </section>
  );
}
