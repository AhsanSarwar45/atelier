/**
 * The open page's own buttons. On a wide screen they stand beside the page's
 * heading, which the settings screen draws; on a phone, above the page.
 */
'use client';

import { createContext, useContext, type ReactNode } from 'react';

import { createPortal } from 'react-dom';

import { usePhoneScreen } from '@/lib/screen-width';

export const PageActionsPlace = createContext<HTMLElement | null>(null);

export function PageActions({ children }: { children: ReactNode }) {
  const place = useContext(PageActionsPlace);
  if (usePhoneScreen()) return <div className="mb-4 flex flex-wrap gap-2 [&>button]:min-h-11 [&>button]:flex-1">{children}</div>;
  return place && createPortal(children, place);
}
