'use client';

import { useCallback, useEffect, useRef } from 'react';

import { useSteadyCallback } from '@/hooks/use-steady-callback';

/**
 * Gives an open window its own history entry, so that Back, which on a phone is
 * a button or a swipe, closes the window and not the page below it.
 *
 * `onBack` closes the window, or returns false to stay open. The function that
 * is returned goes back, and every way out of the window has to be it: a window
 * closed any other way leaves its entry behind.
 */
export function useBackCloses(onBack: () => boolean): () => void {
  const answer = useSteadyCallback(onBack);
  const entered = useRef(false);
  /** On its way back already, which a second press must not take a page further. */
  const leaving = useRef(false);
  useEffect(() => {
    // Next keeps the page's own state in the entry, and needs it in this one.
    // eslint-disable-next-line no-restricted-properties -- the address stays the same
    const enter = () => window.history.pushState(window.history.state, '');
    // Once: React runs an effect twice while the app is developed.
    if (!entered.current) enter();
    entered.current = true;
    const back = () => {
      leaving.current = false;
      if (!answer()) enter();
    };
    window.addEventListener('popstate', back);
    return () => window.removeEventListener('popstate', back);
  }, [answer]);
  return useCallback(() => {
    if (leaving.current) return;
    leaving.current = true;
    window.history.back();
  }, []);
}
