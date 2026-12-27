/** One video in a list. */
'use client';

import { memo } from 'react';

import Link from 'next/link';

import { Eye, Languages } from 'lucide-react';

import { Badge } from '@/components/ui/badge';
import { Panel } from '@/components/ui/panel';
import { Progress } from '@/components/ui/progress';
import { Tooltip } from '@/components/ui/tooltip';
import { cn } from '@/lib/utils';
import type { Card } from '@/sift/api';
import { pointedAt, pointedAway, prepare } from '@/sift/prepare';
import { ScoreLine } from '@/sift/score';
import { age, clock, day, SITE, titleOf, views } from '@/sift/words';

export const videoHref = (id: string, more = ''): string => `/sift/video?id=${encodeURIComponent(id).replace(/%3A/g, ':')}${more}`;
export const creatorHref = (key: string): string => `/sift?view=creators&creator=${encodeURIComponent(key)}`;

/** Loaded from the video site itself, without saying which page asks for it. */
export function thumbnail(card: Pick<Card, 'id' | 'site' | 'thumb'>, large: boolean): string | null {
  if (card.site === 'youtube') return `https://i.ytimg.com/vi/${card.id.slice(3)}/${large ? 'hqdefault' : 'mqdefault'}.jpg`;
  return card.thumb && `${card.thumb}${large ? '@960w_540h_1c.webp' : '@480w_270h_1c.webp'}`;
}

/** The height of a card that is not drawn yet. */
export const cardHeight = (width: number): number => Math.round((width * 9) / 16) + 138;

export const LINK = 'rounded-sm focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-ring';

export function CreatorLink({ card, className }: { card: Pick<Card, 'creator' | 'channel'>; className?: string }) {
  if (!card.channel) return null;
  if (!card.creator) return <span className={cn('truncate', className)}>{card.channel}</span>;
  return (
    <span className={cn('-m-1 min-w-0 truncate p-1', className)}>
      <Link href={creatorHref(card.creator)} prefetch={false} className={cn(LINK, 'hover:text-t-primary hover:underline')}>
        {card.channel}
      </Link>
    </span>
  );
}

/** The age and the views of a video, and whether it was translated. */
export function Facts({ card }: { card: Card }) {
  return (
    <>
      {card.published && (
        <Tooltip label={day(card.published)}>
          <time dateTime={card.published} className="shrink-0">
            {age(card.published)}
          </time>
        </Tooltip>
      )}
      {card.views !== null && (
        <span className="flex shrink-0 items-center gap-1" aria-label={views(card.views)}>
          <Eye className="size-3" aria-hidden="true" />
          {views(card.views).split(' ')[0]}
        </span>
      )}
      {card.subtitleStatus === 'done' && (
        <Tooltip label="Translated to English">
          <Languages className="size-3.5 shrink-0" role="img" aria-label="Translated to English" />
        </Tooltip>
      )}
    </>
  );
}

export const DifferentView = ({ reason, size = 'xs' }: { reason?: string; size?: 'xs' | 'sm' }) => (
  <Tooltip label={reason}>
    <Badge size={size} variant="info" appearance="light">
      Different view
    </Badge>
  </Tooltip>
);

const ON_IMAGE = 'absolute bottom-2 bg-black/75 text-white';

