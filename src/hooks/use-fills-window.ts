/**
 * Shows one element over the whole screen.
 *
 * A browser that gives full screen to nothing but its own player, as on an
 * iPhone, shows the element over the whole window instead. The element says
 * itself how it looks then: it is told through the returned `full`.
 */
import { useCallback, useEffect, useState } from 'react';

/** Not in every browser, and not yet in TypeScript's description of them. */
interface More {
  keyboard?: { lock?: (keys: string[]) => Promise<void> };
  orientation?: { lock?: (to: string) => Promise<void>; unlock?: () => void };
}

export function useFillsWindow(element: HTMLElement | null) {
  const [full, setFull] = useState<'screen' | 'window' | null>(null);

  useEffect(() => {
    if (!element) return;
    const changed = () => setFull((now) => (document.fullscreenElement === element ? 'screen' : now === 'screen' ? null : now));
    document.addEventListener('fullscreenchange', changed);
    return () => document.removeEventListener('fullscreenchange', changed);
  }, [element]);

  const enter = useCallback(async () => {
    try {
      await element!.requestFullscreen({ navigationUI: 'hide' });
      // Escape belongs to the page, so that it closes an open menu first.
      await (navigator as More).keyboard?.lock?.(['Escape']).catch(() => {});
      await (window.screen as unknown as More).orientation?.lock?.('landscape').catch(() => {});
    } catch {
      setFull('window');
    }
  }, [element]);

  const leave = useCallback(() => {
    if (document.fullscreenElement) void document.exitFullscreen();
    setFull(null);
  }, []);

  const toggle = useCallback(() => {
    if (full) leave();
    else if (element) void enter();
  }, [full, element, enter, leave]);

  return { full: full !== null, toggle, leave };
}
