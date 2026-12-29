/** The creators, and the page of one. */
'use client';

import { useMemo } from 'react';

import Link from 'next/link';

import { ArrowLeft, Bot, ThumbsDown, ThumbsUp, Users } from 'lucide-react';

import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { EmptyState } from '@/components/ui/empty-state';
import { ReadFailed } from '@/components/ui/read-failed';
import { Spinner } from '@/components/ui/spinner';
import { Tooltip } from '@/components/ui/tooltip';
import { VirtualGrid } from '@/components/ui/virtual-grid';
import { api, type Creator } from '@/sift/api';
import { creatorHref, LoadingCards, RaisedCard, ThumbnailImage, thumbnail } from '@/sift/card';
import { FilterBar, SortPick } from '@/sift/filters';
import type { Section } from '@/sift/home';
import { useCreators } from '@/sift/list';
import { about } from '@/sift/live';
import { ABOVE_MINI_PLAYER } from '@/sift/sections';
import { useTitle } from '@/sift/title';
import { NoResults, NoVideos, VideoList } from '@/sift/videos';
import { count, SITE } from '@/sift/words';
import { useSynced } from '@/workbench/synced';

const SORTS = [
  { value: 'reputation', label: 'Reputation' },
  { value: 'videos', label: 'Scored videos' },
  { value: 'name', label: 'Name' },
];
const keyOf = (creator: Creator): string => creator.key;
const height = (width: number): number => Math.round((width * 3) / 16) + 116;

/** The reputation as a bar, with a mark at the average of all creators. */
function Reputation({ value, average }: { value: number | null; average?: number | null }) {
  if (value === null) return <p className="text-xs text-t-tertiary">No reputation yet</p>;
  const whole = Math.round(value);
  const middle = typeof average === 'number' ? Math.round(average) : null;
  return (
    <div className="flex items-center gap-2 text-xs">
      <span className="w-[6.5rem] shrink-0 tabular-nums text-t-secondary">Reputation {whole}</span>
      <Tooltip label={middle === null ? undefined : `The average is ${middle}`}>
        <div role="img" aria-label={`${whole} of 100${middle === null ? '' : `, the average is ${middle}`}`} className="relative h-1.5 min-w-12 flex-1 rounded-full bg-surface-overlay">
          <span className="absolute inset-y-0 left-0 rounded-full bg-primary" style={{ width: `${whole}%` }} />
          {middle !== null && <span className="absolute -inset-y-0.5 w-0.5 bg-t-secondary" style={{ left: `${middle}%` }} />}
        </div>
      </Tooltip>
    </div>
  );
}

/** The best videos of a creator as one banner, however many there are. */
function Best({ videos = [] }: Pick<Creator, 'videos'>) {
  return (
    <span className="flex aspect-[16/3] shrink-0 gap-px overflow-hidden bg-b-default" aria-hidden="true">
      {videos.map((video) => (
        <span key={video.id} className="min-w-0 flex-1 overflow-hidden bg-surface-inset">
          <ThumbnailImage source={thumbnail(video, videos.length === 1)} className="motion-reduce:transform-none [@media(hover:hover)]:group-hover/card:scale-[1.04]" />
        </span>
      ))}
    </span>
  );
}

function Counts({ creator }: { creator: Omit<Creator, 'videos'> }) {
  return (
    <div className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1 text-xs text-t-tertiary">
      <span>{SITE[creator.site]}</span>
      <span>{count(creator.scored, 'scored video')}</span>
      {creator.aiScripts > 0 && (
        <Badge size="xs" variant="warning" appearance="light">
          <Bot aria-hidden="true" />
          <span>{count(creator.aiScripts, 'AI-written script')}</span>
        </Badge>
      )}
      {creator.rating !== 0 && (
        <Badge size="xs" variant={creator.rating > 0 ? 'success' : 'destructive'} appearance="light">
          {creator.rating > 0 ? <ThumbsUp aria-hidden="true" /> : <ThumbsDown aria-hidden="true" />}
          <span>{creator.rating > 0 ? 'Liked' : 'Disliked'}</span>
        </Badge>
      )}
    </div>
  );
}

