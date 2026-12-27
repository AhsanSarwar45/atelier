/** Everything Sift knows about a video, below its player. */
'use client';

import { useId, type ReactNode } from 'react';

import { CircleCheck, CircleHelp, CircleX, ExternalLink, Play } from 'lucide-react';

import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Panel } from '@/components/ui/panel';
import { Table, TableBody, TableCell, TableRow } from '@/components/ui/table';
import { cn } from '@/lib/utils';
import type { Chapter, Claim, SoundReport, Source, Video } from '@/sift/api';
import { DifferentView } from '@/sift/card';
import { ScoreBar } from '@/sift/score';
import { AI_USE, CHECKED, CLAIM_KIND, clock, count, CRITERIA, day, named, signed, sourceType, SUPPORT, TRUST, USED_FOR } from '@/sift/words';

type Seek = (at: number) => void;

export function Part({ title, aside, className, children }: { title: string; aside?: ReactNode; className?: string; children: ReactNode }) {
  const id = useId();
  return (
    <section aria-labelledby={id} className={cn('min-w-0', className)}>
      <div className="mb-2 flex items-baseline justify-between gap-3">
        <h2 id={id} className="text-base font-semibold text-t-primary">
          {title}
        </h2>
        {aside}
      </div>
      {children}
    </section>
  );
}

/** A moment that plays when it is pressed. */
export const Moment = ({ at, onSeek }: { at: number; onSeek: Seek }) => (
  <Button variant="outline" size="xs" data-reach="row" className="shrink-0 tabular-nums" onClick={() => onSeek(at)}>
    {clock(at)}
  </Button>
);

const usesAi = (video: Video): boolean => !!video.aiUse && video.aiUse !== 'none';

const NOTE = 'text-xs leading-relaxed text-t-tertiary';

/* Score */

function whyOf(name: string, video: Video): string | null {
  switch (name) {
    case 'reasoning':
      return video.reasoningNote;
    case 'sources':
      return video.sourcesNote;
    case 'visuals':
      return video.presentation;
    case 'ai':
      return usesAi(video) ? named(AI_USE, video.aiUse) : null;
    default:
      return null;
  }
}

/** Points below this change nothing that is shown. */
const NOTHING = 0.5;

export function Score({ video }: { video: Video }) {
  if (video.score === null) return null;
  const score = Math.round(video.score);
  const { scoredBy } = video;
  const rows = [
    ...video.criteria.filter(({ name, points }) => Math.abs(points) >= NOTHING || whyOf(name, video)).map(({ name, points }) => ({ name: CRITERIA[name] ?? named({}, name), points, why: whyOf(name, video) })),
    ...(video.own ?? []).map(({ text, points, note }) => ({ name: text, points, why: note ?? null })),
  ].sort((a, b) => Math.abs(b.points) - Math.abs(a.points));
  const model = scoredBy?.model ? `Scored by ${scoredBy.model}${scoredBy.effort ? ` (${scoredBy.effort} effort)` : ''}` : 'Scored';
  return (
    <Part title="Score" aside={<span className="text-2xl font-semibold tabular-nums text-t-primary">{score}</span>}>
      <ScoreBar score={score} label={`Score ${score} of 100`} className="mb-3 w-full" />
      <Table className="w-full text-sm">
        <TableBody>
          <TableRow>
            <TableCell className="px-0 text-t-secondary">Starts at</TableCell>
            <TableCell className="w-12 px-0 text-right align-top tabular-nums">50</TableCell>
          </TableRow>
          {rows.map(({ name, points, why }) => (
            <TableRow key={name}>
              <TableCell className="px-0">
                {name}
                {why && <span className={cn('block', NOTE)}>{why}</span>}
              </TableCell>
              <TableCell className={cn('px-0 text-right align-top font-medium tabular-nums', points >= NOTHING ? 'text-success' : points <= -NOTHING ? 'text-danger' : 'text-t-tertiary')}>{Math.abs(points) < NOTHING ? '0' : signed(points)}</TableCell>
            </TableRow>
          ))}
        </TableBody>
      </Table>
      {scoredBy?.date && (
        <p className={cn('mt-2', NOTE)}>
          {model} on {day(scoredBy.date)}
          {video.read !== null && video.read < 100 && `, from ${Math.round(video.read)}% of the transcript`}
        </p>
      )}
    </Part>
  );
}

