/** Sift in Atelier's own bars: nothing at all while it is disabled. */
'use client';

import Link from 'next/link';

import { MonitorPlay } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { DropdownMenuItem } from '@/components/ui/dropdown-menu';
import { Tooltip } from '@/components/ui/tooltip';
import { useSift } from '@/sift/switch';

export function SiftLink() {
  if (!useSift().data.enabled) return null;
  return (
    <Tooltip label="Sift">
      <Button variant="ghost" size="icon" className="shrink-0 text-t-tertiary hover:bg-surface-overlay hover:text-t-primary" asChild>
        <Link href="/sift" prefetch={false} aria-label="Sift">
          <MonitorPlay className="opacity-100" aria-hidden="true" />
        </Link>
      </Button>
    </Tooltip>
  );
}

export function SiftMenuItem() {
  if (!useSift().data.enabled) return null;
  return (
    <DropdownMenuItem asChild data-testid="shell-menu-sift">
      <Link href="/sift" prefetch={false}>
        <MonitorPlay aria-hidden="true" /> Sift
      </Link>
    </DropdownMenuItem>
  );
}
