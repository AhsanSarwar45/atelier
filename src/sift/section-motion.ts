import { useLayoutEffect, useRef } from 'react';

import { animateAction, motionAllowed } from '@/lib/interaction-motion';
import type { View } from '@/sift/address';
import { SECTIONS } from '@/sift/sections';

const order = (view: View) => SECTIONS.findIndex(section => section.view === view);

// Only an explicit tab change starts a transition. The grid may be waiting
// for data or its first measurement. Stop watching once the cards appear.
export function useSectionMotion(view: View) {
  const main = useRef<HTMLElement>(null);
  const selected = useRef<{ view: View; direction: number }>();
  useLayoutEffect(() => {
    const change = selected.current;
    selected.current = undefined;
    const root = main.current;
    if (!root || change?.view !== view || !motionAllowed()) return;

    const ready = () => {
      const cards = Array.from(root.querySelectorAll<HTMLElement>('[data-sift-card]'));
      if (!cards.length || cards[0].closest('[aria-busy="true"]')) return false;
      const bounds = root.getBoundingClientRect();
      const visible = cards.map(card => ({ card, box: card.getBoundingClientRect() }))
        .filter(({ box }) => box.width && box.height && box.right > bounds.left && box.left < bounds.right &&
          box.bottom > bounds.top && box.top < bounds.bottom);
      if (!visible.length) return false;
      // Sweep across each row in the direction of travel. Bound the delay
      // even on a large display or a library with several shelves.
      for (const { card, box } of visible) {
        const x = change.direction > 0 ? box.left - bounds.left : bounds.right - box.right;
        const delay = Math.min(90, Math.max(0, Math.round(x * .045 + (box.top - bounds.top) * .075)));
        animateAction(card, 'section-card', [
          { translate: `${change.direction * 16}px 9px`, scale: '.965', opacity: .15 },
          { translate: '0 0', scale: '1', opacity: 1 },
        ], 240, delay);
      }
      return true;
    };
    // Input ends the wait for late data. Let cards already in motion finish
    // in place so pressing one never snaps the entire grid into view.
    if (ready()) return;
    const observer = new MutationObserver(() => { if (ready()) stop(); });
    const stop = () => {
      observer.disconnect();
      clearTimeout(timeout);
      root.removeEventListener('pointerdown', stop, true);
      root.removeEventListener('wheel', stop);
    };
    const timeout = setTimeout(stop, 5000);
    observer.observe(root, { childList: true, subtree: true, attributes: true, attributeFilter: ['aria-busy'] });
    root.addEventListener('pointerdown', stop, true);
    root.addEventListener('wheel', stop, { passive: true });
    return stop;
  }, [view]);
  return {
    main,
    select(next: View) {
      selected.current = { view: next, direction: Math.sign(order(next) - order(view)) };
    },
  };
}
