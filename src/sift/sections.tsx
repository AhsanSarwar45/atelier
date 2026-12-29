/** Sift's five sections in its top bar. */
'use client';

import Link from 'next/link';

import { Compass, Library, ListVideo, Tags, Users, type LucideIcon } from 'lucide-react';

import { TabsList, TabsTrigger, tabsTriggerVariants } from '@/components/ui/tabs';
import { cn } from '@/lib/utils';
import { useWindowEdge } from '@/lib/window-edges';
import { hrefOf, type View } from '@/sift/address';

export const SECTIONS: { view: View; label: string; icon: LucideIcon }[] = [
  { view: 'forYou', label: 'For you', icon: Compass },
  { view: 'all', label: 'All videos', icon: ListVideo },
  { view: 'library', label: 'Library', icon: Library },
  { view: 'creators', label: 'Creators', icon: Users },
  { view: 'topics', label: 'Topics', icon: Tags },
];

/** On the second line of the bar, or on its only one. */
const LINE = 'max-lg:order-last max-lg:h-10 max-lg:basis-full lg:self-stretch';
/** The lower edge of a phone's window, which a page leaves free with `ABOVE_SECTIONS`. */
const EDGE = 'max-md:fixed max-md:inset-x-0 max-md:bottom-0 max-md:h-14 max-md:border-t max-md:border-t-default max-md:bg-surface-raised';
const ON_EDGE = 'max-md:min-w-0 max-md:flex-1 max-md:flex-col max-md:gap-1 max-md:px-0 max-md:text-[11px] max-md:leading-none max-md:after:inset-x-5 max-md:after:bottom-auto max-md:after:top-0';
/** With the keyboard open, the sections are behind it. */
export const ABOVE_SECTIONS = 'max-md:pb-[max(0px,calc(3.5rem-var(--keyboard-inset,0px)))]';
/** Leaves room at the end of a list, so that its last part can be scrolled to above the mini player. */
export const ABOVE_MINI_PLAYER = 'pb-[--mini-player]';

export const SectionTabs = () => (
  <TabsList ref={useWindowEdge()} variant="underline" aria-label="Sections" className={cn(LINE, EDGE)}>
    {SECTIONS.map(({ view, label, icon: Icon }) => (
      <TabsTrigger key={view} value={view} className={ON_EDGE}>
        <Icon className="size-5 shrink-0 md:hidden" aria-hidden="true" />
        {label}
      </TabsTrigger>
    ))}
  </TabsList>
);

/** The same names where no section is open. A phone has no room for them there. */
export const SectionLinks = () => (
  <nav aria-label="Sections" className={cn('hidden items-stretch md:flex', LINE)}>
    {SECTIONS.map(({ view, label }) => (
      <Link key={view} href={hrefOf({ view })} prefetch={false} className={tabsTriggerVariants({ variant: 'underline' })}>
        {label}
      </Link>
    ))}
  </nav>
);
