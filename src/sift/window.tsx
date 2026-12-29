/**
 * What Sift's window shows for its address: the lists or a video. On a phone
 * they lie over each other. The lists stay under an open video, and a video
 * that is brought down plays on over the lists as a mini player.
 */
'use client';

import { Suspense, useCallback, useEffect, useMemo, useRef, useState, type CSSProperties } from 'react';

import { usePathname, useSearchParams } from 'next/navigation';

import { useHandheldScreen } from '@/lib/screen-width';
import { cn } from '@/lib/utils';
import { LISTS, VIDEO } from '@/sift/address';
import { whenEnabled } from '@/sift/guard';
import { ROOM } from '@/sift/player/sheet';
import { InFront } from '@/sift/title';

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

function Window() {
  const search = useSearchParams().toString();
  const open = usePathname() === VIDEO;
  const phone = useHandheldScreen();
  /** The address of the video that stays when the lists are opened. */
  const [kept, setKept] = useState<string | null>(null);
  const [moving, setMoving] = useState(false);
  const [room, setRoom] = useState(ROOM);
  /** The lists are drawn under a video once they were seen, or once the video has started. */
  const [started, setStarted] = useState(false);
  /** The address of the lists, for when they are not behind the video. */
  const lists = useRef('');
  const video = open ? search : phone ? kept : null;
  const params = useMemo(() => new URLSearchParams(video ?? ''), [video]);

  useEffect(() => {
    if (open) return;
    lists.current = search;
    setStarted(true);
  }, [open, search]);
  useEffect(() => {
    if (!open && !phone) setKept(null);
  }, [open, phone]);

  const minimise = useCallback(() => {
    const steps = stepsToLists();
    if (steps > 0) window.history.go(-steps);
    else window.history.replaceState(null, '', lists.current ? `${LISTS}?${lists.current}` : LISTS);
  }, []);
  const expand = useCallback(() => window.history.pushState(null, '', `${VIDEO}?${kept}`), [kept]);
  const close = useCallback(() => {
    setKept(null);
    setRoom(ROOM);
  }, []);
  const start = useCallback(() => setStarted(true), []);

  const mini = !open && video !== null;
  return (
    <>
      {(!open || (phone && started)) && (
        <InFront.Provider value={!open}>
          <div
            className={cn(phone ? 'fixed inset-0' : 'contents', open && !moving && 'invisible')}
            style={mini ? ({ '--mini-player': `${room}px` } as CSSProperties) : undefined}
          >
            <Home />
          </div>
        </InFront.Provider>
      )}
      {video !== null && (
        <InFront.Provider value={open}>
          <VideoPage params={params} phone={phone} mini={mini} moving={moving} onMoving={setMoving} onOpen={setKept} onStarted={start} onMinimise={minimise} onExpand={expand} onRoom={setRoom} onClose={close} />
        </InFront.Provider>
      )}
    </>
  );
}

export function SiftWindow() {
  // The address is read while the page is drawn, which only a browser can do.
  return (
    <Suspense fallback={null}>
      <Window />
    </Suspense>
  );
}
