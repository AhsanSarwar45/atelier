'use client';

/**
 * Subtle timestamp label for a transcript item.
 *
 * Uses `whenItAppeared` so items from today display the clock time (`HH:MM`)
 * and earlier items include the day (`Yesterday HH:MM` or `12 Sep HH:MM`).
 * Hovering or focusing shows the full localized date and time in a tooltip.
 */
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

/** Formats an epoch-ms timestamp as a full localized date and time string. */
export function fullTimestamp(at: number): string {
  return new Date(at).toLocaleString();
}

export function ItemTime({
  at,
  className,
}: {
  at?: number | null;
  className?: string;
}) {
  if (typeof at !== 'number' || !Number.isFinite(at) || at <= 0) return null;
  const iso = new Date(at).toISOString();
  return (
    <Tooltip label={fullTimestamp(at)}>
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
    </Tooltip>
  );
}
