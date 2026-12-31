/** The creators, and the page of one. */
'use client';

import { useMemo, type ReactNode } from 'react';

import Link from 'next/link';

import { ArrowLeft, Bot, Globe, Minus, ThumbsDown, ThumbsUp, Users } from 'lucide-react';

import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { EmptyState } from '@/components/ui/empty-state';
import { ReadFailed } from '@/components/ui/read-failed';
import { Spinner } from '@/components/ui/spinner';
import { Tooltip } from '@/components/ui/tooltip';
import { VirtualGrid } from '@/components/ui/virtual-grid';
import { api, type Creator } from '@/sift/api';
import { creatorHref, LoadingCards, RaisedCard, ThumbnailImage, thumbnail } from '@/sift/card';
import { Detail, DetailList } from '@/sift/detail-list';
import { FilterBar, SortPick } from '@/sift/filters';
import type { Section } from '@/sift/home';
import { ICON } from '@/sift/icons';
import { useCreators } from '@/sift/list';
import { about } from '@/sift/live';
import { Ring } from '@/sift/ring';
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

/** Closer to the average than this, a reputation is an average one. */
const NEAR = 2;

function standingOf(value: number | null, average: number | null | undefined): string {
  if (value === null) return 'No reputation yet';
  if (typeof average !== 'number') return 'Reputation';
  const over = Math.round(value) - Math.round(average);
  return Math.abs(over) <= NEAR ? 'Average reputation' : over > 0 ? 'Above-average reputation' : 'Below-average reputation';
}

/** A creator's name beside their reputation, which is a ring like the score of a video. */
function Reputation({ value, average, children }: { value: number | null; average?: number | null; children: ReactNode }) {
  const whole = value === null ? null : Math.round(value);
  return (
    <div className="flex min-w-0 items-center gap-3">
      <Tooltip label={whole !== null && typeof average === 'number' ? `The average is ${Math.round(average)}` : undefined}>
        <Ring value={whole} {...(whole === null ? { 'aria-hidden': true } : { role: 'img', 'aria-label': `Reputation ${whole} of 100` })}>
          {whole === null ? <Minus className="size-4 text-t-muted" /> : <span className="text-t-primary">{whole}</span>}
        </Ring>
      </Tooltip>
      <div className="flex min-w-0 flex-1 flex-col gap-0.5">
        {children}
        <p className="flex items-center gap-1.5 text-xs text-t-secondary">
          <ICON.reputation aria-hidden="true" className="size-3.5 shrink-0 opacity-70" />
          <span>{standingOf(value, average)}</span>
        </p>
      </div>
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
    <DetailList label="Creator details" className="text-xs text-t-tertiary">
      <Detail icon={Globe}>{SITE[creator.site]}</Detail>
      <Detail icon={ICON.scored}>{count(creator.scored, 'scored video')}</Detail>
      {creator.aiScripts > 0 && (
        <li className="flex">
          <Badge size="xs" variant="warning" appearance="light">
            <Bot aria-hidden="true" />
            <span>{count(creator.aiScripts, 'AI-written script')}</span>
          </Badge>
        </li>
      )}
      {creator.rating !== 0 && (
        <li className="flex">
          <Badge size="xs" variant={creator.rating > 0 ? 'success' : 'destructive'} appearance="light">
            {creator.rating > 0 ? <ThumbsUp aria-hidden="true" /> : <ThumbsDown aria-hidden="true" />}
            <span>{creator.rating > 0 ? 'Liked' : 'Disliked'}</span>
          </Badge>
        </li>
      )}
    </DetailList>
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
              <div className="flex flex-1 flex-col gap-2 p-3">
                <Reputation value={creator.reputation} average={data.average}>
                  <span className="truncate text-sm font-medium text-t-primary">{creator.name ?? creator.key}</span>
                </Reputation>
                <Counts creator={creator} />
              </div>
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
        <header className="flex shrink-0 flex-col gap-3 border-b border-b-subtle px-4 py-4 sm:px-6">
          <Reputation value={creator.reputation} average={creator.average}>
            <h2 className="break-words text-lg font-semibold leading-tight text-t-primary">{name}</h2>
          </Reputation>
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
