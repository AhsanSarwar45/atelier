/**
 * What the app calls a phone, in one place.
 *
 * The boundary is Tailwind's `md` (768px), which is where every phone sheet in
 * the app already switches: the chat's two rails, the Files tab's tree, and the
 * agent-files browser's own two columns are all written `md:`. It used to say
 * `sm` (640px) here while the CSS said `md`, so between 640 and 767 a rail
 * decided by this file that it was on a wide screen and defaulted itself OPEN,
 * and the CSS then drew it as a fixed sheet over the reading — the app giving
 * two answers to one question (bw-e3dw.9).
 *
 * `md` is also the only stop that clears the Files tab's arithmetic: a 288px
 * rail beside a 320px minimum viewer needs 608px before both can be honoured.
 *
 * Anything asking "is this a phone" asks here. The case beside this file fails
 * a source file that reaches for `matchMedia` with a width of its own.
 */
'use client';

import { useEffect, useState, useSyncExternalStore } from 'react';

export const PHONE_SCREEN = '(max-width: 767px)';
export const NOT_PHONE_SCREEN = '(min-width: 768px)';
/** A phone however it is held: turned on its side it is wider than `md`, but has little height. */
const HANDHELD_SCREEN = `${PHONE_SCREEN}, (max-height: 500px) and (pointer: coarse)`;

export function isPhoneScreen(): boolean {
  return typeof window !== 'undefined' && Boolean(window.matchMedia?.(PHONE_SCREEN).matches);
}

/**
 * The same answer, watched rather than asked once.
 *
 * `isPhoneScreen` reads the width at the moment of a press, which is all a
 * handler needs. A layout that a width DECIDES has to change when the width
 * does — a rotated phone still drawing itself by the answer it had on the way
 * in is the same disagreement between the app and its own CSS that this file
 * was written to end (bw-e3dw.9). It starts false so the server and the first
 * client frame draw the same thing.
 */
export function usePhoneScreen(): boolean {
  const [phone, setPhone] = useState(false);

  useEffect(() => {
    const watched = window.matchMedia?.(PHONE_SCREEN);
    if (!watched) return;
    const heard = () => setPhone(watched.matches);
    heard();
    watched.addEventListener('change', heard);
    return () => watched.removeEventListener('change', heard);
  }, []);

  return phone;
}

function watchHandheldScreen(heard: () => void) {
  const watched = window.matchMedia?.(HANDHELD_SCREEN);
  watched?.addEventListener('change', heard);
  return () => watched?.removeEventListener('change', heard);
}

/** Whether this is a phone, upright or on its side, for a screen that is laid out for one in both. */
export function useHandheldScreen(): boolean {
  return useSyncExternalStore(watchHandheldScreen, () => Boolean(window.matchMedia?.(HANDHELD_SCREEN).matches), () => false);
}
