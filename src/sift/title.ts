/** The title of the browser's window. */
'use client';

import { createContext, useContext, useEffect } from 'react';

import { PRODUCT_NAME } from '@/lib/identity';

/** Whether this is the page that the user sees: a phone keeps the lists under an open video, and a video over the lists as a mini player. */
export const InFront = createContext(true);

/** Null leaves it to another part of the page. */
export function useTitle(title: string | null): void {
  const inFront = useContext(InFront);
  useEffect(() => {
    if (inFront && title !== null) document.title = `${title} | ${PRODUCT_NAME}`;
  }, [inFront, title]);
}
