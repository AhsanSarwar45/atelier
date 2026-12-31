/** One video in a list. */
'use client';

import { memo, type ReactNode } from 'react';

import Link from 'next/link';

import { Bookmark, CircleCheckBig, Eye, Globe, Languages, ThumbsDown, ThumbsUp, type LucideIcon } from 'lucide-react';
import { Toolbar } from 'radix-ui';

import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Panel } from '@/components/ui/panel';
import { Progress } from '@/components/ui/progress';
import { Skeleton } from '@/components/ui/skeleton';
import { Tooltip } from '@/components/ui/tooltip';
import { cn } from '@/lib/utils';
import type { Card } from '@/sift/api';
import { Detail, DetailList } from '@/sift/detail-list';
import { ICON } from '@/sift/icons';
import { markCard, type Marks } from '@/sift/marks';
import { pointedAt, pointedAway, prepare } from '@/sift/prepare';
import { ScoreChanges, ScoreRing } from '@/sift/score';
import { openVideo, restoreCard } from '@/sift/video-motion';
import { age, clock, day, SITE, titleOf, views } from '@/sift/words';

export const videoHref = (id: string, more = ''): string => `/sift/video?id=${encodeURIComponent(id).replace(/%3A/g, ':')}${more}`;
export const creatorHref = (key: string): string => `/sift?view=creators&creator=${encodeURIComponent(key)}`;

/** Loaded from the video site itself, without saying which page asks for it. */
export function thumbnail(card: Pick<Card, 'id' | 'site' | 'thumb'>, large: boolean): string | null {
  if (card.site === 'youtube') return `https://i.ytimg.com/vi/${card.id.slice(3)}/${large ? 'hqdefault' : 'mqdefault'}.jpg`;
  if (card.site === 'rutube') return card.thumb && `${card.thumb}?size=${large ? 'l' : 'm'}`;
  return card.thumb && `${card.thumb}${large ? '@960w_540h_1c.webp' : '@480w_270h_1c.webp'}`;
}

/** The height of a card that is not drawn yet. */
export const cardHeight = (width: number): number => Math.round((width * 9) / 16) + 212;

/** A card that can be opened, drawn on its only child: it rises under the pointer and gives way when pressed. */
const RISES = cn(
  'group/card relative isolate overflow-hidden rounded-xl transition-[transform,box-shadow,border-color] duration-200 ease-out',
  '[@media(hover:hover)]:hover:-translate-y-0.5 [@media(hover:hover)]:hover:border-b-strong [@media(hover:hover)]:hover:shadow-xl',
  'motion-reduce:transform-none',
);
export function RaisedCard({ children }: { children: ReactNode }) {
  return <Panel asChild data-sift-card="" tone="raised" inset="none" className={RISES}>{children}</Panel>;
}
const PRESSED = 'has-[.opens:active]:translate-y-0 has-[.opens:active]:scale-[0.985]';
const OPENS = 'opens after:absolute after:inset-0';

export const LINK = 'rounded-sm focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-ring';

export function CreatorLink({ card, className }: { card: Pick<Card, 'creator' | 'channel'>; className?: string }) {
  if (!card.channel) return null;
  return (
    <span className={cn('flex min-w-0 items-center gap-1.5', className)}>
      <ICON.creator aria-hidden="true" className="size-3.5 shrink-0 opacity-70" />
      {card.creator ? (
        <span className="-m-1 min-w-0 truncate p-1">
          <Link href={creatorHref(card.creator)} prefetch={false} className={cn(LINK, 'hover:text-t-primary hover:underline')}>
            {card.channel}
          </Link>
        </span>
      ) : (
        <span className="truncate">{card.channel}</span>
      )}
    </span>
  );
}

/** Where a video is from, its age and its views, and whether it was translated: details for a `DetailList`. */
export function Facts({ card }: { card: Card }) {
  return (
    <>
      <Detail icon={Globe}>{SITE[card.site]}</Detail>
      {card.published && (
        <Detail icon={ICON.date}>
          <Tooltip label={day(card.published)}>
            <time dateTime={card.published}>{age(card.published)}</time>
          </Tooltip>
        </Detail>
      )}
      {card.views !== null && (
        <Detail icon={Eye}>
          <span>
            {views(card.views).split(' ')[0]}
            <span className="sr-only"> views</span>
          </span>
        </Detail>
      )}
      {card.subtitleStatus === 'done' && (
        <li className="flex">
          <Tooltip label="Translated to English">
            <Languages className="size-3.5 shrink-0 opacity-70" role="img" aria-label="Translated to English" />
          </Tooltip>
        </li>
      )}
    </>
  );
}

const ON_IMAGE = 'absolute border-transparent bg-black/75 text-white';
const drawn = (image: HTMLImageElement | null) => {
  if (image?.complete && image.naturalWidth > 0) image.dataset.drawn = '';
};

