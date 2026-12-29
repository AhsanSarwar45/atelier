/** What Sift is doing now, and what keeps it from working. */
'use client';

import { useState } from 'react';

import Link from 'next/link';

import { CirclePause } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { Panel } from '@/components/ui/panel';
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover';
import { Progress } from '@/components/ui/progress';
import { Spinner } from '@/components/ui/spinner';
import { cn } from '@/lib/utils';
import { hrefOf } from '@/sift/address';
import type { SiftStatus, Site } from '@/sift/api';
import { SETTINGS } from '@/sift/bar';
import { LINK, videoHref } from '@/sift/card';
import { useStatus, useTopics } from '@/sift/live';
import { count, downloadName, moment, pauseReason, SITE } from '@/sift/words';

function doing(status: SiftStatus, searching: boolean): { text: string; busy: boolean } | null {
  if (status.install.state === 'downloading') {
    const percent = status.install.percent;
    return { text: percent === undefined ? 'Downloading' : `Downloading ${Math.round(percent)}%`, busy: true };
  }
  if (status.scoring.length > 0) return { text: `Scoring ${count(status.scoring.length, 'video')}`, busy: true };
  if (searching) return { text: 'Searching', busy: true };
  return pauseReason(status) ? { text: 'Paused', busy: false } : null;
}

/** What goes on, in the top bar, and more about it when it is pressed. */
export function Status() {
  const { data: status } = useStatus();
  const { data: topics } = useTopics();
  const [open, setOpen] = useState(false);
  const now = status && doing(status, topics?.some((topic) => topic.searching) ?? false);
  return (
    <div role="status" className="shrink-0">
      {status && now && (
        <Popover open={open} onOpenChange={setOpen}>
          <PopoverTrigger asChild>
            <Button variant="ghost" size="sm" data-reach="band" className="gap-2 text-t-secondary max-md:h-9 max-md:w-9 max-md:px-0">
              {now.busy ? <Spinner size="xs" className="text-info" /> : <CirclePause className="text-warning" aria-hidden="true" />}
              <span className="max-md:sr-only">{now.text}</span>
            </Button>
          </PopoverTrigger>
          <PopoverContent align="end" className="flex w-80 flex-col gap-3 text-sm" onClick={(event) => (event.target as HTMLElement).closest('a') && setOpen(false)}>
            <Details status={status} text={now.text} />
          </PopoverContent>
        </Popover>
      )}
    </div>
  );
}

function Details({ status, text }: { status: SiftStatus; text: string }) {
  const { install, scoring, scored, queued, failed } = status;
  const pause = pauseReason(status);
  const counts = [
    { name: 'Scored', many: scored, filter: 'scored' },
    { name: 'Queued', many: queued, filter: 'queued' },
    { name: 'Failed', many: failed, filter: 'failed' },
  ];
  return (
    <>
      <div className="flex flex-col gap-1.5">
        <h2 className="font-semibold text-t-primary">{text}</h2>
        {pause && <p className="text-t-secondary">{pause}</p>}
        {install.state === 'downloading' && <Progress value={install.percent ?? 0} indeterminate={install.percent === undefined} size="xs" aria-label={downloadName(install.item)} />}
        {scoring.map((video) => (
          <Link key={video.id} href={videoHref(video.id)} prefetch={false} data-reach="row" className={cn(LINK, 'line-clamp-2 text-t-secondary')}>
            {video.title ?? video.id}
          </Link>
        ))}
      </div>
      <div className="grid grid-cols-3 gap-2">
        {counts.map(({ name, many, filter }) => (
          <Link key={name} href={hrefOf({ view: 'all', filter, ...(filter === 'queued' && { sort: 'order' }) })} prefetch={false} className={cn(LINK, 'group/count flex flex-col')}>
            <span className="text-lg font-semibold tabular-nums text-t-primary">{many.toLocaleString('en')}</span>
            <span className="text-xs text-t-tertiary group-hover/count:underline">{name}</span>
          </Link>
        ))}
      </div>
      <Button variant="outline" size="sm" asChild>
        <Link href={SETTINGS}>Open settings</Link>
      </Button>
    </>
  );
}

/** What the user can do something about, or has to wait for. */
export function Notices() {
  const { data: status } = useStatus();
  if (!status) return null;
  const notices: { text: string; settings?: boolean }[] = [];
  const { state, item, reason } = status.install;
  if (state === 'failed') notices.push({ text: `Couldn’t download ${downloadName(item)}: ${reason}`, settings: true });
  if (!status.ready) notices.push({ text: 'No scoring model is selected.', settings: true });
  // Every other pause ends by itself or was chosen, so only the top bar shows it.
  const signedOut = status.notice?.kind === 'signedOut' && pauseReason(status);
  if (signedOut) notices.push({ text: signedOut, settings: true });
  for (const [site, { state: answers, retryAt }] of Object.entries(status.sources) as [Site, SiftStatus['sources'][Site]][]) {
    const next = retryAt ? ` Next attempt at ${moment(retryAt)}.` : '';
    if (answers === 'refusing') notices.push({ text: `${SITE[site]} is refusing requests.${next}` });
    else if (answers === 'unreadable') notices.push({ text: `Couldn’t read the answers of ${SITE[site]}.${next}` });
  }
  if (notices.length === 0) return null;
  return (
    <Panel shape="strip" tone="attention" inset="none" className="shrink-0 px-4 py-1.5 text-sm text-t-secondary sm:px-6">
      {notices.map(({ text, settings }) => (
        <p key={text}>
          {text}
          {settings && (
            <>
              {' '}
              <Link href={SETTINGS} className={cn(LINK, 'font-medium text-t-primary underline')}>
                Open settings
              </Link>
            </>
          )}
        </p>
      ))}
    </Panel>
  );
}
