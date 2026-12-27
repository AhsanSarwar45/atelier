/** The controls of a player, which are white on black in every theme. */
'use client';

import { forwardRef, type ComponentPropsWithoutRef, type ReactNode } from 'react';

import { Button } from '@/components/ui/button';
import { Tooltip } from '@/components/ui/tooltip';
import { cn } from '@/lib/utils';

/** The colours of everything that lies on a video. */
export const ON_BLACK = {
  bar: 'bg-black text-white',
  /** Over the lower edge of the image. */
  over: 'bg-gradient-to-t from-black/90 via-black/60 to-transparent text-white',
  box: 'rounded-md bg-black/80 text-white',
  quiet: 'text-white/75',
} as const;

/** What a mark on a video says, in colours that read on black in every theme. */
export const ON_BLACK_TONE = { good: 'text-emerald-400', doubt: 'text-amber-400', bad: 'text-red-400', plain: 'text-white' } as const;

interface MediaButtonProps extends Omit<ComponentPropsWithoutRef<typeof Button>, 'variant' | 'size' | 'aria-label'> {
  label: string;
  /** The key that does the same. */
  keys?: string;
  /** More for the tooltip, such as the value that is set. */
  value?: string;
  children: ReactNode;
}

/** A button of the player: an icon with a tooltip that also names its shortcut. */
export const MediaButton = forwardRef<HTMLButtonElement, MediaButtonProps>(function MediaButton({ label, keys, value, className, children, ...rest }, ref) {
  return (
    <Tooltip label={`${label}${value ? `: ${value}` : ''}${keys ? ` (${keys})` : ''}`}>
      <Button
        ref={ref}
        type="button"
        variant="media"
        size="icon"
        aria-label={label}
        className={cn('focus-visible:ring-white focus-visible:ring-offset-0 aria-pressed:bg-white/20 [&_svg:not([class*=size-])]:size-5', className)}
        {...rest}
      >
        {children}
      </Button>
    </Tooltip>
  );
});
