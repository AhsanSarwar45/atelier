/**
 * What Sift shows in the window: its lists or a video. On a phone they lie over
 * each other. The lists stay under an open video, and a video that is brought
 * down plays on as a mini player over every page of Atelier. It is opened again
 * where it is, so the page below it stays as it was.
 */
'use client';

import { Suspense, useCallback, useEffect, useMemo, useRef, useState, type MouseEvent, type ReactNode } from 'react';

import { usePathname, useSearchParams } from 'next/navigation';

import { useRouter } from '@/hooks/use-router';
import { useSteadyCallback } from '@/hooks/use-steady-callback';
import { useHandheldScreen } from '@/lib/screen-width';
import { pushAddress } from '@/lib/unsaved';
import { cn } from '@/lib/utils';
import { useAppIcons } from '@/sift/app-icons';
import { useSift } from '@/sift/enabled';
import { whenEnabled } from '@/sift/guard';
import { LISTS, VIDEO, type ChangeAddress } from '@/sift/paths';
import { InFront } from '@/sift/title';
import { hearAndroidApp } from '@/workbench/android-app';

const Home = whenEnabled(() => import('@/sift/home').then((m) => m.Home));
const VideoPage = whenEnabled(() => import('@/sift/video-page').then((m) => m.VideoPage), ({ phone }) => !phone);

interface Entry {
  url: string | null;
  index: number;
  sameDocument: boolean;
}

/** How many steps back the lists are, or 0 where a step back would load the page again and end the video. */
function stepsToLists(): number {
  const history = (window as { navigation?: { currentEntry: Entry | null; entries: () => Entry[] } }).navigation;
  if (!history?.currentEntry) return 0;
  const { index } = history.currentEntry;
  for (const entry of history.entries().slice(0, index).reverse()) {
    const path = entry.sameDocument && entry.url ? new URL(entry.url).pathname : null;
    if (path === LISTS) return index - entry.index;
    if (path !== VIDEO) return 0;
  }
  return 0;
}

/** Whether Atelier is the window now in which the Android app shows a video over other apps. */
function useFloats(): boolean {
  const [floats, setFloats] = useState(false);
  useEffect(() => hearAndroidApp((said) => { if (said.type === 'floating') setFloats(said.floating); }), []);
  return floats;
}

const at = (path: string, search: string) => (search ? `${path}?${search}` : path);

