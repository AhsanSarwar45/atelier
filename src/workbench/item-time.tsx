'use client';

/**
 * Subtle timestamp label for a transcript item.
 *
 * Uses `whenItAppeared` so items from today display the clock time (`HH:MM`)
 * and earlier items include the day (`Yesterday HH:MM` or `12 Sep HH:MM`).
 * Hovering or focusing shows the full localized date and time in a tooltip
 * unless `tooltip={false}` is passed (for example when embedded in a touch
 * button that opens the message menu).
 */
import { createContext, useContext, type ReactNode } from 'react';

import { Tooltip } from '@/components/ui/tooltip';
import { cn } from '@/lib/utils';
import type { TranscriptItem } from '@/workbench/fold';
import { whenItAppeared } from '@/workbench/when';

/** Resolves the epoch-ms timestamp for a transcript item, or null if absent. */
export function timestampOf(item: TranscriptItem): number | null {
  if (typeof item.at === 'number' && Number.isFinite(item.at) && item.at > 0) {
    return item.at;
  }
  if (item.kind === 'tool' && typeof item.startedAt === 'number' && item.startedAt > 0) {
    return item.startedAt;
  }
  if (item.kind === 'message' && typeof item.writtenAt === 'number' && item.writtenAt > 0) {
    return item.writtenAt;
  }
  if ((item.kind === 'question' || item.kind === 'plan') && typeof item.askedAt === 'number' && item.askedAt > 0) {
    return item.askedAt;
  }
  return null;
}

/** Formats an epoch-ms timestamp in the short inline display form. */
export function shortTimestamp(at: number): string {
  return whenItAppeared(new Date(at).toISOString());
}

/** Formats an epoch-ms timestamp as a full localized date and time string. */
export function fullTimestamp(at: number): string {
  return new Date(at).toLocaleString();
}

/** Width to reserve on the last line of a message box for its corner stamp. */
export function stampWidthPx(label: string | null): string {
  if (!label) return '36px';
  return `${Math.ceil(label.length * 6.5) + 14}px`;
}

export function ItemTime({
  at,
  className,
  tooltip = true,
}: {
  at?: number | null;
  className?: string;
  tooltip?: boolean;
}) {
  if (typeof at !== 'number' || !Number.isFinite(at) || at <= 0) return null;
  const iso = new Date(at).toISOString();
  const time = (
    <time
      dateTime={iso}
      data-testid="item-time"
      className={cn(
        'shrink-0 select-none font-sans text-[11px] font-normal normal-case tracking-normal tabular-nums text-muted-foreground/60',
        className,
      )}
    >
      {whenItAppeared(iso)}
    </time>
  );
  if (!tooltip) return time;
  return <Tooltip label={fullTimestamp(at)}>{time}</Tooltip>;
}

/**
 * On a touch screen, the button that opens the actions of the item being drawn
 * (`ItemActions`). It is labelled with the item's time, so it is drawn where
 * the time would be. Null where the item has no such button.
 */
export const ItemActionsButton = createContext<ReactNode>(null);

/** An item's time, or on a touch screen its actions button. */
export function ItemStamp({ at, className }: { at?: number | null; className?: string }) {
  return useContext(ItemActionsButton) ?? <ItemTime at={at} className={className} />;
}

/**
 * A line that is itself a button, with the item's time at its end. The actions
 * button goes beside the line, because a button cannot hold another.
 */
export function StampedLine({ at, className, children }: {
  at?: number | null;
  className?: string;
  children: (time: ReactNode) => ReactNode;
}) {
  const button = useContext(ItemActionsButton);
  if (!button) return children(<ItemTime at={at} className={className} />);
  return (
    <div className="flex items-center gap-2">
      <div className="min-w-0 flex-1">{children(null)}</div>
      {button}
    </div>
  );
}
