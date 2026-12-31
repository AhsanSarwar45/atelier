/**
 * The arrow in a screen's bar: back where the user came from, not back to
 * the front door.
 *
 * Written as a link to `href` and turned into a step back through the history
 * at the moment it is pressed, so it draws the same before and after the
 * browser takes it over, a middle-click still opens `href` in its own tab, and
 * a screen with nothing of ours behind it — a pasted address, a fresh tab —
 * still has a way out (bw-zhgh, bw-430t). A click with a modifier key opens a
 * new tab, so that is also left to the link underneath.
 *
 * One component rather than one idiom per screen: the settings screen used to
 * be a plain anchor to the list, which threw the whole visit away and reloaded
 * the document to do it (bw-2t1c.1).
 */
'use client';

import { useCallback, type MouseEvent } from 'react';

import Link from 'next/link';

import { ArrowLeft } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { useRouter } from '@/hooks/use-router';
import { addressBehind, somewhereBehind } from '@/lib/address';
import { confirmMove } from '@/lib/unsaved';
import { cn } from '@/lib/utils';

export function BackLink({
  href,
  label = 'Back',
  className,
  steps = 1,
  ...rest
}: {
  /** Where the link goes when there is nothing of ours behind this screen. */
  href: string;
  /**
   * How many entries back "where the user came from" is. A screen that
   * pushed an entry for each of its own sections steps over all of them;
   * zero means nothing of ours was pushed and the link is simply followed.
   */
  steps?: number | (() => number);
  /** What a screen reader hears. */
  label?: string;
  className?: string;
  'data-testid'?: string;
}) {
  const router = useRouter();
  const stepBack = useCallback(
    (e: MouseEvent<HTMLAnchorElement>) => {
      if (e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
      e.preventDefault();
      const n = typeof steps === 'function' ? steps() : steps;
      if (n < 1 || !somewhereBehind()) router.push(href);
      else confirmMove(addressBehind(n) ?? href, () => (n === 1 ? router.back() : window.history.go(-n)));
    },
    [router, steps, href],
  );
  return (
    // Ink named from the app's own text scale: the quiet button style is written
    // in borrowed colour names that three skins paint the same as the bar, and
    // the icon carries its own strength because the button dims any icon
    // inside it (see src/components/global-settings-button.tsx).
    <Button
      variant="ghost"
      size="icon"
      // The paint stays the size it is drawn and a thumb gets an invisible
      // 44px box around it (globals.css, `data-reach`). The painted floor is
      // for a button that has a bar to itself; this one stands next to other
      // controls and a name, and floored to 44 it carried fourteen pixels of
      // its own padding into every gap around it (bw-r8dg.1).
      data-reach="band"
      className={cn('shrink-0 text-t-tertiary hover:bg-surface-overlay hover:text-t-primary', className)}
      asChild
    >
      <Link href={href} data-testid={rest['data-testid'] ?? 'back-arrow'} onClick={stepBack} data-asks-itself="">
        <ArrowLeft className="h-4 w-4 opacity-100" />
        <span className="sr-only">{label}</span>
      </Link>
    </Button>
  );
}
