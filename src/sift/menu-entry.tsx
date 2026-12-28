/** The way to Sift from Atelier's own bars; see menu.tsx. */
'use client';

import Link from 'next/link';

import { Button } from '@/components/ui/button';
import { DropdownMenuItem } from '@/components/ui/dropdown-menu';
import { Tooltip } from '@/components/ui/tooltip';
import { Mark } from '@/sift/mark';

export default function Entry({ place }: { place: 'bar' | 'menu' }) {
  if (place === 'menu')
    return (
      <DropdownMenuItem asChild data-testid="shell-menu-sift">
        <Link href="/sift" prefetch={false}>
          <Mark /> Sift
        </Link>
      </DropdownMenuItem>
    );
  return (
    <Tooltip label="Sift">
      <Button variant="ghost" size="icon" className="shrink-0 text-t-tertiary hover:bg-surface-overlay hover:text-t-primary" asChild>
        <Link href="/sift" prefetch={false} aria-label="Sift">
          <Mark className="opacity-100" />
        </Link>
      </Button>
    </Tooltip>
  );
}