/* What it is worth */

/** Sections with less of what the user asked for than this are minor, and from the other on they matter most. */
const MINOR = 30;
const MOST = 80;

export const Sections = ({ chapters, onSeek }: { chapters: Chapter[]; onSeek: Seek }) => (
  <Part title="Sections">
    <ol className="flex flex-col gap-2">
      {chapters.map((chapter) => (
        <li key={chapter.at} className={cn('flex items-baseline gap-3 text-sm', (chapter.worth ?? 100) < MINOR && 'text-t-tertiary')}>
          <span className="flex w-16 shrink-0 justify-end">
            <Moment at={chapter.at} onSeek={onSeek} />
          </span>
          <span className="min-w-0">
            <span className="font-medium">{chapter.name}</span>
            {(chapter.worth ?? 0) >= MOST && (
              <Badge size="xs" variant="success" appearance="light" className="ml-2 align-middle">
                Most relevant
              </Badge>
            )}
            {chapter.summary && <span className="block text-t-secondary">{chapter.summary}</span>}
          </span>
        </li>
      ))}
    </ol>
  </Part>
);

const FOUND = { confirmed: CircleCheck, partly: CircleHelp, disputed: CircleHelp, false: CircleX, unverified: CircleHelp } as const;
const FOUND_COLOUR: Record<string, string> = { confirmed: 'text-success', partly: 'text-warning', disputed: 'text-warning', false: 'text-danger' };

function Check({ check }: { check: NonNullable<Claim['check']> }) {
  const Icon = FOUND[check.verdict as keyof typeof FOUND] ?? CircleHelp;
  return (
    <div className="mt-1 text-sm text-t-secondary">
      <span className={cn('mr-1.5 inline-flex items-center gap-1 font-medium', FOUND_COLOUR[check.verdict])}>
        <Icon className="size-4" aria-hidden="true" />
        {named(CHECKED, check.verdict)}
      </span>
      {check.finding}
      {check.links.length > 0 && (
        <span className="flex flex-wrap gap-x-3">
          {check.links.map(({ title, url }) => (
            <Button key={url} variant="ghost" size="inherit" mode="link" underlined="solid" asChild>
              <a href={url} target="_blank" rel="noreferrer" data-reach="row">
                {title || new URL(url).hostname}
              </a>
            </Button>
          ))}
        </span>
      )}
    </div>
  );
}

export const Claims = ({ claims, checked, onSeek }: { claims: Claim[]; checked: boolean; onSeek: Seek }) => (
  <Part title="Claims" aside={!checked && <span className={NOTE}>Claims not checked yet</span>}>
    <ul className="flex flex-col gap-4">
      {claims.map((claim) => (
        <li key={claim.claim} className="flex items-baseline gap-3 text-sm">
          <span className="flex w-16 shrink-0 justify-end">{claim.at !== null && <Moment at={claim.at} onSeek={onSeek} />}</span>
          <div className="min-w-0">
            <p>{claim.claim}</p>
            <p className={NOTE}>{[named(CLAIM_KIND, claim.kind), named(SUPPORT, claim.support), claim.note].filter(Boolean).join(' · ')}</p>
            {claim.check && <Check check={claim.check} />}
          </div>
        </li>
      ))}
    </ul>
  </Part>
);

export const Sources = ({ sources }: { sources: Source[] }) => (
  <Part title="Sources">
    <ul className="flex flex-col gap-3">
      {sources.map((source) => (
        <li key={source.name} className="text-sm">
          <span className="font-medium">{source.name}</span>{' '}
          <span className="text-t-tertiary">
            {[source.type && sourceType(source.type), named(USED_FOR, source.used_for), typeof source.trust === 'string' && named(TRUST, source.trust)].filter(Boolean).join(' · ')}
          </span>
          {source.interest && <p className="text-t-secondary">{source.interest}</p>}
          {source.note && <p className={NOTE}>{source.note}</p>}
        </li>
      ))}
    </ul>
  </Part>
);

