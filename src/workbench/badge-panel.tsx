'use client';

import { useRef, type ReactNode, type RefObject } from 'react';

import { Overlay } from '@/components/ui/overlay';
import { Popover, PopoverAnchor, PopoverContent } from '@/components/ui/popover';
import { usePhoneScreen } from '@/lib/screen-width';
import { cn } from '@/lib/utils';

export type BadgeAnchor = RefObject<HTMLElement>;

/** The header can wrap, and several balances can open the same usage panel. */
export function BadgePanel({ anchor, testId, label, onClose, children, wide }: {
  anchor?: BadgeAnchor;
  testId: string;
  label: string;
  onClose: () => void;
  children: ReactNode;
  wide?: boolean;
}) {
  const phone = usePhoneScreen();
  const outside = useRef(false);
  if (phone || !anchor) return (
    <Overlay testId={testId} label={label} onClose={onClose} returnFocus={anchor} className="sm:p-0">
      {children}
    </Overlay>
  );
  return (
    <Popover open onOpenChange={open => { if (!open) onClose(); }}>
      <PopoverAnchor virtualRef={anchor} />
      <PopoverContent
        data-testid={testId}
        aria-label={label}
        side="bottom"
        align={wide ? 'end' : 'start'}
        collisionPadding={12}
        className={cn('flex max-h-[var(--radix-popover-content-available-height)] max-w-[var(--radix-popover-content-available-width)] flex-col overflow-hidden border-0 bg-background p-0 shadow-xl motion-reduce:animate-none', wide ? 'w-[48rem]' : 'w-[36rem]')}
        onInteractOutside={event => {
          if (anchor.current?.contains(event.target as Node)) event.preventDefault();
          else outside.current = true;
        }}
        onCloseAutoFocus={event => {
          event.preventDefault();
          if (!outside.current) anchor.current?.focus({ preventScroll: true });
        }}
      >
        {children}
      </PopoverContent>
    </Popover>
  );
}
