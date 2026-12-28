/** Videos made ready before they are opened, so that they start at once. */
import { api } from '@/sift/api';

/** The pointer rests this long on a video before it is prepared. */
const REST = 120;
/** One video is prepared again only after its links may have expired. */
const AGAIN = 30 * 60_000;
/** Between two videos of a list that is only being looked at. */
const APART = 1500;

const done = new Map<string, number>();
let resting: ReturnType<typeof setTimeout> | undefined;

export function prepare(id: string): void {
  if (Date.now() - (done.get(id) ?? -AGAIN) < AGAIN) return;
  done.set(id, Date.now());
  void import('@/sift/video-page').catch(() => {});
  // The video says why when it is opened.
  void api.prepare(id).catch(() => done.delete(id));
}

export function pointedAt(id: string): void {
  clearTimeout(resting);
  resting = setTimeout(() => prepare(id), REST);
}
export const pointedAway = (): void => clearTimeout(resting);

/** Prepares these one after the other while the page is looked at. Returns how to stop. */
export function prepareFirst(ids: string[]): () => void {
  const left = [...ids];
  const next = () => {
    if (document.visibilityState !== 'visible') return;
    const id = left.shift();
    if (id) prepare(id);
    else clearInterval(turns);
  };
  const turns = setInterval(next, APART);
  return () => clearInterval(turns);
}
