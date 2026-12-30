'use client';

import { useEffect, useState, type ReactNode } from 'react';

import { Spinner } from '@/components/ui/spinner';

/** A refresh that ends sooner than this is not announced. */
export const REFRESH_STATUS_DELAY_MS = 300;

/**
 * Says that content already on screen is being refreshed. It is drawn over its
 * nearest positioned parent, so showing and hiding it never moves the content.
 */
export function RefreshStatus({ active, children }: { active: boolean; children: ReactNode }) {
  const [shown, setShown] = useState(false);
  useEffect(() => {
    if (!active) return;
    const timer = setTimeout(() => setShown(true), REFRESH_STATUS_DELAY_MS);
    return () => {
      clearTimeout(timer);
      setShown(false);
    };
  }, [active]);
  if (!active || !shown) return null;
  return (
    <div role="status" className="pointer-events-none absolute inset-x-0 top-1 z-10 flex justify-center">
      <span className="flex items-center gap-2 rounded-full border border-border bg-background px-2.5 py-1 text-xs text-muted-foreground shadow-sm">
        <Spinner size="2xs" /> {children}
      </span>
    </div>
  );
}
