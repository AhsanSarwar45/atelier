/** The controls outside the page: the lock screen, headphones and media keys. */
'use client';

import { useEffect } from 'react';

import type { Card } from '@/sift/api';
import { thumbnail } from '@/sift/card';
import { usePlayer, type Player } from '@/sift/player/player';
import { titleOf } from '@/sift/words';

const JUMP = 10;

export function useMediaSession(player: Player, video: Card | null, onNext: (() => void) | null): void {
  const paused = usePlayer(player, (state) => state.paused);
  const speed = usePlayer(player, (state) => state.speed);
  const total = usePlayer(player, (state) => (state.phase === 'ready' ? state.total : 0));
  const session = typeof navigator !== 'undefined' && 'mediaSession' in navigator ? navigator.mediaSession : null;

  const title = video && titleOf(video);
  const artist = video?.channel ?? '';
  const image = video && thumbnail(video, true);
  useEffect(() => {
    if (!session || !title) return;
    session.metadata = new MediaMetadata({ title, artist, artwork: image ? [{ src: image }] : [] });
    return () => {
      session.metadata = null;
    };
  }, [session, title, artist, image]);

  useEffect(() => {
    if (session) session.playbackState = paused ? 'paused' : 'playing';
  }, [session, paused]);

  // The system counts on by itself from what it was told last.
  useEffect(() => {
    if (!session?.setPositionState || total <= 0) return;
    let last = { at: -100, told: 0 };
    const tell = () => {
      const at = Math.min(total, Math.max(0, player.at()));
      const now = performance.now();
      const expected = last.at + (paused ? 0 : ((now - last.told) / 1000) * speed);
      if (Math.abs(at - expected) < 1) return;
      last = { at, told: now };
      session.setPositionState({ duration: total, playbackRate: speed, position: at });
    };
    tell();
    return player.clock.subscribe(tell);
  }, [session, player, total, speed, paused]);

  useEffect(() => {
    if (!session) return;
    const acts: Partial<Record<MediaSessionAction, MediaSessionActionHandler | null>> = {
      play: () => player.play(),
      pause: () => player.pause(),
      seekbackward: ({ seekOffset }) => player.seek(player.at() - (seekOffset ?? JUMP)),
      seekforward: ({ seekOffset }) => player.seek(player.at() + (seekOffset ?? JUMP)),
      seekto: ({ seekTime }) => seekTime !== undefined && player.seek(seekTime),
      nexttrack: onNext,
    };
    const set = (action: string, handler: MediaSessionActionHandler | null) => {
      try {
        session.setActionHandler(action as MediaSessionAction, handler);
      } catch {
        // This browser does not have this one.
      }
    };
    Object.entries(acts).forEach(([action, handler]) => set(action, handler ?? null));
    return () => Object.keys(acts).forEach((action) => set(action, null));
  }, [session, player, onNext]);
}
