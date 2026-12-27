/** Sift's five sections, in Atelier's own bars. */
'use client';

import { useEffect } from 'react';

import { Compass, Library as LibraryIcon, ListVideo, Tags, Users, type LucideIcon } from 'lucide-react';

import { Shell } from '@/components/shell';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { PRODUCT_NAME } from '@/lib/identity';
import { useAddress, type Address, type View } from '@/sift/address';
import { CreatorPage, Creators } from '@/sift/creators';
import { LeaveSift } from '@/sift/guard';
import { Library } from '@/sift/library';
import { Notices, StatusBadge } from '@/sift/status';
import { Topics } from '@/sift/topics';
import { AllVideos, ForYou } from '@/sift/videos';

/** What a section draws with, and how it changes the address. */
export interface Section {
  address: Address;
  open: (next: Partial<Address>) => void;
  choose: (change: Partial<Address>) => void;
}

const SECTIONS: { view: View; label: string; icon: LucideIcon; draw: (section: Section) => JSX.Element }[] = [
  { view: 'forYou', label: 'For you', icon: Compass, draw: (section) => <ForYou {...section} /> },
  { view: 'all', label: 'All videos', icon: ListVideo, draw: (section) => <AllVideos {...section} /> },
  { view: 'library', label: 'Library', icon: LibraryIcon, draw: (section) => <Library {...section} /> },
  { view: 'creators', label: 'Creators', icon: Users, draw: (section) => (section.address.creator ? <CreatorPage key={section.address.creator} {...section} /> : <Creators {...section} />) },
  { view: 'topics', label: 'Topics', icon: Tags, draw: () => <Topics /> },
];

export function Home() {
  const section = useAddress();
  const { view, creator } = section.address;
  const { open } = section;
  const label = SECTIONS.find((one) => one.view === view)?.label;
  useEffect(() => {
    // A creator's page names itself.
    if (!creator) document.title = `${label} | ${PRODUCT_NAME}`;
  }, [label, creator]);

  return (
    <Tabs value={view} onValueChange={(next) => open({ view: next as View })} className="contents">
      <Shell
        activeTab={view}
        bar={
          <>
            <LeaveSift />
            <h1 className="truncate text-lg font-semibold">Sift</h1>
            <StatusBadge />
          </>
        }
        tabs={
          <TabsList aria-label="Sections">
            {SECTIONS.map(({ view: value, label: name, icon: Icon }) => (
              <TabsTrigger key={value} value={value} aria-label={name} className="min-w-11 gap-2 sm:min-w-0">
                <Icon className="size-4 shrink-0 sm:hidden" aria-hidden="true" />
                <span className="hidden sm:inline">{name}</span>
              </TabsTrigger>
            ))}
          </TabsList>
        }
      >
        <Notices />
        <main className="flex min-h-0 flex-1 flex-col">
          {SECTIONS.map(({ view: value, draw }) => (
            <TabsContent key={value} value={value} className="mt-0 min-h-0 flex-1 flex-col data-[state=active]:flex">
              {value === view && draw(section)}
            </TabsContent>
          ))}
        </main>
      </Shell>
    </Tabs>
  );
}
