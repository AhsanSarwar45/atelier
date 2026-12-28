/** What is said in a video, for the captions over the image and for the transcript. */
'use client';

import { useCallback, useEffect, useState } from 'react';

import { api, type CaptionLine, type Video } from '@/sift/api';
import { why } from '@/sift/ask';

export interface Spoken {
  /** Null until they are loaded. */
  lines: CaptionLine[] | null;
  language: string | null;
  error: string | null;
  refetch: () => void;
}

/** How often the lines are loaded again while they are being translated. */
const TRANSLATING = 4000;
const NOTHING = { id: '', lines: null, language: null, error: null };

/** Whether lines are being translated now. A translation that waits has no account that can start it. */
export const isTranslating = (video: Pick<Video, 'subtitleStatus'>): boolean => video.subtitleStatus === 'translating';
export const isUntranslated = (video: Pick<Video, 'subtitleStatus'>): boolean => video.subtitleStatus === 'waiting' || isTranslating(video);

export function useCaptions(video: Video | null): Spoken {
  const [spoken, setSpoken] = useState<Omit<Spoken, 'refetch'> & { id: string }>(NOTHING);
  const [again, setAgain] = useState(0);
  const id = video?.id ?? '';
  const status = video?.subtitleStatus ?? null;
  const translating = !!video && isUntranslated(video);
  // New lines exist after the video was scored, too.
  const source = video?.transcriptSource ?? null;

  useEffect(() => {
    if (!id) return;
    const controller = new AbortController();
    const load = () =>
      api.captions(id, controller.signal).then(
        ({ lines, language }) => setSpoken({ id, lines, language, error: null }),
        (error: unknown) => {
          if (!controller.signal.aborted) setSpoken((now) => ({ ...(now.id === id ? now : NOTHING), id, error: why(error) }));
        },
      );
    void load();
    const turns = translating ? setInterval(() => document.visibilityState === 'visible' && void load(), TRANSLATING) : undefined;
    return () => {
      controller.abort();
      clearInterval(turns);
    };
  }, [id, status, translating, source, again]);

  const refetch = useCallback(() => setAgain((now) => now + 1), []);
  const { id: of, ...rest } = spoken;
  return { ...(of === id ? rest : NOTHING), refetch };
}

/** The last line that begins at or before `at`, or −1. */
export function lineAt(lines: CaptionLine[], at: number): number {
  let [low, high] = [0, lines.length];
  while (low < high) {
    const middle = (low + high) >> 1;
    if (lines[middle].start <= at + 0.05) low = middle + 1;
    else high = middle;
  }
  return low - 1;
}

/** A caption stays at least this long, and a little longer than it is spoken. */
const LEAST = 1;
const LONGER = 0.4;

/** The line that is shown as a caption at `at`, or −1. */
export function captionAt(lines: CaptionLine[], at: number): number {
  const index = lineAt(lines, at);
  if (index < 0) return -1;
  const { start, end } = lines[index];
  return at < Math.max(end + LONGER, start + LEAST) ? index : -1;
}