function Window({ onCover }: { /** Told whether an open video hides the page of Atelier below it. */ onCover: (covers: boolean) => void }) {
  const search = useSearchParams().toString();
  const path = usePathname();
  const router = useRouter();
  const onLists = path === LISTS;
  const onVideo = path === VIDEO;
  const phone = useHandheldScreen();
  const { enabled, error } = useSift().data;
  const runs = enabled && !error;
  /** The address of the video that stays when another page is opened. */
  const [kept, setKept] = useState<string | null>(null);
  /** It is open over a page that is not Sift's, whose address stays. */
  const [over, setOver] = useState(false);
  const [moving, setMoving] = useState(false);
  /** What a page leaves free at its end for the mini player. */
  const [room, setRoom] = useState(0);
  /** The lists are drawn under a video once they were seen, or once the video has started. */
  const [started, setStarted] = useState(false);
  /** The address of the lists, for when they are not behind the video. */
  const lists = useRef('');
  /** What of Sift was last in front. */
  const [front, setFront] = useState<typeof LISTS | typeof VIDEO | null>(null);
  const video = onVideo ? search : phone && runs ? kept : null;
  const params = useMemo(() => new URLSearchParams(video ?? ''), [video]);
  const mini = !onVideo && !over && video !== null;
  const floats = useFloats() && video !== null;

  useEffect(() => {
    if (!onLists) return;
    lists.current = search;
    setStarted(true);
  }, [onLists, search]);
  const gone = video === null;
  useEffect(() => {
    if (!gone) return;
    setKept(null);
    setMoving(false);
  }, [gone]);
  // Another page is opened below it, or Back is pressed.
  useEffect(() => setOver(false), [path, search, gone]);
  useEffect(() => {
    if (!over) return;
    const down = () => setOver(false);
    window.addEventListener('popstate', down);
    return () => window.removeEventListener('popstate', down);
  }, [over]);

  useEffect(() => {
    if (onLists) setFront(LISTS);
    else if (onVideo || over) setFront(VIDEO);
  }, [onLists, onVideo, over]);
  const left = front === VIDEO ? video : onLists ? search : lists.current;
  useAppIcons({
    sift: front && left !== null ? at(front, left) : null,
    atelier: onLists || onVideo ? null : at(path, search),
    shows: onLists || onVideo ? 'sift' : over ? 'video over atelier' : 'atelier',
  });

  const covers = floats || (over && !gone && !moving);
  useEffect(() => {
    onCover(covers);
    return () => onCover(false);
  }, [covers, onCover]);
  useEffect(() => {
    if (!mini) return;
    const { style } = document.documentElement;
    style.setProperty('--mini-player', `${room}px`);
    return () => void style.removeProperty('--mini-player');
  }, [mini, room]);

  const minimise = useSteadyCallback(() => {
    const steps = over ? 1 : stepsToLists();
    if (steps > 0) window.history.go(-steps);
    else window.history.replaceState(null, '', at(LISTS, lists.current));
  });
  /** In place of the open video, so that Back from the videos is the page it was opened over. */
  const toVideos = useSteadyCallback(() => router.replace(at(LISTS, lists.current)));
  const expand = useSteadyCallback(() => {
    // The entry is for Back, which brings the video down. The page stays.
    // eslint-disable-next-line no-restricted-properties
    window.history.pushState(null, '', onLists ? `${VIDEO}?${kept}` : undefined);
    setOver(!onLists);
  });
  const show = useSteadyCallback((next: string) => {
    if (onVideo) pushAddress(`${VIDEO}?${next}`);
    else setKept(next);
  });
  const change = useSteadyCallback<Parameters<ChangeAddress>, void>((edit) => {
    const address = new URLSearchParams(onVideo ? window.location.search : (kept ?? ''));
    edit(address);
    if (onVideo) window.history.replaceState(null, '', `${VIDEO}?${address}`);
    else setKept(address.toString());
  });
  /** Over a page of Atelier, a link to another video changes only the video, and one to a page brings it down. */
  const follow = (event: MouseEvent) => {
    const link = (event.target as Element).closest('a');
    if (!over || !link || link.target || link.origin !== window.location.origin) return;
    if (link.pathname !== VIDEO) return setOver(false);
    event.preventDefault();
    show(link.search.slice(1));
  };
  const close = useCallback(() => {
    setKept(null);
    setFront(LISTS);
  }, []);
  const start = useCallback(() => setStarted(true), []);

  return (
    <>
      {(onLists || (onVideo && phone && started)) && (
        <InFront.Provider value={onLists}>
          <div className={cn(phone ? 'fixed inset-0' : 'contents', (floats || (onVideo && !moving)) && 'invisible')}>
            <Home />
          </div>
        </InFront.Provider>
      )}
      {video !== null && (
        <InFront.Provider value={onVideo}>
          <div className="contents" onClickCapture={follow}>
            <VideoPage params={params} phone={phone} mini={mini} moving={moving} floats={floats} onMoving={setMoving} onAddress={change} onShow={show} onOpen={setKept} onStarted={start} onMinimise={minimise} onVideos={over ? toVideos : null} onExpand={expand} onRoom={setRoom} onClose={close} />
          </div>
        </InFront.Provider>
      )}
    </>
  );
}

/** Around every page of Atelier. */
export function SiftWindow({ children }: { children: ReactNode }) {
  const [covered, setCovered] = useState(false);
  return (
    <>
      {/* The address is read while the page is drawn, which only a browser can do. */}
      <Suspense fallback={null}>
        <Window onCover={setCovered} />
      </Suspense>
      <div className={cn('contents', covered && 'invisible')}>{children}</div>
    </>
  );
}
