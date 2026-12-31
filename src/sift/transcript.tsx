/** Every line that is said in a video. It follows playback, and a line moves the video. */
'use client';

import { memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent } from 'react';

import { CaptionsOff, ChevronDown, ChevronUp, LocateFixed, Search } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { EmptyState } from '@/components/ui/empty-state';
import { Input } from '@/components/ui/input';
import { ReadFailed } from '@/components/ui/read-failed';
import { Row } from '@/components/ui/row';
import { ToggleGroup, ToggleGroupItem } from '@/components/ui/toggle-group';
import { Tooltip } from '@/components/ui/tooltip';
import { useDrawnRows } from '@/hooks/use-drawn-rows';
import { useSteadyCallback } from '@/hooks/use-steady-callback';
import { motionAllowed, revealTranscriptRow } from '@/lib/interaction-motion';
import { cn } from '@/lib/utils';
import type { CaptionLine, Video } from '@/sift/api';
import { lineAt, type Spoken } from '@/sift/captions';
import { Loading } from '@/sift/guard';
import { choices, choose, type Choices } from '@/sift/player/choices';
import { useMoment, type Player } from '@/sift/player/player';
import { ScoreNow } from '@/sift/score-now';
import { clock } from '@/sift/words';

type Shown = Choices['transcript'];
const SHOWN: { value: Shown; label: string }[] = [
  { value: 'english', label: 'English' },
  { value: 'original', label: 'Original' },
  { value: 'both', label: 'Both' },
];

/** One place where the search finds something. */
interface Match {
  line: number;
  english: boolean;
  from: number;
  to: number;
}

function matchesOf(lines: CaptionLine[], query: string): Match[] {
  const sought = query.trim();
  if (!sought) return [];
  const pattern = new RegExp(sought.replace(/[.*+?^${}()|[\]\\]/g, '\\$&').replace(/\s+/g, '\\s+'), 'giu');
  const found: Match[] = [];
  lines.forEach(({ text, en }, line) => {
    for (const [words, english] of [[text, false], [en ?? '', true]] as const) {
      for (const one of Array.from(words.matchAll(pattern))) found.push({ line, english, from: one.index, to: one.index + one[0].length });
    }
  });
  return found;
}

function Marked({ text, matches, chosen }: { text: string; matches: Match[]; chosen: Match | null }) {
  if (matches.length === 0) return text;
  let at = 0;
  return (
    <>
      {matches.map((match) => {
        const before = text.slice(at, match.from);
        at = match.to;
        return (
          <span key={match.from}>
            {before}
            <mark className={cn('rounded-sm text-inherit', match === chosen ? 'bg-amber-400/70' : 'bg-amber-400/30')}>{text.slice(match.from, match.to)}</mark>
          </span>
        );
      })}
      {text.slice(at)}
    </>
  );
}

const NONE: Match[] = [];

const Line = memo(function Line({ line, language, shown, current, matches, chosen, onSelect }: {
  line: CaptionLine;
  language: string | null;
  shown: Shown;
  current: boolean;
  matches: Match[];
  chosen: Match | null;
  onSelect: (line: CaptionLine) => void;
}) {
  const [own, translated] = [matches.filter((one) => !one.english), matches.filter((one) => one.english)];
  // A match in the other language would otherwise mark nothing.
  const english = !!line.en && (shown !== 'original' || translated.length > 0);
  const original = shown !== 'english' || !english || own.length > 0;
  return (
    <Row gap="lg" inset="none" radius="md" selected={current} className="items-start px-2 py-1.5 text-sm leading-5" onClick={() => onSelect(line)}>
      <span className={cn('w-12 shrink-0 text-xs leading-5 tabular-nums', current ? 'text-primary' : 'text-t-tertiary')}>{clock(line.start)}</span>
      <span className="min-w-0 flex-1 break-words">
        {original && (
          <span lang={language ?? undefined} className="block">
            <Marked text={line.text} matches={own} chosen={chosen} />
          </span>
        )}
        {english && (
          <span lang="en" className={cn('block', original && 'text-t-secondary')}>
            <Marked text={line.en ?? ''} matches={translated} chosen={chosen} />
          </span>
        )}
      </span>
    </Row>
  );
});

