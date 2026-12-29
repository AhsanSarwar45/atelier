'use client';

import { useSyncExternalStore } from 'react';

/**
 * Whether the device's main pointer is a finger. The same question the 44px
 * touch targets in `globals.css` ask, so a laptop with a touch screen and a
 * trackpad is not one.
 */
const TOUCH_SCREEN = '(pointer: coarse)';

function watchTouchScreen(heard: () => void) {
  const watched = window.matchMedia?.(TOUCH_SCREEN);
  watched?.addEventListener('change', heard);
  return () => watched?.removeEventListener('change', heard);
}

/** Read once, inside an event handler. */
export function isTouchScreen(): boolean {
  return Boolean(window.matchMedia?.(TOUCH_SCREEN).matches);
}

/** Read while rendering, and kept up to date. */
export function useTouchScreen(): boolean {
  return useSyncExternalStore(watchTouchScreen, isTouchScreen, () => false);
}
