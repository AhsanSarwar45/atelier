/** Everything Sift knows about a video, below its player. */
'use client';

import { useCallback, useId, useMemo, useState, type ReactNode } from 'react';

import { ChevronDown, ExternalLink, Play } from 'lucide-react';

import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@/components/ui/collapsible';
import { Panel } from '@/components/ui/panel';
import { Table, TableBody, TableCell, TableRow } from '@/components/ui/table';
import { cn } from '@/lib/utils';
import type { Chapter, Claim, SoundReport, Video } from '@/sift/api';
import { DifferentView } from '@/sift/card';
import { claimAt, claimSpans, countClaims, standingOf, type Tone } from '@/sift/claims';
import { useMoment, usePlayer, type Player } from '@/sift/player/player';
import { AI_USE, CLAIM_KIND, clock, count, CRITERIA, day, hostOf, named, signed, sourceType, SUPPORT, TRUST, USED_FOR } from '@/sift/words';

type Seek = (at: number) => void;

export function Part({ title, aside, className, children }: { title: string; aside?: ReactNode; className?: string; children: ReactNode }) {
  const id = useId();
  return (
    <section aria-labelledby={id} className={cn('min-w-0', className)}>
      <div className="mb-2 flex min-h-7 items-center justify-between gap-3">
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
  <Button variant="outline" size="xs" data-reach="band" className="shrink-0 tabular-nums" onClick={() => onSeek(at)}>
    {clock(at)}
  </Button>
);

const NOTE = 'text-xs leading-relaxed text-t-tertiary';
export const TONE: Record<Tone, string> = { good: 'text-success', doubt: 'text-warning', bad: 'text-danger', plain: 'text-t-secondary' };

/* Rows that open */

/** Which rows of a list are open. */
function useFolds() {
  const [open, setOpen] = useState<ReadonlySet<number>>(() => new Set());
  const turn = useCallback((row: number, next: boolean) => {
    setOpen((now) => {
      const all = new Set(now);
      if (next) all.add(row);
      else all.delete(row);
      return all;
    });
  }, []);
  return { open, turn, setOpen };
}

type Folds = ReturnType<typeof useFolds>;

/** Opens every row of a list, or closes them. */
function AllFolds({ folds, rows }: { folds: Folds; rows: number[] }) {
  if (rows.length < 2) return null;
  const all = rows.every((row) => folds.open.has(row));
  return (
    <Button variant="ghost" size="xs" data-reach="band" className="ml-auto" onClick={() => folds.setOpen(new Set(all ? [] : rows))}>
      {all ? 'Collapse all' : 'Expand all'}
    </Button>
  );
}

interface FoldProps {
  row: number;
  folds: Folds;
  /** Plays from there. Null keeps the column of a list in which other rows have a time. */
  at?: number | null;
  onSeek?: Seek;
  title: ReactNode;
  /** A line below the title that is always shown. */
  line?: ReactNode;
  /** It is what the video is about right now. */
  current?: boolean;
  children?: ReactNode;
}

/** One line of a list; pressing it shows the rest. */
function Fold({ row, folds, at, onSeek, title, line, current = false, children }: FoldProps) {
  const head = (
    <span className="min-w-0 flex-1">
      <span className="block text-sm leading-snug">{title}</span>
      {line && <span className="mt-1 block text-xs text-t-tertiary">{line}</span>}
    </span>
  );
  const box = 'flex min-w-0 flex-1 items-start gap-3 rounded-md px-2 py-2.5 text-left';
  return (
    <Collapsible asChild open={folds.open.has(row)} onOpenChange={(next) => folds.turn(row, next)}>
      <li
        aria-current={current || undefined}
        className={cn('relative rounded-md transition-colors duration-200 before:absolute before:inset-y-1.5 before:-left-2 before:w-0.5 before:rounded-full', current && 'bg-accent/60 before:bg-primary')}
      >
        <div className="flex items-start gap-1">
          {at !== undefined && <span className="flex w-16 shrink-0 justify-end pt-2">{at !== null && onSeek && <Moment at={at} onSeek={onSeek} />}</span>}
          {children ? (
            <CollapsibleTrigger className={cn(box, 'group/fold transition-colors hover:bg-accent/40 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring')}>
              {head}
              <ChevronDown aria-hidden="true" className="mt-0.5 size-4 shrink-0 text-t-tertiary transition-transform duration-200 group-data-[state=open]/fold:rotate-180 motion-reduce:transition-none" />
            </CollapsibleTrigger>
          ) : (
            <div className={box}>{head}</div>
          )}
        </div>
        {children && (
          <CollapsibleContent className={cn('px-2 pb-3 text-sm leading-relaxed text-t-secondary duration-200 data-[state=open]:animate-in data-[state=open]:fade-in data-[state=open]:slide-in-from-top-1 motion-reduce:animate-none', at !== undefined && 'pl-[4.75rem]')}>
            {children}
          </CollapsibleContent>
        )}
      </li>
    </Collapsible>
  );
}

const LIST = 'flex flex-col divide-y divide-b-subtle';

/* Overview */

/** Sections with less of what the user asked for than this are minor, and from the other on they matter most. */
const MINOR = 30;
const MOST = 80;

export function Sections({ player, chapters, onSeek }: { player: Player; chapters: Chapter[]; onSeek: Seek }) {
  const folds = useFolds();
  const now = useMoment(player, (at) => chapters.findLastIndex((one) => one.at <= at + 0.05));
  const rows = useMemo(() => chapters.flatMap(({ summary }, row) => (summary ? [row] : [])), [chapters]);
  return (
    <Part title="Sections" aside={<AllFolds folds={folds} rows={rows} />}>
      <ol className={LIST}>
        {chapters.map(({ at, name, summary, worth }, row) => (
          <Fold
            key={at}
            row={row}
            folds={folds}
            at={at}
            onSeek={onSeek}
            current={row === now}
            title={
              <>
                <span className={cn('font-medium', (worth ?? 100) < MINOR ? 'text-t-tertiary' : 'text-t-primary')}>{name}</span>
                {(worth ?? 0) >= MOST && (
                  <Badge size="xs" variant="success" appearance="light" className="ml-2 align-middle">
                    Most relevant
                  </Badge>
                )}
              </>
            }
          >
            {summary}
          </Fold>
        ))}
      </ol>
    </Part>
  );
}

const positionOf = ({ stance, stanceNote }: Video): string | null => stanceNote || (stance && stance !== 'none' ? named({}, stance) : null);

/** Who speaks, and from which side. */
function Viewpoint({ video }: { video: Video }) {
  const { speaker, commonView } = video;
  const position = positionOf(video);
  const facts = [
    { name: 'Speaker', text: speaker },
    { name: 'Viewpoint', text: position && <>{position} <span className={NOTE}>Not part of the score.</span></> },
    {
      name: 'Common view',
      text: commonView && (
        <>
          {commonView.view === 'disagrees' && (
            <span className="mr-2">
              <DifferentView />
            </span>
          )}
          {commonView.reason}
        </>
      ),
    },
  ].filter(({ text }) => text);
  if (facts.length === 0) return null;
  return (
    <dl className="grid gap-x-6 gap-y-3 text-sm leading-relaxed sm:grid-cols-[max-content_minmax(0,1fr)]">
      {facts.map(({ name, text }) => (
        <div key={name} className="contents">
          <dt className="text-t-tertiary max-sm:-mb-2.5">{name}</dt>
          <dd className="text-t-secondary">{text}</dd>
        </div>
      ))}
    </dl>
  );
}

export const hasOverview = (video: Video): boolean => !!(video.summary || video.chapters.length > 0 || video.speaker || positionOf(video) || video.commonView);

export const Overview = ({ video, player, onSeek }: { video: Video; player: Player; onSeek: Seek }) => (
  <div className="flex flex-col gap-6">
    {video.summary && <p className="text-sm leading-relaxed text-t-primary">{video.summary}</p>}
    <Viewpoint video={video} />
    {video.chapters.length > 0 && <Sections player={player} chapters={video.chapters} onSeek={onSeek} />}
  </div>
);

/* Claims */

/** How many claims stand how well, as icons with numbers. */
export function ClaimCounts({ claims, words = false }: { claims: Claim[]; words?: boolean }) {
  return countClaims(claims).map(({ label, tone, icon: Icon, many }) => (
    <span key={label} className="inline-flex items-center gap-1 tabular-nums">
      <Icon className={cn('size-4', TONE[tone])} aria-hidden="true" />
      {many}
      <span className={cn(!words && 'sr-only')}> {label.toLowerCase()}</span>
    </span>
  ));
}

const Links = ({ links }: { links: { title: string | null; url: string }[] }) => (
  <ul className="flex flex-col items-start gap-1">
    {links.map(({ title, url }) => (
      <li key={url} className="max-w-full">
        <Button variant="ghost" size="inherit" mode="link" underlined="solid" className="whitespace-normal break-words" asChild>
          <a href={url} target="_blank" rel="noreferrer" data-reach="row">
            <ExternalLink aria-hidden="true" className="mr-1.5 inline size-3.5" />
            {title || hostOf(url)}
          </a>
        </Button>
      </li>
    ))}
  </ul>
);

export function Claims({ player, claims, checked, onSeek }: { player: Player; claims: Claim[]; checked: boolean; onSeek: Seek }) {
  const folds = useFolds();
  const speed = usePlayer(player, (state) => state.speed);
  const spans = useMemo(() => claimSpans(claims, speed), [claims, speed]);
  const now = useMoment(player, (at) => claimAt(spans, at));
  const rows = useMemo(() => claims.flatMap(({ check, note }, row) => (check || note ? [row] : [])), [claims]);
  if (claims.length === 0) return <p className="text-sm text-t-secondary">No claims to check</p>;
  return (
    <div className="flex flex-col gap-2">
      <div className="flex min-h-7 flex-wrap items-center gap-x-4 gap-y-1 text-sm text-t-secondary">
        <ClaimCounts claims={claims} words />
        {!checked && <span className={NOTE}>Claims not checked yet</span>}
        <AllFolds folds={folds} rows={rows} />
      </div>
      <ul className={LIST}>
        {claims.map((claim, row) => {
          const { label, tone, icon: Icon } = standingOf(claim);
          const { check, note } = claim;
          return (
            <Fold
              key={claim.claim}
              row={row}
              folds={folds}
              at={claim.at}
              onSeek={onSeek}
              current={row === now}
              title={<span className="text-t-primary">{claim.claim}</span>}
              line={
                <span className="flex flex-wrap items-center gap-x-2 gap-y-0.5">
                  <span className={cn('inline-flex items-center gap-1 font-medium', TONE[tone])}>
                    <Icon className="size-3.5" aria-hidden="true" />
                    {label}
                  </span>
                  {[named(CLAIM_KIND, claim.kind), check && named(SUPPORT, claim.support)].filter(Boolean).map((text) => (
                    <span key={text}>{text}</span>
                  ))}
                </span>
              }
            >
              {(check || note) && (
                <div className="flex flex-col gap-3">
                  {check && (
                    <div className="flex flex-col gap-1.5">
                      <p>
                        <span className="font-medium text-t-primary">Web check:</span> {check.finding || 'Nothing was found.'}
                      </p>
                      {check.links.length > 0 && <Links links={check.links} />}
                    </div>
                  )}
                  {note && (
                    <p>
                      <span className="font-medium text-t-primary">In the video:</span> {note}
                    </p>
                  )}
                </div>
              )}
            </Fold>
          );
        })}
      </ul>
    </div>
  );
}

/* Sources */

const TRUSTED: Record<string, 'success' | 'warning' | 'destructive'> = { strong: 'success', caution: 'warning', weak: 'destructive' };

export function Sources({ video: { sources, sourcesNote } }: { video: Video }) {
  const folds = useFolds();
  const rows = useMemo(() => sources.flatMap(({ interest, note }, row) => (interest || note ? [row] : [])), [sources]);
  const trusted = Object.keys(TRUSTED)
    .map((trust) => ({ trust, many: sources.filter((source) => source.trust === trust).length }))
    .filter(({ many }) => many > 0);
  return (
    <div className="flex flex-col gap-2">
      {sourcesNote && <p className="mb-2 text-sm leading-relaxed text-t-secondary">{sourcesNote}</p>}
      <div className="flex min-h-7 flex-wrap items-center gap-x-4 gap-y-1 text-sm text-t-secondary empty:hidden">
        {trusted.map(({ trust, many }) => (
          <span key={trust} className="tabular-nums">
            {many} {named(TRUST, trust).toLowerCase()}
          </span>
        ))}
        <AllFolds folds={folds} rows={rows} />
      </div>
      <ul className={LIST}>
        {sources.map(({ name, type, used_for: use, trust, interest, note }, row) => (
          <Fold
            key={name}
            row={row}
            folds={folds}
            title={
              <span className="flex flex-wrap items-center gap-x-2 gap-y-1">
                <span className="font-medium text-t-primary">{name}</span>
                {typeof trust === 'string' && (
                  <Badge size="xs" variant={TRUSTED[trust] ?? 'secondary'} appearance="light">
                    {named(TRUST, trust)}
                  </Badge>
                )}
              </span>
            }
            line={[type && sourceType(type), named(USED_FOR, use)].filter(Boolean).join(' · ')}
          >
            {(interest || note) && (
              <div className="flex flex-col gap-2">
                {note && <p>{note}</p>}
                {interest && (
                  <p>
                    <span className="font-medium text-t-primary">Interest:</span> {interest}
                  </p>
                )}
              </div>
            )}
          </Fold>
        ))}
      </ul>
    </div>
  );
}

/* Score */

const usesAi = (video: Video): boolean => !!video.aiUse && video.aiUse !== 'none';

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
interface Reason {
  name: string;
  points: number;
  why: string | null;
}

function Reasons({ title, rows, colour }: { title: string; rows: Reason[]; colour: string }) {
  if (rows.length === 0) return null;
  const sum = rows.reduce((all, { points }) => all + points, 0);
  const none = Math.abs(sum) < NOTHING;
  return (
    <Part title={title} aside={!none && <span className={cn('text-base font-semibold tabular-nums', colour)}>{signed(sum)}</span>}>
      <Table className="w-full text-sm">
        <TableBody>
          {rows.map(({ name, points, why }) => (
            <TableRow key={name}>
              <TableCell className="px-0 text-t-primary">
                {name}
                {why && <span className={cn('block', NOTE)}>{why}</span>}
              </TableCell>
              {!none && <TableCell className={cn('w-12 px-0 text-right align-top font-medium tabular-nums', colour)}>{signed(points)}</TableCell>}
            </TableRow>
          ))}
        </TableBody>
      </Table>
    </Part>
  );
}

export function Score({ video, onSeek }: { video: Video; onSeek: Seek }) {
  const folds = useFolds();
  if (video.score === null) return null;
  const { scoredBy, aiEvidence, soundReport } = video;
  const rows: Reason[] = [
    ...video.criteria.filter(({ name, points }) => Math.abs(points) >= NOTHING || whyOf(name, video)).map(({ name, points }) => ({ name: CRITERIA[name] ?? named({}, name), points, why: whyOf(name, video) })),
    ...(video.own ?? []).map(({ text, points, note }) => ({ name: text, points, why: note ?? null })),
  ].sort((a, b) => Math.abs(b.points) - Math.abs(a.points));
  const lowered = rows.filter(({ points }) => points <= -NOTHING);
  const same = rows.filter(({ points }) => Math.abs(points) < NOTHING);
  const model = scoredBy?.model ? `Scored by ${scoredBy.model}${scoredBy.effort ? ` (${scoredBy.effort} effort)` : ''}` : 'Scored';
  return (
    <div className="flex flex-col gap-6">
      <p className="text-sm text-t-secondary">Every video starts at 50 points. A score is never below 0 or above 100.</p>
      <div className="grid items-start gap-x-10 gap-y-6 [@container_page_(min-width:60rem)]:grid-cols-2">
        <Reasons title="Raised the score" rows={rows.filter(({ points }) => points >= NOTHING)} colour="text-success" />
        <div className="flex flex-col gap-6 empty:hidden">
          <Reasons title="Lowered the score" rows={lowered} colour="text-danger" />
          <Reasons title="No effect" rows={same} colour="text-t-tertiary" />
        </div>
      </div>
      {(aiEvidence.length > 0 || soundReport) && (
        <ul className={cn(LIST, 'border-y border-b-subtle')}>
          {aiEvidence.length > 0 && (
            <Fold row={0} folds={folds} title={<span className="font-medium text-t-primary">{usesAi(video) ? named(AI_USE, video.aiUse) : 'No AI-written script'}</span>} line={video.aiConfidence !== null && `${Math.round(video.aiConfidence)}% confidence`}>
              <Script video={video} />
            </Fold>
          )}
          {soundReport && (
            <Fold row={1} folds={folds} title={<span className="font-medium text-t-primary">Sound</span>} line={musicOf(soundReport)}>
              <Sound report={soundReport} onSeek={onSeek} />
            </Fold>
          )}
        </ul>
      )}
      {scoredBy?.date && (
        <p className={NOTE}>
          {model} on {day(scoredBy.date)}
          {video.read !== null && video.read < 100 && `, from ${Math.round(video.read)}% of the transcript`}
        </p>
      )}
    </div>
  );
}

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

function Sound({ report, onSeek }: { report: SoundReport; onSeek: Seek }) {
  const perMinute = report.perMinute ?? 0;
  // A place without anything to hear is not worth a button.
  const clips = report.clips.filter(({ musicDb, effects }) => typeof musicDb !== 'number' || musicDb < FAINT || (Array.isArray(effects) && effects.length > 0));
  return (
    <div className="flex flex-col gap-2">
      <p>{perMinute >= 1 ? `About ${count(Math.round(perMinute), 'loud sound effect')} per minute` : 'Few or no loud sound effects'}</p>
      {clips.length > 0 && (
        <div className="flex flex-wrap items-center gap-2">
          <span className={NOTE}>Listen at</span>
          {clips.slice(0, CLIPS).map(({ at }) => (
            <Button key={at} variant="outline" size="xs" className="tabular-nums" onClick={() => onSeek(Math.max(0, at - LEAD))}>
              <Play aria-hidden="true" />
              {clock(at)}
            </Button>
          ))}
        </div>
      )}
    </div>
  );
}

function Script({ video }: { video: Video }) {
  const phrases = Object.entries(video.stockPhrases?.found ?? {});
  return (
    <>
      <ul className="flex flex-col gap-3">
        {video.aiEvidence.map(({ quote, quote_en: english, note, why }) => (
          <li key={quote}>
            <Panel asChild tone="nested" inset="sm">
              <blockquote className="text-sm text-t-primary">{english || quote}</blockquote>
            </Panel>
            {(note || why) && <p className={cn('mt-1', NOTE)}>{note || why}</p>}
          </li>
        ))}
      </ul>
      {phrases.length > 0 && <p className={cn('mt-3', NOTE)}>Stock phrases: {phrases.map(([phrase, many]) => (many > 1 ? `${phrase} (${many})` : phrase)).join(', ')}</p>}
    </>
  );
}
