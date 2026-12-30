/**
 * How every pin above the composer is laid out, whatever it asks: what it says
 * on the left with any detail under it, its answers on the right with the main
 * one first, and anything longer across the whole width below.
 *
 * All the pins change layout at the same width, the bar's own: where it is
 * narrow, the answers go under the words in every one of them. A row that
 * wrapped when its own buttons ran out of room would leave each pin different.
 */
'use client';

import { useState, type ComponentProps, type ReactNode } from 'react';

import { ChevronDown, ChevronRight } from 'lucide-react';

import { Row } from '@/components/ui/row';
import { cn } from '@/lib/utils';

/** The bar the pins measure themselves by. */
export const PIN_CONTAINER = '[container-type:inline-size]';

/**
 * A pin's answers, the main one first and the quietest last. Beside the words
 * they leave a third of the row to them, whatever the answers are called.
 */
export function PinActions({ children }: { children: ReactNode }) {
  return <div data-testid="pin-actions" className="flex min-w-0 flex-wrap items-center gap-2 [@container(min-width:44rem)]:max-w-[66%] [@container(min-width:44rem)]:justify-end">{children}</div>;
}

const Says = ({ children, className }: { children: ReactNode; className?: string }) => (
  <p data-testid="waiting-line-says" className={cn('line-clamp-2 text-sm font-medium text-foreground [overflow-wrap:anywhere]', className)}>{children}</p>
);

export function PinRow({ says, detail, actions, children }: {
  says: string;
  /** What the user has to know before answering. */
  detail?: ReactNode;
  actions?: ReactNode;
  /** What needs the whole width: a note being written, an error. */
  children?: ReactNode;
}) {
  return (
    <div className="space-y-2 px-3 py-2">
      <div className="flex flex-col gap-2 [@container(min-width:44rem)]:min-h-8 [@container(min-width:44rem)]:flex-row [@container(min-width:44rem)]:items-center [@container(min-width:44rem)]:gap-4">
        <div className="min-w-0 flex-1 space-y-0.5">
          <Says>{says}</Says>
          {detail && <div className="text-xs text-muted-foreground [overflow-wrap:anywhere]">{detail}</div>}
        </div>
        {actions && <PinActions>{actions}</PinActions>}
      </div>
      {children}
    </div>
  );
}

/**
 * What is folded away. It is mounted when it is first opened and only hidden
 * after that, so an answer being written or sent is still there when it opens
 * again.
 */
export function Folded({ open, ...rest }: { open: boolean } & Omit<ComponentProps<'div'>, 'hidden'>) {
  const [opened, setOpened] = useState(open);
  if (open && !opened) setOpened(true);
  return open || opened ? <div {...rest} hidden={!open} /> : null;
}

/**
 * A pin whose answers are too long for a row: a question's options, a plan,
 * what a root grant covers. It starts folded to the line that says what it
 * asks and opens to the rest on a click. Open, a few of them filled a phone's
 * chat and left none of it to read, so nothing outside opens one for the user.
 */
export function PinFold({ says, beside, children }: {
  says: string;
  /** Its state, at the end of the line. */
  beside?: ReactNode;
  children: ReactNode;
}) {
  const [open, setOpen] = useState(false);
  const Chevron = open ? ChevronDown : ChevronRight;
  return (
    <>
      <Row gap="md" aria-expanded={open} onClick={() => setOpen((was) => !was)} className="min-h-12">
        <Says className="min-w-0 flex-1">{says}</Says>
        {beside}
        <Chevron className="size-4 shrink-0" aria-hidden="true" />
      </Row>
      <Folded open={open} className="px-3 pb-3">{children}</Folded>
    </>
  );
}