/** An image of a video site. It appears once it is loaded, at once when it already was. */
export function ThumbnailImage({ source, eager = false, className }: { source: string | null; eager?: boolean; className?: string }) {
  if (!source) return null;
  return (
    // The image is the video site's own, in its own size; Next.js has nothing to add.
    // eslint-disable-next-line @next/next/no-img-element
    <img
      ref={drawn}
      src={source}
      alt=""
      decoding="async"
      referrerPolicy="no-referrer"
      loading={eager ? 'eager' : 'lazy'}
      fetchPriority={eager ? 'high' : 'auto'}
      onLoad={(event) => drawn(event.currentTarget)}
      className={cn('size-full object-cover opacity-0 transition-[opacity,transform] duration-300 data-[drawn]:opacity-100 motion-reduce:transition-none', className)}
    />
  );
}

function Thumbnail({ card, large = false, eager = false, className }: { card: Card; large?: boolean; eager?: boolean; className?: string }) {
  const seen = card.watched ? 100 : card.position !== null && card.duration ? Math.min(100, Math.round((card.position / card.duration) * 100)) : null;
  return (
    <div data-thumbnail="" className={cn('relative aspect-video shrink-0 overflow-hidden bg-surface-inset', className)}>
      <ThumbnailImage
        source={thumbnail(card, large)}
        eager={eager}
        className={cn('motion-reduce:transform-none [@media(hover:hover)]:group-hover/card:scale-[1.04]', card.watched && 'data-[drawn]:opacity-50')}
      />
      {card.watched && (
        <Badge size="sm" variant="secondary" className={cn(ON_IMAGE, 'left-2 top-2')}>
          <CircleCheckBig aria-hidden="true" />
          <span>Watched</span>
        </Badge>
      )}
      {card.duration !== null && (
        <Badge size="sm" variant="secondary" className={cn(ON_IMAGE, 'bottom-2 right-2 tabular-nums')}>
          {clock(card.duration)}
        </Badge>
      )}
      {seen !== null && <Progress value={seen} size="xs" aria-label="Watched" className="absolute inset-x-0 bottom-0 rounded-none bg-white/30" />}
    </div>
  );
}

/** The colours of the thumbnail, which spread under the text of the card in use. */
const Glow = ({ card, always }: { card: Card; always: boolean }) => (
  <div
    aria-hidden="true"
    className={cn(
      'pointer-events-none absolute inset-0 -z-10 transition-opacity duration-500 [mask-image:linear-gradient(to_bottom,black_40%,transparent)]',
      always ? 'opacity-[0.16] dark:opacity-40' : 'opacity-0 group-has-[:focus-visible]/card:opacity-[0.16] dark:group-has-[:focus-visible]/card:opacity-40 [@media(hover:hover)]:group-hover/card:opacity-[0.16] dark:[@media(hover:hover)]:group-hover/card:opacity-40',
    )}
  >
    <ThumbnailImage source={thumbnail(card, false)} className="scale-125 blur-2xl saturate-200 dark:brightness-50" />
  </div>
);

/** Makes a video ready while it is pointed at. */
const preparing = (id: string) => ({ onPointerEnter: () => pointedAt(id), onPointerLeave: pointedAway, onPointerDown: () => prepare(id), onFocus: () => pointedAt(id) });

/** What can be done with a video without opening it: one stop of the Tab key. */
function CardActions({ card }: { card: Card }) {
  const { rating, saved } = card;
  const toggles: { label: string; icon: LucideIcon; on: boolean; tone: string; next: Marks }[] = [
    { label: 'Save', icon: Bookmark, on: saved, tone: 'text-info', next: { saved: !saved } },
    { label: 'Like', icon: ThumbsUp, on: rating === 1, tone: 'text-success', next: { rating: rating === 1 ? 0 : 1 } },
    { label: 'Dislike', icon: ThumbsDown, on: rating === -1, tone: 'text-danger', next: { rating: rating === -1 ? 0 : -1 } },
  ];
  return (
    <Toolbar.Root aria-label={`Actions for ${titleOf(card)}`} className="relative z-10 -my-1.5 -mr-1.5 ml-auto flex shrink-0">
      {toggles.map(({ label, icon: Icon, on, tone, next }) => (
        <Tooltip key={label} label={label}>
          <Toolbar.Button asChild>
            <Button
              variant="dim"
              mode="icon"
              size="sm"
              aria-label={label}
              aria-pressed={on}
              onClick={() => void markCard(card, next)}
              className={cn('w-8 px-0 [&_svg]:transition-transform [&_svg]:duration-200 [&_svg]:ease-[cubic-bezier(0.34,1.56,0.64,1)] active:[&_svg]:scale-75', on && tone)}
            >
              <Icon aria-hidden="true" className={cn('size-4', on && 'fill-current')} />
            </Button>
          </Toolbar.Button>
        </Tooltip>
      ))}
    </Toolbar.Root>
  );
}

