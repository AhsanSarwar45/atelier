/** The lists of videos: For you, All videos, and the one every other list is made of. */
'use client';

import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';

import { Compass, SearchX } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { EmptyState } from '@/components/ui/empty-state';
import { ReadFailed } from '@/components/ui/read-failed';
import { Spinner } from '@/components/ui/spinner';
import { VirtualGrid } from '@/components/ui/virtual-grid';
import { toast } from '@/hooks/use-toast';
import { cn } from '@/lib/utils';
import type { Card, Query } from '@/sift/api';
import { api } from '@/sift/api';
import { why } from '@/sift/ask';
import { cardHeight, LoadingCards, VideoCard } from '@/sift/card';
import { AgePick, FilterBar, Folded, SortPick, StatusPick, TopicChips } from '@/sift/filters';
import { OpenSettings } from '@/sift/guard';
import type { Section } from '@/sift/home';
import { openedFrom, useVideos } from '@/sift/list';
import { useStatus, useTopics } from '@/sift/live';
import { prepareFirst } from '@/sift/prepare';
import { ABOVE_MINI_PLAYER } from '@/sift/sections';
import { AddTopic } from '@/sift/topics';
import { count } from '@/sift/words';

const COLUMN = 300;
/** This many of For you are made ready to play. */
const READY = 6;
const idOf = (card: Card): string => card.id;

export function VideoList({ query, large = false, label, empty, onShown }: {
  query: Query;
  /** The first video is larger. */
  large?: boolean;
  label: string;
  empty: ReactNode;
  onShown?: (items: Card[], total: number) => void;
}) {
  const videos = useVideos(query);
  // While another search loads, what was found before stays.
  const before = useRef<typeof videos | null>(null);
  const waits = !videos.data && !videos.error && before.current !== null;
  const { data, list, error, refetch } = waits && before.current ? before.current : videos;
  useEffect(() => {
    if (videos.data) before.current = videos;
  });
  useEffect(() => {
    if (videos.data) onShown?.(videos.data.items, videos.data.total);
  }, [videos.data, onShown]);

  if (!data) return error ? <ReadFailed className="m-4 sm:m-6" what="Couldn’t load the videos." why={error.message} onRetry={refetch} /> : <LoadingCards large={large} />;
  if (data.items.length === 0) return <div className={cn('flex min-h-0 flex-1 flex-col overflow-y-auto', waits && 'opacity-60')}>{empty}</div>;
  return (
    <div className={cn('flex min-h-0 flex-1 flex-col', waits && 'opacity-60')} aria-busy={waits} onClickCapture={() => openedFrom(query)}>
      <VirtualGrid
        key={list.key}
        items={data.items}
        itemKey={idOf}
        columnWidth={COLUMN}
        cardHeight={cardHeight}
        large={large}
        onEnd={list.more}
        onShown={list.shown}
        place={list.place}
        label={label}
        className={ABOVE_MINI_PLAYER}
        footer={
          data.more === 'loading' ? (
            <div className="flex justify-center py-6 text-t-muted">
              <Spinner label="Loading…" />
            </div>
          ) : (
            data.more !== 'idle' && <ReadFailed className="mt-5" what="Couldn’t load more videos." why={data.more.failed} onRetry={list.more} />
          )
        }
      >
        {(card, { index, large: lead }) => <VideoCard card={card} large={lead} eager={index === 0} />}
      </VirtualGrid>
    </div>
  );
}

export const NoResults = ({ onClear }: { onClear: () => void }) => (
  <EmptyState icon={<SearchX />} title="No results">
    <Button variant="outline" size="sm" onClick={onClear}>
      Clear filters
    </Button>
  </EmptyState>
);