export function Viewpoint({ video }: { video: Video }) {
  const { speaker, stance, stanceNote, commonView } = video;
  const position = stanceNote || (stance && stance !== 'none' ? named({}, stance) : null);
  if (!speaker && !position && !commonView) return null;
  return (
    <Part title="Viewpoint">
      <div className="flex flex-col gap-2 text-sm">
        {speaker && <p>{speaker}</p>}
        {position && (
          <p className="text-t-secondary">
            {position} <span className={NOTE}>Not part of the score.</span>
          </p>
        )}
        {commonView && (
          <p className="text-t-secondary">
            {commonView.view === 'disagrees' && (
              <span className="mr-2">
                <DifferentView />
              </span>
            )}
            {commonView.reason}
          </p>
        )}
      </div>
    </Part>
  );
}

/* Sound */

/** The music lies at least this many decibels below the voice to be hardly heard, comfortable, or only loud. */
const [FAINT, QUIET, LOUD] = [30, 20, 13.5];
/** Below this, what is heard besides the voice is hardly music at all. */
const SOME = 0.3;

function musicOf({ musicDb: below, added }: SoundReport): string {
  if (typeof below !== 'number' || below >= FAINT || (added ?? 1) < SOME) return 'No background music, or barely audible';
  return `Background music ${Math.round(below)} dB quieter than the voice (${below >= QUIET ? 'comfortable' : below >= LOUD ? 'loud' : 'very loud'})`;
}

/** A moment is played from a little before it, and this many are listed. */
const LEAD = 2;
const CLIPS = 6;

export function Sound({ report, onSeek }: { report: SoundReport; onSeek: Seek }) {
  const perMinute = report.perMinute ?? 0;
  // A place without anything to hear is not worth a button.
  const clips = report.clips.filter(({ musicDb, effects }) => typeof musicDb !== 'number' || musicDb < FAINT || (Array.isArray(effects) && effects.length > 0));
  return (
    <Part title="Sound">
      <p className="text-sm text-t-secondary">{musicOf(report)}</p>
      <p className="text-sm text-t-secondary">{perMinute >= 1 ? `About ${count(Math.round(perMinute), 'loud sound effect')} per minute` : 'Few or no loud sound effects'}</p>
      {clips.length > 0 && (
        <div className="mt-2 flex flex-wrap items-center gap-2">
          <span className={NOTE}>Listen at</span>
          {clips.slice(0, CLIPS).map(({ at }) => (
            <Button key={at} variant="outline" size="xs" className="tabular-nums" onClick={() => onSeek(Math.max(0, at - LEAD))}>
              <Play aria-hidden="true" />
              {clock(at)}
            </Button>
          ))}
        </div>
      )}
    </Part>
  );
}

/* The script */

export function Script({ video }: { video: Video }) {
  const phrases = Object.entries(video.stockPhrases?.found ?? {});
  if (video.aiEvidence.length === 0) return null;
  return (
    <Part title={usesAi(video) ? named(AI_USE, video.aiUse) : 'No AI-written script'} aside={video.aiConfidence !== null && <span className={NOTE}>{Math.round(video.aiConfidence)}% confidence</span>}>
      <ul className="flex flex-col gap-3">
        {video.aiEvidence.map(({ quote, quote_en: english, note, why }) => (
          <li key={quote}>
            <Panel asChild tone="nested" inset="sm">
              <blockquote className="text-sm">{english || quote}</blockquote>
            </Panel>
            {(note || why) && <p className={cn('mt-1', NOTE)}>{note || why}</p>}
          </li>
        ))}
      </ul>
      {phrases.length > 0 && <p className={cn('mt-3', NOTE)}>Stock phrases: {phrases.map(([phrase, many]) => (many > 1 ? `${phrase} (${many})` : phrase)).join(', ')}</p>}
    </Part>
  );
}

export const External = ({ href, children }: { href: string; children: ReactNode }) => (
  <Button variant="outline" size="sm" asChild>
    <a href={href} target="_blank" rel="noreferrer">
      <ExternalLink aria-hidden="true" />
      {children}
    </a>
  </Button>
);
