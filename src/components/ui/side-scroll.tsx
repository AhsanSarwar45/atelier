/**
 * A row that may be wider than its place. It slides sideways, its content fades
 * at an end that hides more of it, and a mouse gets a button there.
 */
'use client';

import { useCallback, useEffect, useState, type CSSProperties, type ReactNode } from 'react';

import { ChevronLeft, ChevronRight } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { cn } from '@/lib/utils';

const FADE = '2.5rem';
const MASK = 'linear-gradient(to right, transparent, black var(--fade-start), black calc(100% - var(--fade-end)), transparent)';

export function SideScroll({ children, className, paneClassName, contentClassName, arrows = 'xs' }: {
  children: ReactNode;
  className?: string;
  /** On the part that scrolls. */
  paneClassName?: string;
  /** On the row itself. */
  contentClassName?: string;
  /** The size of the buttons at its ends. `--arrows-at` moves them from the middle. */
  arrows?: 'xs' | 'icon';
}) {
  const [pane, setPane] = useState<HTMLDivElement | null>(null);
  const [more, setMore] = useState({ start: false, end: false });
  useEffect(() => {
    if (!pane) return;
    const look = () => {
      const start = pane.scrollLeft > 1;
      const end = pane.scrollLeft + pane.clientWidth < pane.scrollWidth - 1;
      setMore((was) => (was.start === start && was.end === end ? was : { start, end }));
    };
    look();
    pane.addEventListener('scroll', look, { passive: true });
    const sized = new ResizeObserver(look);
    sized.observe(pane);
    if (pane.firstElementChild) sized.observe(pane.firstElementChild);
    return () => {
      pane.removeEventListener('scroll', look);
      sized.disconnect();
    };
  }, [pane]);
  const slide = useCallback(
    (way: 1 | -1) => {
      const calm = window.matchMedia?.('(prefers-reduced-motion: reduce)').matches;
      pane?.scrollBy({ left: way * pane.clientWidth * 0.8, behavior: calm ? 'auto' : 'smooth' });
    },
    [pane],
  );
  const mask = more.start || more.end ? { maskImage: MASK, WebkitMaskImage: MASK } : undefined;
  return (
    <div className={cn('relative min-w-0', className)}>
      <div
        ref={setPane}
        className={cn('overflow-x-auto overscroll-x-contain [scrollbar-width:none] [&::-webkit-scrollbar]:hidden', paneClassName)}
        style={{ '--fade-start': more.start ? FADE : '0px', '--fade-end': more.end ? FADE : '0px', ...mask } as CSSProperties}
      >
        <div className={cn('flex w-max min-w-full', contentClassName)}>{children}</div>
      </div>
      {/* The keyboard and a screen reader move through the content itself. */}
      {([['start', -1, ChevronLeft], ['end', 1, ChevronRight]] as const).map(
        ([side, way, Icon]) =>
          more[side] && (
            <Button
              key={side}
              type="button"
              variant="secondary"
              size={arrows}
              mode="icon"
              tabIndex={-1}
              aria-hidden="true"
              onClick={() => slide(way)}
              className={cn('absolute top-[var(--arrows-at,50%)] -translate-y-1/2 rounded-full shadow-md [@media(pointer:coarse)]:hidden', side === 'start' ? (arrows === 'xs' ? 'left-0' : 'left-3') : arrows === 'xs' ? 'right-0' : 'right-3')}
            >
              <Icon />
            </Button>
          ),
      )}
    </div>
  );
}
