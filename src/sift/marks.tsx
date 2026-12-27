/** Like, dislike, save and watched: shown at once, taken back when the server refuses. */
import { flushSync } from 'react-dom';

import { ToastAction } from '@/components/ui/toast';
import { toast } from '@/hooks/use-toast';
import { api, type Card } from '@/sift/api';
import { why } from '@/sift/ask';
import { changed } from '@/sift/list';

export type Marks = Partial<Pick<Card, 'rating' | 'saved' | 'watched'>>;

const CARDS = '[data-video-id]';
const cards = (): HTMLElement[] => Array.from(document.querySelectorAll<HTMLElement>(CARDS));
const MOVE: KeyframeAnimationOptions = { duration: 280, easing: 'cubic-bezier(0.2, 0, 0, 1)' };

/** Draws `change`, and lets the cards that it moves slide to their new places. */
function moving(change: () => void): void {
  const before = new Map(cards().map((card) => [card.dataset.videoId, card.getBoundingClientRect()]));
  flushSync(change);
  if (window.matchMedia('(prefers-reduced-motion: reduce)').matches) return;
  for (const card of cards()) {
    const was = before.get(card.dataset.videoId);
    const now = card.getBoundingClientRect();
    if (!was) card.animate([{ opacity: 0, transform: 'scale(0.96)' }, {}], MOVE);
    else if (was.left !== now.left || was.top !== now.top || was.width !== now.width) {
      const transform = `translate(${was.left - now.left}px, ${was.top - now.top}px) scale(${was.width / now.width})`;
      card.animate([{ transform, transformOrigin: 'top left' }, { transform: 'none', transformOrigin: 'top left' }], MOVE);
    }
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