function CardTitle({ card, as: Heading, className }: { card: Card; as: 'h2' | 'h3'; className?: string }) {
  const original = card.titleEn && card.title && card.title !== card.titleEn ? card.title : null;
  return (
    <>
      <Heading className={cn('-mx-1 -mt-1 line-clamp-2 px-1 pt-1 font-medium leading-snug text-t-primary', className)}>
        {/* The whole card opens the video; its other controls lie above this link. */}
        <Link ref={restoreCard} onClick={openVideo} href={videoHref(card.id)} prefetch={false} className={cn(LINK, OPENS)}>
          {titleOf(card)}
        </Link>
      </Heading>
      {original && (
        <p lang={card.language ?? undefined} className="truncate text-xs text-t-tertiary">
          {original}
        </p>
      )}
    </>
  );
}

/** How a card is drawn: `alone` fills a line, `beside` is as tall as the two lines of cards next to it. */
export type Lead = false | 'alone' | 'beside';

export const VideoCard = memo(function VideoCard({ card, large = false, eager = false }: { card: Card; large?: Lead; eager?: boolean }) {
  const lead = large !== false;
  const about = card.verdict ?? card.error;
  return (
    <RaisedCard>
      <article data-testid="video-card" data-video-id={card.id} className={cn(PRESSED, 'flex h-full flex-col')} {...preparing(card.id)}>
        <Glow card={card} always={lead} />
        <Thumbnail card={card} large={lead} eager={eager} />
        <div className={cn('flex min-h-0 flex-1 flex-col', lead ? 'gap-3 p-4' : 'gap-2.5 p-3')}>
          <div className="flex gap-3">
            <ScoreRing card={card} />
            <div className="flex min-w-0 flex-1 flex-col gap-0.5">
              <CardTitle card={card} as="h2" className={lead ? 'text-xl font-semibold' : 'text-sm'} />
              <div className="flex min-w-0 text-xs text-t-secondary">
                <CreatorLink card={card} className="relative z-10" />
              </div>
            </div>
          </div>
          {about && (
            <p className={cn('text-t-secondary', lead ? 'line-clamp-4 text-base leading-relaxed' : 'line-clamp-3 text-xs leading-relaxed')}>
              {about}
            </p>
          )}
          {lead && card.summary && (
            // Beside other cards it takes the room they leave, and ends softly where that ends.
            <p
              className={cn(
                'text-sm leading-relaxed text-t-tertiary',
                large === 'beside' ? 'min-h-0 flex-1 basis-0 overflow-hidden [mask-image:linear-gradient(to_bottom,black_calc(100%-2.5rem),transparent)]' : 'line-clamp-3',
              )}
            >
              {card.summary}
            </p>
          )}
          <div className="mt-auto flex flex-col gap-2">
            <DetailList label="Video details" className="gap-x-2.5 text-xs text-t-tertiary [&>*]:relative [&>*]:z-10">
              <Facts card={card} />
            </DetailList>
            <div className="flex min-h-8 items-center gap-2">
              <ScoreChanges card={card} />
              <CardActions card={card} />
            </div>
          </div>
        </div>
      </article>
    </RaisedCard>
  );
});

/** The same video in a narrow column. */
export const VideoRow = memo(function VideoRow({ card }: { card: Card }) {
  return (
    <RaisedCard>
      <article data-testid="video-card" data-video-id={card.id} className={cn(PRESSED, 'flex items-stretch')} {...preparing(card.id)}>
        <Thumbnail card={card} className="w-36 self-center" />
        <div className="flex min-w-0 flex-1 items-center gap-2.5 p-2.5">
          <div className="flex min-w-0 flex-1 flex-col gap-0.5">
            <CardTitle card={card} as="h3" className="text-sm" />
            <div className="flex min-w-0 text-xs text-t-tertiary">
              <CreatorLink card={card} className="relative z-10" />
            </div>
          </div>
          <ScoreRing card={card} size="sm" />
        </div>
      </article>
    </RaisedCard>
  );
});

/** The shape of cards that are still being loaded. A short wait shows nothing. */
export function LoadingCards({ many = 12, large = false, className }: { many?: number; large?: boolean; className?: string }) {
  return (
    <div role="status" aria-label="Loading…" className={cn('min-h-0 flex-1 overflow-hidden px-4 py-4 fill-mode-both animate-in fade-in-0 delay-150 duration-300 sm:px-6', className)}>
      <div className="grid grid-cols-[repeat(auto-fill,minmax(min(100%,300px),1fr))] gap-5">
        {Array.from({ length: many }, (_, at) => (
          <Panel key={at} tone="raised" inset="none" className={cn('flex flex-col overflow-hidden rounded-xl', large && at === 0 && 'sm:col-span-2 lg:row-span-2')}>
            <Skeleton className="aspect-video rounded-none" />
            <div className="flex gap-3 p-3">
              <Skeleton className="size-11 rounded-full" />
              <div className="flex flex-1 flex-col gap-2 pt-1">
                <Skeleton className="h-3.5 w-11/12" />
                <Skeleton className="h-3.5 w-2/3" />
                <Skeleton className="h-3 w-1/3" />
              </div>
            </div>
            <div className="flex flex-col gap-2 p-3 pt-0">
              <Skeleton className="h-3 w-full" />
              <Skeleton className="h-3 w-4/5" />
            </div>
          </Panel>
        ))}
      </div>
    </div>
  );
}