export function Creators({ address: { q, sort }, choose }: Section) {
  const query = useMemo(() => ({ q, sort }), [q, sort]);
  const { data, list, error, refetch } = useCreators(query);
  const draw = () => {
    if (!data) return error ? <ReadFailed className="m-4 sm:m-6" what="Couldn’t load the creators." why={error.message} onRetry={refetch} /> : <LoadingCards />;
    if (data.items.length === 0) return q ? <NoResults onClear={() => choose({ q: '' })} /> : <NoVideos title="No creators yet" />;
    return (
      <VirtualGrid
        key={list.key}
        items={data.items}
        itemKey={keyOf}
        columnWidth={300}
        cardHeight={height}
        gap={16}
        onEnd={list.more}
        onShown={list.shown}
        place={list.place}
        label="Creators"
        className={ABOVE_MINI_PLAYER}
        footer={
          data.more === 'loading' ? (
            <div className="flex justify-center py-6 text-t-muted">
              <Spinner label="Loading…" />
            </div>
          ) : (
            data.more !== 'idle' && <ReadFailed className="mt-3" what="Couldn’t load more creators." why={data.more.failed} onRetry={list.more} />
          )
        }
      >
        {(creator) => (
          <RaisedCard>
            <Link href={creatorHref(creator.key)} prefetch={false} className="flex h-full flex-col active:scale-[0.985] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring">
              <Best videos={creator.videos} />
              <span className="flex flex-1 flex-col gap-2 p-3">
                <span className="truncate text-sm font-medium text-t-primary">{creator.name ?? creator.key}</span>
                <Reputation value={creator.reputation} average={data.average} />
                <Counts creator={creator} />
              </span>
            </Link>
          </RaisedCard>
        )}
      </VirtualGrid>
    );
  };
  return (
    <>
      <FilterBar>
        <span className="mr-auto text-sm tabular-nums text-t-tertiary">{data && data.total > 0 && count(data.total, 'creator')}</span>
        <SortPick value={sort} choices={SORTS} onChange={(next) => choose({ sort: next })} />
      </FilterBar>
      {draw()}
    </>
  );
}

const VIDEO_SORTS = [
  { value: 'score', label: 'Score' },
  { value: 'date', label: 'Date' },
];

export function CreatorPage({ address: { creator: key, sort }, open, choose }: Section) {
  const { data: creator, error, refetch } = useSynced(`sift:creator:${key}`, about('videos'), () => api.creator(key), null);
  const query = useMemo(() => ({ view: 'all', creator: key, sort }), [key, sort]);
  const name = creator?.name ?? 'Creator';
  useTitle(name);
  return (
    <>
      <FilterBar>
        <Button variant="ghost" size="sm" className="-ml-2.5 mr-auto" onClick={() => open({ view: 'creators' })}>
          <ArrowLeft aria-hidden="true" /> All creators
        </Button>
        <SortPick value={sort} choices={VIDEO_SORTS} onChange={(next) => choose({ sort: next })} />
      </FilterBar>
      {creator && (
        <header className="flex shrink-0 flex-col gap-2 px-4 pt-4 sm:px-6">
          <h2 className="text-lg font-semibold text-t-primary">{name}</h2>
          <div className="max-w-sm">
            <Reputation value={creator.reputation} average={creator.average} />
          </div>
          <Counts creator={creator} />
        </header>
      )}
      {!creator && error ? (
        <ReadFailed className="m-4 sm:m-6" what="Couldn’t load the creator." why={error.message} onRetry={refetch} />
      ) : (
        <VideoList query={query} label={`Videos of ${name}`} empty={<EmptyState icon={<Users />} title="No videos of this creator" />} />
      )}
    </>
  );
}
