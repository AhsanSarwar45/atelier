/**
 * The window in which the Android app shows a video over other apps
 * (picture-in-picture). The app opens it by itself when the user leaves while a
 * video plays, so it is told beforehand. A browser has nothing of this.
 */
'use client';

import { useEffect, useState } from 'react';

import { usePlayer, type Player } from '@/sift/player/player';
import { hearAndroidApp, tellAndroidApp, useInsideAndroidApp } from '@/workbench/android-app';

/** How often the place of the image is read, in milliseconds. The window grows out of it. */
const READ_EVERY = 1000;

/** Whether Atelier is that window now. */
export function useFloats(): boolean {
  const [floats, setFloats] = useState(false);
  useEffect(() => hearAndroidApp((said) => { if (said.type === 'floating') setFloats(said.floating); }), []);
  return floats;
}

export function useFloatingWindow(player: Player, floats: boolean): void {
  const inside = useInsideAndroidApp();
  const playing = usePlayer(player, (state) => state.drawn && !state.paused && !state.listening);

  useEffect(() => {
    if (!inside) return;
    let told = '';
    const tell = () => {
      const { box, ...size } = player.image();
      // The app goes back to where the image was before.
      const message = { type: 'video', playing, ...size, ...(!floats && { box }) } as const;
      const text = JSON.stringify(message);
      if (text !== told) tellAndroidApp(message);
      told = text;
    };
    tell();
    if (!playing) return;
    const timer = setInterval(tell, READ_EVERY);
    return () => clearInterval(timer);
  }, [inside, player, playing, floats]);

  useEffect(() => {
    if (!inside) return;
    const stop = hearAndroidApp((said) => {
      if (said.type !== 'playback') return;
      if (said.play) player.play();
      else player.pause();
    });
    return () => {
      stop();
      tellAndroidApp({ type: 'video', playing: false, width: 0, height: 0 });
    };
  }, [inside, player]);
}
