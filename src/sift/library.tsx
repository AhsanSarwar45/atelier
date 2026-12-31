/** The videos the user saved, started and watched. */
'use client';

import { Library as LibraryIcon } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { EmptyState } from '@/components/ui/empty-state';
import { ReadFailed } from '@/components/ui/read-failed';
import { SideScroll } from '@/components/ui/side-scroll';
import { api, type Card, type Page } from '@/sift/api';
import { LoadingCards, VideoCard } from '@/sift/card';
import type { Section } from '@/sift/home';
import { openedFrom } from '@/sift/list';
import { about } from '@/sift/live';
import { restoreShelves } from '@/sift/video-motion';
import { VideoList } from '@/sift/videos';
import { useSynced } from '@/workbench/synced';

const SHELVES = [
  { filter: 'continue', name: 'Continue watching' },
  { filter: 'saved', name: 'Saved' },
  { filter: 'watched', name: 'Watched' },
];
/** How many each shelf shows before all of it is opened. */
const FEW = 12;

const read = (): Promise<Page<Card>[]> => Promise.all(SHELVES.map(({ filter }) => api.videos({ view: 'library', filter, limit: FEW })));

export function Library({ address: { filter }, open }: Section) {
  const shelf = SHELVES.find((one) => one.filter === filter);
  if (!shelf) return <Shelves open={open} />;
  return (
    <>
      <div className="flex shrink-0 items-center gap-3 px-4 pt-4 sm:px-6">
        <h2 className="text-base font-semibold text-t-primary">{shelf.name}</h2>
        <Button variant="outline" size="xs" onClick={() => open({ view: 'library' })}>
          Show library
        </Button>
      </div>
      <VideoList query={{ view: 'library', filter }} label={shelf.name} empty={<NothingHere open={open} />} />
    </>
  );
}

const NothingHere = ({ open }: Pick<Section, 'open'>) => (
  <EmptyState icon={<LibraryIcon />} title="No videos in the library yet" description="Videos you save, start or finish appear here.">
    <Button variant="outline" size="sm" onClick={() => open({ view: 'forYou' })}>
      For you
    </Button>
  </EmptyState>
);

function Shelves({ open }: Pick<Section, 'open'>) {
  const { data, error, refetch } = useSynced<Page<Card>[] | null>('sift:library', about('videos'), read, null, { keep: true });
  if (!data) return error ? <ReadFailed className="m-4 sm:m-6" what="Couldn’t load the library." why={error.message} onRetry={refetch} /> : <LoadingCards />;
  if (data.every((page) => page.total === 0)) return <NothingHere open={open} />;
  return (
    <div ref={restoreShelves} data-shelves="" className="flex min-h-0 flex-1 flex-col gap-6 overflow-y-auto overscroll-contain pb-[calc(1rem+var(--mini-player))] pt-4">
      {SHELVES.map(({ filter, name }, at) => {
        const { items, total } = data[at];
        if (total === 0) return null;
        return (
          <section key={filter} data-shelf={filter} aria-label={name} onClickCapture={() => openedFrom({ view: 'library', filter })}>
            <div className="mb-1 flex items-center gap-3 px-4 sm:px-6">
              <h2 className="text-base font-semibold text-t-primary">{name}</h2>
              {total > items.length && (
                <Button variant="outline" size="xs" onClick={() => open({ view: 'library', filter })}>
                  Show all {total.toLocaleString('en')}
                </Button>
              )}
            </div>
            <SideScroll arrows="icon" className="[--arrows-at:5.75rem]" paneClassName="sift-scroll snap-x snap-proximity scroll-px-4 sm:scroll-px-6" contentClassName="gap-4 px-4 py-2 sm:px-6">
              {items.map((card) => (
                <div key={card.id} className="w-[min(82vw,300px)] shrink-0 snap-start">
                  <VideoCard card={card} />
                </div>
              ))}
            </SideScroll>
          </section>
        );
      })}
    </div>
  );
}