/** The height of a line that was not drawn yet: 20 pixels for each row of about 46 letters. */
function guessed(line: CaptionLine | undefined, shown: Shown): number {
  if (!line) return 32;
  const rows = (text: string) => Math.max(1, Math.ceil((text.length * (/[\u3000-\u9fff\uac00-\ud7af]/.test(text) ? 2 : 1)) / 46));
  const count = !line.en || shown === 'original' ? rows(line.text) : shown === 'english' ? rows(line.en) : rows(line.text) + rows(line.en);
  return 12 + 20 * count;
}

const KEYS_THAT_SCROLL = ['PageUp', 'PageDown', 'Home', 'End', 'ArrowUp', 'ArrowDown'];

function Lines({ lines, language, player, translated }: { lines: CaptionLine[]; language: string | null; player: Player; translated: boolean }) {
  const [chosenLanguage, setShown] = useState<Shown>(() => choices().transcript);
  const shown = translated ? chosenLanguage : 'original';
  const [query, setQuery] = useState('');
  const [turn, setTurn] = useState(0);
  const [following, setFollowing] = useState(true);

  const keys = useMemo(() => lines.map((_, index) => `${shown}${index}`), [lines, shown]);
  const { rows, height, paneRef, rowRef, center } = useDrawnRows(keys, { estimate: (key) => guessed(lines[Number(key.slice(shown.length))], shown), overscan: 400, steady: true });
  const current = useMoment(player, (at) => lineAt(lines, at));
  const list = useRef<HTMLOListElement>(null);
  // Only the visible captions enter together. Search, playback ticks and
  // recycling a line during scrolling should never restart its entrance.
  useLayoutEffect(() => {
    const pane = list.current?.parentElement;
    if (!pane || !list.current || !motionAllowed()) return;
    const top = pane.scrollTop;
    const bottom = top + pane.clientHeight;
    const visible = Array.from(list.current.children).filter((line) =>
      line instanceof HTMLElement && line.offsetTop < bottom && line.offsetTop + line.offsetHeight > top);
    for (const line of visible) revealTranscriptRow(line);
  }, []);

  const matches = useMemo(() => matchesOf(lines, query), [lines, query]);
  const byLine = useMemo(() => {
    const map = new Map<number, Match[]>();
    for (const match of matches) map.set(match.line, [...(map.get(match.line) ?? []), match]);
    return map;
  }, [matches]);
  const chosen = matches[Math.min(turn, matches.length - 1)] ?? null;

  const first = useRef(true);
  useEffect(() => {
    if (!following || current < 0) return;
    center(keys[current], !first.current);
    first.current = false;
  }, [following, current, keys, center]);

  const chosenLine = chosen?.line ?? null;
  useEffect(() => {
    if (chosenLine === null) return;
    setFollowing(false);
    center(keys[chosenLine]);
  }, [chosenLine, keys, center]);

  const seek = useSteadyCallback((next: string) => {
    setQuery(next);
    // The search begins at the line that is being said.
    const from = matchesOf(lines, next).findIndex((match) => match.line >= current);
    setTurn(Math.max(0, from));
  });
  const move = (by: number) => matches.length > 0 && setTurn((now) => (now + by + matches.length) % matches.length);
  const onSearchKey = (event: KeyboardEvent) => {
    if (event.key === 'Enter') move(event.shiftKey ? -1 : 1);
    else if (event.key === 'Escape' && query) {
      seek('');
      event.preventDefault();
    } else return;
    event.stopPropagation();
  };
  const select = useCallback(
    (line: CaptionLine) => {
      player.seek(line.start);
      setFollowing(true);
    },
    [player],
  );
  const leave = () => setFollowing(false);

  return (
    <div className="relative flex min-h-0 flex-1 flex-col">
      <div className="flex flex-wrap items-center gap-2 border-b border-b-default px-3 py-2">
        <div className="flex min-w-0 flex-1 basis-52 items-center gap-1">
          <Input
            type="search"
            aria-label="Search transcript"
            placeholder="Search transcript"
            value={query}
            onChange={(event) => seek(event.target.value)}
            onKeyDown={onSearchKey}
            start={<Search aria-hidden="true" />}
            containerClassName="min-w-0 flex-1"
            className="h-8"
          />
          {query.trim() && (
            <>
              <span role="status" className="shrink-0 px-1 text-xs tabular-nums text-t-secondary">
                {chosen ? `${matches.indexOf(chosen) + 1} of ${matches.length}` : 'No results'}
              </span>
              <Tooltip label="Previous match">
                <Button variant="ghost" size="icon" mode="icon" className="size-7" aria-label="Previous match" disabled={!chosen} onClick={() => move(-1)}>
                  <ChevronUp aria-hidden="true" />
                </Button>
              </Tooltip>
              <Tooltip label="Next match">
                <Button variant="ghost" size="icon" mode="icon" className="size-7" aria-label="Next match" disabled={!chosen} onClick={() => move(1)}>
                  <ChevronDown aria-hidden="true" />
                </Button>
              </Tooltip>
            </>
          )}
        </div>
        {translated && (
          <ToggleGroup
            type="single"
            aria-label="Language"
            value={shown}
            onValueChange={(value: string) => {
              setShown(value as Shown);
              choose({ transcript: value as Shown });
              first.current = true;
            }}
          >
            {SHOWN.map(({ value, label }) => (
              <ToggleGroupItem key={value} value={value}>
                {label}
              </ToggleGroupItem>
            ))}
          </ToggleGroup>
        )}
      </div>
      <div
        ref={paneRef}
        className="min-h-0 flex-1 overflow-y-auto overscroll-contain px-1 py-2"
        onWheel={leave}
        onTouchMove={leave}
        onPointerDown={(event) => event.target === event.currentTarget && leave()}
        onKeyDown={(event) => KEYS_THAT_SCROLL.includes(event.key) && leave()}
      >
        <ol ref={list} className="relative" style={{ height }}>
          {rows.map(({ key, index, top }) => (
            <li key={key} ref={rowRef(key)} aria-current={index === current || undefined} aria-setsize={lines.length} aria-posinset={index + 1} className="absolute inset-x-0" style={{ top }}>
              <Line
                line={lines[index]}
                language={language}
                shown={shown}
                current={index === current}
                matches={byLine.get(index) ?? NONE}
                chosen={chosen?.line === index ? chosen : null}
                onSelect={select}
              />
            </li>
          ))}
        </ol>
      </div>
      {!following && current >= 0 && (
        <Button
          variant="secondary"
          size="sm"
          className="absolute bottom-3 left-1/2 -translate-x-1/2 shadow-md"
          onClick={() => {
            first.current = true;
            setFollowing(true);
          }}
        >
          <LocateFixed aria-hidden="true" />
          Follow playback
        </Button>
      )}
    </div>
  );
}

export function Transcript({ player, video, spoken, refetch }: { player: Player; video: Video; spoken: Spoken; refetch: () => unknown }) {
  const { lines, language, error } = spoken;
  if (lines && lines.length > 0) return <Lines key={video.id} lines={lines} language={language} player={player} translated={lines.some((line) => line.en)} />;
  if (error) return <ReadFailed className="m-3" what="Couldn’t load the captions." why={error} onRetry={spoken.refetch} />;
  if (!lines) return <Loading />;
  return (
    <EmptyState icon={<CaptionsOff />} title="No captions" description="Scoring this video also makes its transcript.">
      <ScoreNow video={video} refetch={refetch} />
    </EmptyState>
  );
}
