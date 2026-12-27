/** The videos the user saved, started and watched. */
'use client';

import { Library as LibraryIcon } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { EmptyState } from '@/components/ui/empty-state';
import { ReadFailed } from '@/components/ui/read-failed';
import { api, type Card, type Page } from '@/sift/api';
import { VideoCard } from '@/sift/card';
import { Loading } from '@/sift/guard';
import type { Section } from '@/sift/home';
import { openedFrom } from '@/sift/list';
import { about } from '@/sift/live';
import { VideoList } from '@/sift/videos';
import { useSynced } from '@/workbench/synced';

const SHELVES = [
  { filter: 'saved', name: 'Saved' },
  { filter: 'continue', name: 'Continue watching' },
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
  if (!data) return error ? <ReadFailed className="m-4 sm:m-6" what="Couldn’t load the library." why={error.message} onRetry={refetch} /> : <Loading />;
  if (data.every((page) => page.total === 0)) return <NothingHere open={open} />;
  return (
    <div className="flex min-h-0 flex-1 flex-col gap-8 overflow-y-auto overscroll-contain px-4 py-4 sm:px-6">
      {SHELVES.map(({ filter, name }, at) => {
        const { items, total } = data[at];
        if (total === 0) return null;
        return (
          <section key={filter} aria-label={name} onClickCapture={() => openedFrom({ view: 'library', filter })}>
            <div className="mb-3 flex items-center gap-3">
              <h2 className="text-base font-semibold text-t-primary">{name}</h2>
              {total > items.length && (
                <Button variant="outline" size="xs" onClick={() => open({ view: 'library', filter })}>
                  Show all {total.toLocaleString('en')}
                </Button>
              )}
            </div>
            <div className="grid grid-cols-[repeat(auto-fill,minmax(min(100%,16rem),1fr))] gap-5">
              {items.map((card) => (
                <VideoCard key={card.id} card={card} />
              ))}
            </div>
          </section>
        );
      })}
    </div>
  );
}
