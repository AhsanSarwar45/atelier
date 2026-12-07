'use client';

import Link from 'next/link';

import { Gauge } from 'lucide-react';

import { Panel } from '@/components/ui/panel';

/**
 * Said above the message box of a chat whose account reached its stop level
 * (docs/designs/stop-at-usage-limit.md): the chat can be read and written in,
 * but nothing is sent until the usage resets or the level changes.
 */
export function UsageStoppedBanner({ level }: { level: number }) {
  return (
    <Panel
      tone="attention"
      data-testid="usage-stopped"
      data-level={level}
      className="mb-2 flex items-center gap-2 px-3 py-2 text-xs"
    >
      <Gauge aria-hidden className="h-4 w-4 shrink-0 text-amber-600 dark:text-amber-400" />
      <p className="min-w-0 flex-1">
        Usage reached this account&apos;s stop level of {level}%. Sending is paused until it resets.
      </p>
      <Link href="/settings?section=limits" className="shrink-0 font-medium underline underline-offset-2">
        Usage limits
      </Link>
    </Panel>
  );
}
