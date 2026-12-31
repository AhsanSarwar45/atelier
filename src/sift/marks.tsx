/** Like, dislike, save and watched: shown at once, taken back when the server refuses. */
import { flushSync } from 'react-dom';

import { ToastAction } from '@/components/ui/toast';
import { toast } from '@/hooks/use-toast';
import { animateAction, motionAllowed } from '@/lib/interaction-motion';
import { api, type Card } from '@/sift/api';
import { why } from '@/sift/ask';
import { changed } from '@/sift/list';

export type Marks = Partial<Pick<Card, 'rating' | 'saved' | 'watched'>>;

const CARDS = '[data-video-id]';
const cards = (): HTMLElement[] => Array.from(document.querySelectorAll<HTMLElement>(CARDS));
const movements = new WeakMap<HTMLElement, Animation>();

/** Draws `change`, and lets the cards that it moves slide to their new places. */
function moving(change: () => void): void {
  if (!motionAllowed()) return flushSync(change);
  // Saved and Watched can both show the same video.
  const before = new Map(cards().map((card) => [card, card.getBoundingClientRect()]));
  for (const card of before.keys()) movements.get(card)?.cancel();
  flushSync(change);
  const after = cards().map(card => ({ card, now: card.getBoundingClientRect() }));
  for (const { card, now } of after) {
    const was = before.get(card);
    if (!now.width || (was && was.left === now.left && was.top === now.top && was.width === now.width)) continue;
    const from = was
      ? { translate: `${was.left - now.left}px ${was.top - now.top}px`, scale: String(was.width / now.width), transformOrigin: 'top left' }
      : { opacity: 0, scale: '.96' };
    const motion = animateAction(card, 'mark', [from, { translate: '0 0', scale: '1', transformOrigin: from.transformOrigin }]);
    if (motion) movements.set(card, motion);
  }
}

const failed = (error: unknown) => toast({ title: 'Couldn’t save the change.', description: why(error), variant: 'destructive' });

/** Marks a video of a list. One that leaves For you can be brought back. */
export async function markCard(card: Card, next: Marks): Promise<void> {
  const at = cards().findIndex((one) => one.dataset.videoId === card.id);
  const focused = cards()[at]?.contains(document.activeElement);
  let undo = () => {};
  moving(() => {
    undo = changed({ id: card.id, ...next });
  });
  const left = at >= 0 && !cards().some((one) => one.dataset.videoId === card.id);
  if (left) {
    // The keyboard goes on with the card that took the place.
    const following = cards()[Math.min(at, cards().length - 1)];
    if (focused) following?.querySelector('a')?.focus({ preventScroll: true });
    const was: Marks = Object.fromEntries(Object.keys(next).map((name) => [name, card[name as keyof Marks]]));
    const restore = () => {
      moving(undo);
      void api.mark(card.id, was).catch(failed);
    };
    toast({ title: 'Removed from For you', action: <ToastAction altText="Undo" onClick={restore}>Undo</ToastAction> });
  }
  try {
    await api.mark(card.id, next);
  } catch (error) {
    moving(undo);
    failed(error);
  }
}
