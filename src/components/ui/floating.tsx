/**
 * Where menus, tooltips and dialogs are drawn.
 *
 * Usually on the page itself. The browser shows nothing but the one element
 * that is in full screen, so what belongs to that element is drawn inside it.
 */
'use client';

import { createContext, useContext, type ReactNode } from 'react';

const Container = createContext<HTMLElement | null>(null);

/** Everything that floats over `children` is drawn in `container`; on the page while that is null. */
export function FloatingLayer({ container, children }: { container: HTMLElement | null; children: ReactNode }) {
  return <Container.Provider value={container}>{children}</Container.Provider>;
}

export const useFloatingContainer = (): HTMLElement | undefined => useContext(Container) ?? undefined;
