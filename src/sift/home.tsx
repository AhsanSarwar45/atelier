/** Sift's five sections under its top bar. */
'use client';

import { useCallback } from 'react';

import { Tabs, TabsContent } from '@/components/ui/tabs';
import { cn } from '@/lib/utils';
import { useAddress, type Address, type View } from '@/sift/address';
import { Frame } from '@/sift/bar';
import { CreatorPage, Creators } from '@/sift/creators';
import { Library } from '@/sift/library';
import { SearchField } from '@/sift/search';
import { useSectionMotion } from '@/sift/section-motion';
import { ABOVE_SECTIONS, SECTIONS, SectionTabs } from '@/sift/sections';
import { Notices, Status } from '@/sift/status';
import { useTitle } from '@/sift/title';
import { Topics } from '@/sift/topics';
import { AllVideos, ForYou } from '@/sift/videos';

/** What a section draws with, and how it changes the address. */
export interface Section {
  address: Address;
  open: (next: Partial<Address>) => void;
  choose: (change: Partial<Address>) => void;
}

const DRAW: Record<View, (section: Section) => JSX.Element> = {
  forYou: (section) => <ForYou {...section} />,
  all: (section) => <AllVideos {...section} />,
  library: (section) => <Library {...section} />,
  creators: (section) => (section.address.creator ? <CreatorPage key={section.address.creator} {...section} /> : <Creators {...section} />),
  topics: () => <Topics />,
};

export function Home() {
  const section = useAddress();
  const { view, creator, q, sort } = section.address;
  const { open, choose } = section;
  const motion = useSectionMotion(view);
  const label = SECTIONS.find((one) => one.view === view)!.label;
  // A creator's page names itself.
  useTitle(creator ? null : label);

  const creators = view === 'creators' && !creator;
  const here = creators || view === 'all';
  const search = useCallback(
    (text: string) => {
      if (!here) open({ view: 'all', q: text });
      // The queue has an order only as a whole.
      else choose({ q: text, ...(text && sort === 'order' && { sort: '' }) });
    },
    [here, sort, open, choose],
  );

  return (
    <Tabs value={view} onValueChange={(next) => {
      motion.select(next as View);
      open({ view: next as View });
    }} className="contents">
      <Frame sections={<SectionTabs />} search={<SearchField label={creators ? 'Search creators' : 'Search videos'} value={here ? q : ''} onChange={search} />} end={<Status />}>
        <Notices />
        <main ref={motion.main} className={cn('flex min-h-0 flex-1 flex-col', ABOVE_SECTIONS)}>
          <h1 className="sr-only">{label}</h1>
          {SECTIONS.map(({ view: value }) => (
            <TabsContent key={value} value={value} className="mt-0 min-h-0 flex-1 flex-col data-[state=active]:flex">
              {value === view && DRAW[value](section)}
            </TabsContent>
          ))}
        </main>
      </Frame>
    </Tabs>
  );
}
