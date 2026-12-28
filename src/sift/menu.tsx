/** Sift in Atelier's own bars. While it is disabled they draw nothing and load nothing more. */
'use client';

import { lazy, Suspense } from 'react';

import { useSift } from '@/sift/enabled';

const Entry = lazy(() => import('@/sift/menu-entry'));

const whileEnabled = (place: 'bar' | 'menu') =>
  function WhileEnabled() {
    return useSift().data.enabled ? <Suspense><Entry place={place} /></Suspense> : null;
  };

export const SiftLink = whileEnabled('bar');
export const SiftMenuItem = whileEnabled('menu');
