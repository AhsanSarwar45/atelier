/** What Sift is doing now, and what keeps it from working. */
'use client';

import Link from 'next/link';

import { Badge } from '@/components/ui/badge';
import { Panel } from '@/components/ui/panel';
import { Spinner } from '@/components/ui/spinner';
import { Tooltip } from '@/components/ui/tooltip';
import type { SiftStatus, Site } from '@/sift/api';
import { SETTINGS } from '@/sift/guard';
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

export function StatusBadge() {
  const { data: status } = useStatus();
  const { data: topics } = useTopics();
  const now = status && doing(status, topics?.some((topic) => topic.searching) ?? false);
  return (
    <div role="status" className="shrink-0">
      {status && now && (
        <Tooltip side="bottom" label={`${count(status.scored, 'video')} scored\n${count(status.queued, 'video')} queued`}>
          <Badge variant={now.busy ? 'info' : 'secondary'} appearance="light">
            {now.busy && <Spinner size="2xs" />}
            <span>{now.text}</span>
          </Badge>
        </Tooltip>
      )}
    </div>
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
  const pause = pauseReason(status);
  if (pause) notices.push({ text: pause, settings: true });
  for (const [site, { state: answers, retryAt }] of Object.entries(status.sources) as [Site, SiftStatus['sources'][Site]][]) {
    const next = retryAt ? ` Next attempt at ${moment(retryAt)}.` : '';
    if (answers === 'refusing') notices.push({ text: `${SITE[site]} is refusing requests.${next}` });
    else if (answers === 'unreadable') notices.push({ text: `Couldn’t read the answers of ${SITE[site]}.${next}` });
  }
  if (notices.length === 0) return null;
  return (
    <Panel shape="strip" tone="attention" inset="xs" className="shrink-0 px-4 sm:px-6">
      {notices.map(({ text, settings }) => (
        <div key={text} className="flex flex-wrap items-center gap-x-3 py-0.5 text-sm text-t-secondary">
          <p>{text}</p>
          {settings && (
            <Link href={SETTINGS} data-reach="row" className="shrink-0 rounded-sm font-medium text-t-primary underline focus-visible:outline-2 focus-visible:outline-ring">
              Open settings
            </Link>
          )}
        </div>
      ))}
    </Panel>
  );
}
