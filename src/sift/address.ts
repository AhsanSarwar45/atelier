/** The address of Sift's lists: the open section and what was chosen in it. */
'use client';

import { useCallback, useEffect, useRef, useState } from 'react';

import { usePathname, useSearchParams } from 'next/navigation';

import { pushAddress } from '@/lib/unsaved';
import { drawnAlready, openedByName } from '@/sift/list';
import { LISTS, VIDEO } from '@/sift/paths';

export const VIEWS = ['forYou', 'all', 'library', 'creators', 'topics'] as const;
export type View = (typeof VIEWS)[number];

export interface Address {
  view: View;
  q: string;
  sort: string;
  filter: string;
  topic: string;
  days: string;
  creator: string;
}

const CHOICES = ['q', 'sort', 'filter', 'topic', 'days', 'creator'] as const;

function read(params: URLSearchParams): Address {
  const view = params.get('view') as View;
  const address: Address = { view: VIEWS.includes(view) ? view : 'forYou', q: '', sort: '', filter: '', topic: '', days: '', creator: '' };
  for (const name of CHOICES) address[name] = params.get(name) ?? '';
  return address;
}

export function hrefOf(address: Partial<Address>): string {
  const params = new URLSearchParams();
  if (address.view && address.view !== 'forYou') params.set('view', address.view);
  for (const name of CHOICES) if (address[name]) params.set(name, address[name]);
  const text = params.toString();
  return text ? `${LISTS}?${text}` : LISTS;
}

/**
 * The address as the page draws it. It is kept here and written to the browser,
 * so that a section changes in the same frame as the press; the router's own
 * state follows behind and is taken over only when it has caught up. On a phone
 * the lists stay under an open video, whose address is not theirs.
 */
export function useAddress() {
  const params = useSearchParams();
  const here = usePathname() !== VIDEO;
  const [address, setAddress] = useState(() => read(new URLSearchParams(params.toString())));
  const shown = useRef(address);
  shown.current = address;
  useEffect(() => {
    if (!here) return;
    const text = params.toString();
    if (text !== new URLSearchParams(window.location.search).toString()) return;
    const next = read(new URLSearchParams(text));
    if (hrefOf(shown.current) === hrefOf(next)) drawnAlready();
    else setAddress(next);
  }, [params, here]);

  /** Another section or creator, which Back leaves again. */
  const open = useCallback((next: Partial<Address>) => {
    openedByName();
    const whole = read(new URLSearchParams(hrefOf(next).split('?')[1]));
    pushAddress(hrefOf(whole), () => setAddress(whole));
  }, []);
  /** Another choice in the same section. */
  const choose = useCallback((change: Partial<Address>) => {
    openedByName();
    setAddress((now) => {
      const next = { ...now, ...change };
      // React may run this twice; the second changes nothing.
      if (hrefOf(next) !== `${window.location.pathname}${window.location.search}`) queueMicrotask(() => window.history.replaceState(null, '', hrefOf(next)));
      return next;
    });
  }, []);
  return { address, open, choose };
}