function Thumbnail({ card, large = false, eager = false, className }: { card: Card; large?: boolean; eager?: boolean; className?: string }) {
  const source = thumbnail(card, large);
  const seen = card.watched ? 100 : card.position !== null && card.duration ? Math.min(100, Math.round((card.position / card.duration) * 100)) : null;
  return (
    <Panel tone="media" inset="none" className={cn('relative aspect-video overflow-hidden border-0', className)}>
      {source && (
        // The image is the video site's own, in its own size; Next.js has nothing to add.
        // eslint-disable-next-line @next/next/no-img-element
        <img
          src={source}
          alt=""
          decoding="async"
          referrerPolicy="no-referrer"
          loading={eager ? 'eager' : 'lazy'}
          fetchPriority={eager ? 'high' : 'auto'}
          className={cn('size-full object-cover', card.watched && 'opacity-60')}
        />
      )}
      <Badge size="xs" variant="secondary" className={cn(ON_IMAGE, 'left-2')}>
        {SITE[card.site]}
      </Badge>
      {card.duration !== null && (
        <Badge size="xs" variant="secondary" className={cn(ON_IMAGE, 'right-2 tabular-nums')}>
          {clock(card.duration)}
        </Badge>
      )}
      {seen !== null && <Progress value={seen} size="xs" aria-label="Watched" className="absolute inset-x-0 bottom-0 rounded-none bg-white/30" />}
    </Panel>
  );
}

/** Makes a video ready while it is pointed at. */
const preparing = (id: string) => ({ onPointerEnter: () => pointedAt(id), onPointerLeave: pointedAway, onPointerDown: () => prepare(id), onFocus: () => pointedAt(id) });

export const VideoCard = memo(function VideoCard({ card, large = false, eager = false }: { card: Card; large?: boolean; eager?: boolean }) {
  const title = titleOf(card);
  const original = card.titleEn && card.title && card.title !== card.titleEn ? card.title : null;
  return (
    <article data-testid="video-card" data-video-id={card.id} className="group relative flex h-full flex-col gap-2" {...preparing(card.id)}>
      <Thumbnail card={card} large={large} eager={eager} />
      <div className="min-w-0">
        <h2 className={cn('-mx-1 -mt-1 line-clamp-2 px-1 pt-1 font-medium text-t-primary', large ? 'text-lg leading-snug' : 'text-sm leading-snug')}>
          {/* The whole card opens the video; its other links lie above this one. */}
          <Link href={videoHref(card.id)} prefetch={false} className={cn(LINK, 'after:absolute after:inset-0 group-hover:underline')}>
            {title}
          </Link>
        </h2>
        {original && (
          <p lang={card.language ?? undefined} className="mt-0.5 truncate text-xs text-t-tertiary">
            {original}
          </p>
        )}
        <div className="relative mt-1 flex min-w-0 items-center gap-2 text-xs text-t-tertiary">
          <CreatorLink card={card} />
          <Facts card={card} />
        </div>
      </div>
      {(card.differentView || card.verdict || card.error) && (
        <p className={cn('text-t-secondary', large ? 'line-clamp-6 text-sm' : 'line-clamp-2 text-xs')}>
          {card.differentView && (
            <span className="relative mr-1.5">
              <DifferentView reason={card.differentView.reason} />
            </span>
          )}
          {card.verdict ?? card.error}
        </p>
      )}
      {/* The large card is two cards and a gap wide; its bar is as long as the others. */}
      <ScoreLine card={card} className={cn('relative', large && 'w-[calc(50%-10px)]')} />
    </article>
  );
});

/** The same video in a narrow column. */
export const VideoRow = memo(function VideoRow({ card }: { card: Card }) {
  return (
    <article data-testid="video-card" data-video-id={card.id} className="group relative flex gap-3" {...preparing(card.id)}>
      <Thumbnail card={card} className="w-36 shrink-0 self-start" />
      <div className="flex min-w-0 flex-1 flex-col gap-1">
        <h3 className="-mx-1 -mt-1 line-clamp-2 px-1 pt-1 text-sm font-medium leading-snug text-t-primary">
          <Link href={videoHref(card.id)} prefetch={false} className={cn(LINK, 'after:absolute after:inset-0 group-hover:underline')}>
            {titleOf(card)}
          </Link>
        </h3>
        <div className="relative flex min-w-0 text-xs text-t-tertiary">
          <CreatorLink card={card} />
        </div>
        <ScoreLine card={card} className="relative" />
      </div>
    </article>
  );
});