/** What a list without any video says next. */
export function NoVideos({ title }: { title: string }) {
  const { data: topics } = useTopics();
  const { data: status } = useStatus();
  const [busy, setBusy] = useState(false);
  const searching = topics?.some((topic) => topic.searching) ?? false;
  const search = async () => {
    setBusy(true);
    try {
      await api.search();
    } catch (error) {
      toast({ title: 'Couldn’t start the search.', description: why(error), variant: 'destructive' });
    }
    setBusy(false);
  };
  const bare = topics !== null && topics.length === 0;
  return (
    <EmptyState icon={<Compass />} title={title} description={bare ? 'Sift searches YouTube, Bilibili and RuTube for the topics you add.' : 'New videos appear here a few minutes after a search.'}>
      {bare && <AddTopic />}
      {topics !== null && !bare && status?.ready === false && <OpenSettings />}
      {topics !== null && !bare && status?.ready !== false && (
        <Button variant="outline" size="sm" loading={busy || searching} onClick={() => void search()}>
          {searching ? 'Searching…' : 'Search now'}
        </Button>
      )}
    </EmptyState>
  );
}

export function ForYou({ address: { topic, days }, choose }: Section) {
  const query = useMemo(() => ({ view: 'forYou', topic, days }), [topic, days]);
  const filtered = Boolean(topic || days);
  const [first, setFirst] = useState('');
  const shown = useCallback((items: Card[]) => setFirst(items.slice(0, READY).map(idOf).join(' ')), []);
  useEffect(() => (first ? prepareFirst(first.split(' ')) : undefined), [first]);
  return (
    <>
      <FilterBar>
        <TopicChips value={topic} onChange={(next) => choose({ topic: next })} />
        <Folded active={Boolean(days)}>
          <AgePick value={days} onChange={(next) => choose({ days: next })} />
        </Folded>
      </FilterBar>
      <VideoList
        query={query}
        large
        label="Recommended videos"
        onShown={shown}
        empty={filtered ? <NoResults onClear={() => choose({ topic: '', days: '' })} /> : <NoVideos title="No recommendations yet" />}
      />
    </>
  );
}

const SORTS = [
  { value: 'score', label: 'Score' },
  { value: 'date', label: 'Date' },
  { value: 'added', label: 'Recently added' },
];
const ORDER = { value: 'order', label: 'Queue order' };

export function AllVideos({ address: { q, sort, filter, topic, days }, choose }: Section) {
  // The queue's own order is that of the queued videos only, all of them.
  const inOrder = sort === 'order' && filter === 'queued';
  const query = useMemo(() => (inOrder ? { view: 'all', sort: 'order' } : { view: 'all', q, sort: sort === 'order' ? '' : sort, filter, topic, days }), [inOrder, q, sort, filter, topic, days]);
  const filtered = Boolean(q || filter || topic || days);
  const [total, setTotal] = useState<number | null>(null);
  const shown = useCallback((_: Card[], all: number) => setTotal(all), []);
  return (
    <>
      <FilterBar>
        <TopicChips value={inOrder ? '' : topic} onChange={(next) => choose({ topic: next, ...(inOrder && { sort: '' }) })} />
        <Folded active={Boolean(filter || days || sort)}>
          <StatusPick value={filter} onChange={(next) => choose({ filter: next, ...(sort === 'order' && next !== 'queued' && { sort: '' }) })} />
          <AgePick value={days} onChange={(next) => choose({ days: next, ...(inOrder && { sort: '' }) })} />
          <SortPick value={sort} choices={filter === 'queued' ? [...SORTS, ORDER] : SORTS} onChange={(next) => choose(next === 'order' ? { sort: next, q: '', topic: '', days: '' } : { sort: next })} />
        </Folded>
        {total !== null && <span className="hidden shrink-0 text-xs tabular-nums text-t-tertiary lg:inline">{count(total, 'video')}</span>}
      </FilterBar>
      <VideoList
        query={query}
        label="Videos"
        onShown={shown}
        empty={filtered ? <NoResults onClear={() => choose({ q: '', filter: '', topic: '', days: '', sort: '' })} /> : <NoVideos title="No videos yet" />}
      />
    </>
  );
}
