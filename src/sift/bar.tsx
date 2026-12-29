/** Sift's window: its own top bar, with a page under it. */
'use client';

import type { ReactNode } from 'react';

import Link from 'next/link';

import { BackLink } from '@/components/back-link';
import { ShellFrame, ShellLinks } from '@/components/shell';
import { stepsOut } from '@/lib/address';
import { cn } from '@/lib/utils';
import { useWindowEdge } from '@/lib/window-edges';
import { Mark } from '@/sift/mark';

export const SETTINGS = '/settings?section=sift';

/** The way out of Sift, over every section and video that was opened in it. */
const LeaveSift = () => <BackLink href="/" steps={() => stepsOut((url) => !url.pathname.startsWith('/sift'), 1)} />;

/**
 * One line on a wide screen. Between a phone and that, the sections have a line
 * of their own; on a phone they are at the lower edge of the window.
 */
export function Frame({ bar = true, back = <LeaveSift />, sections, search, end, children }: {
  /** Off where the page fills the window, as a video does on a phone. */
  bar?: boolean;
  back?: ReactNode;
  sections?: ReactNode;
  search?: ReactNode;
  /** Before the links to the terminal and the settings. */
  end?: ReactNode;
  children: ReactNode;
}) {
  const edge = useWindowEdge();
  return (
    <ShellFrame>
      {bar && (
        <header ref={edge} data-testid="sift-bar" className="relative z-30 flex shrink-0 flex-wrap items-center gap-x-1.5 border-b border-b-default bg-surface-raised px-2 sm:px-3 lg:gap-x-2">
          <div className="flex h-14 shrink-0 items-center gap-1">
            {back}
            <Link
              href="/sift"
              prefetch={false}
              data-reach="band"
              className="flex h-9 items-center gap-2 rounded-md px-1.5 text-t-primary focus-visible:outline-2 focus-visible:outline-ring"
            >
              <Mark className="size-5 shrink-0" />
              <span className={cn('text-base font-semibold tracking-tight', search && 'max-md:sr-only')}>Sift</span>
            </Link>
          </div>
          {sections}
          {search && <div className="min-w-0 flex-1 lg:max-w-md">{search}</div>}
          <div className="ml-auto flex shrink-0 items-center gap-1 lg:gap-2">
            {end}
            <ShellLinks settings={SETTINGS} pages={false} />
          </div>
        </header>
      )}
      {children}
    </ShellFrame>
  );
}
