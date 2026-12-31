/**
 * The Android app has two icons, Atelier's and, while Sift is enabled, Sift's.
 * Each opens its side where it was left. The app keeps these addresses and says
 * which icon was pressed; what is on which side is known only here.
 */
'use client';

import { useEffect } from 'react';


import { useRouter } from '@/hooks/use-router';
import { useSteadyCallback } from '@/hooks/use-steady-callback';
import { useSift } from '@/sift/enabled';
import { hearAndroidApp, tellAndroidApp } from '@/workbench/android-app';

interface Sides {
  /** What the icon of a side opens, or null where that stays as it was. */
  sift: string | null;
  atelier: string | null;
  /** What shows now: a page of Atelier, a page of Sift, or a video that is open over a page of Atelier. */
  shows: 'atelier' | 'sift' | 'video over atelier';
}

export function useAppIcons({ sift, atelier, shows }: Sides): void {
  const router = useRouter();
  const { data: { enabled }, loaded, error } = useSift();
  const known = loaded && !error;
  useEffect(() => { if (known) tellAndroidApp({ type: 'sift', enabled }); }, [known, enabled]);
  useEffect(() => { if (sift !== null) tellAndroidApp({ type: 'left', side: 'sift', href: sift }); }, [sift]);
  useEffect(() => { if (atelier !== null) tellAndroidApp({ type: 'left', side: 'atelier', href: atelier }); }, [atelier]);

  const press = useSteadyCallback((side: 'atelier' | 'sift', href: string) => {
    if (side === 'sift') {
      if (enabled && shows === 'atelier') router.push(href);
    } else if (shows === 'sift') router.push(href);
    // Its entry of the history is the one the video was opened with.
    else if (shows === 'video over atelier') window.history.back();
  });
  useEffect(() => hearAndroidApp((said) => { if (said.type === 'side') press(said.side, said.href); }), [press]);
}
