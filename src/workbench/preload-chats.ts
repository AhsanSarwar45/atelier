'use client';

/** When the chat list reads a chat ahead of the click that opens it. */

import { preloadChat } from '@/workbench/use-session';

/** A pointer resting on a row this long means to open it; one passing over does not. */
export const HOVER_PRELOAD_MS = 50;
/** How many of the list's first chats are read once the page is idle. */
export const IDLE_PRELOADS = 5;

let hovering: ReturnType<typeof setTimeout> | null = null;

export function cancelPreload(): void {
  if (hovering !== null) clearTimeout(hovering);
  hovering = null;
}

export function preloadSoon(id: string | null | undefined): void {
  cancelPreload();
  if (!id) return;
  hovering = setTimeout(() => {
    hovering = null;
    void preloadChat(id);
  }, HOVER_PRELOAD_MS);
}

export function preloadNow(id: string | null | undefined): void {
  cancelPreload();
  if (id) void preloadChat(id);
}

/** Reads these chats one at a time while the page is idle. Returns its stop. */
export function preloadWhenIdle(ids: readonly string[]): () => void {
  let stopped = false;
  const idle = () => new Promise<void>((resolve) => {
    if (typeof window.requestIdleCallback === 'function') window.requestIdleCallback(() => resolve(), { timeout: 5_000 });
    else setTimeout(resolve, 200);
  });
  void (async () => {
    for (const id of ids) {
      await idle();
      if (stopped || document.hidden) return;
      await preloadChat(id);
    }
  })();
  return () => { stopped = true; };
}
