'use client';

import * as React from 'react';

import { cn } from '@/lib/utils';
import { useWindowEdge } from '@/lib/window-edges';

const InStack = React.createContext(false);

/**
 * Where notices stand when there can be more than one: the same corner, one
 * above the other, so no two cover each other. Too many for the screen scroll.
 * The room around them stays clickable.
 */
export function NoticeStack({ className, children, ...props }: React.ComponentProps<'div'>) {
  const edge = useWindowEdge();
  return (
    <InStack.Provider value={true}>
      <div
        ref={edge}
        data-slot="notice-stack"
        className={cn(
          'pointer-events-none fixed bottom-0 left-0 right-0 z-30 flex max-h-dvh flex-col gap-3 overflow-y-auto p-4 empty:hidden',
          'sm:left-auto sm:max-w-[26rem]',
          className,
        )}
        {...props}
      >
        {children}
      </div>
    </InStack.Provider>
  );
}

/**
 * Where a lasting notice stands: the bottom corner of the window, clear of the
 * work, until the user answers it or puts it away.
 *
 * Not a toast. A toast times out, can be swiped off, and is drawn over
 * everything, dimming included, because it is news about something the user
 * just did. A notice like "an update is waiting" is none of those: it carries
 * its own controls and its own progress, it stays until it is answered, and
 * while a sheet is open over the page it is background — so it sits BELOW the
 * dimming a sheet or a window draws (z-30 against their z-40 and z-50), where a
 * sheet covers it whole rather than leaving a torn-off strip beside it
 * (bw-81wt.33).
 *
 * Pinned to both edges on a phone and to the right above `sm`, so its width is
 * the screen's rather than a fixed one that starts off the left edge of a
 * narrow phone. What is drawn inside it — a `Panel`, in practice — is the
 * caller's.
 */
export const Notice = React.forwardRef<HTMLDivElement, React.ComponentProps<'div'>>(function Notice(
  { className, ...props },
  ref,
) {
  const stacked = React.useContext(InStack);
  return (
    <div
      ref={ref}
      data-slot="notice"
      className={cn(
        stacked ? 'pointer-events-auto shrink-0' : 'fixed bottom-4 left-4 right-4 z-30 sm:left-auto sm:max-w-sm',
        'animate-in fade-in slide-in-from-bottom-4 duration-300',
        className,
      )}
      {...props}
    />
  );
});
