/** What lies on the image: captions, notes, the loading indicator and errors. */
'use client';

import { useEffect, useRef, useState, type ReactNode } from 'react';

import { ExternalLink, RotateCcw, VolumeX } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { MediaButton, ON_BLACK } from '@/components/ui/media-controls';
import { Spinner } from '@/components/ui/spinner';
import { cn } from '@/lib/utils';
import type { Card } from '@/sift/api';
import { captionAt, isTranslating, type Spoken } from '@/sift/captions';
import { useStatus } from '@/sift/live';
import { useMoment, usePlayer, type Failure, type Player } from '@/sift/player/player';
import { moment, named, SEGMENT, SITE, siteAddress } from '@/sift/words';

/** Nothing is said about a wait shorter than this. */
const SHORT = 250;
/** From here on the page says why it takes long. */
const LONG = 8000;

function useLater(waiting: boolean, wait: number): boolean {
  const [late, setLate] = useState(false);
  useEffect(() => {
    if (!waiting) return;
    const timer = setTimeout(() => setLate(true), wait);
    return () => {
      clearTimeout(timer);
      setLate(false);
    };
  }, [waiting, wait]);
  return waiting && late;
}

export function Waiting({ player, card }: { player: Player; card: Card }) {
  const waiting = usePlayer(player, (state) => state.phase !== 'failed' && (state.phase === 'loading' || (state.waiting && !state.ended)));
  const starting = usePlayer(player, (state) => state.phase === 'loading');
  const status = useStatus();
  const shown = useLater(waiting, SHORT);
  const long = useLater(starting, LONG);
  if (!shown) return null;
  const site = SITE[card.site];
  const refusing = status.data?.sources[card.site]?.state === 'refusing';
  return (
    <div className="pointer-events-none absolute inset-0 grid place-content-center justify-items-center gap-3 text-white">
      <Spinner size="lg" label="Loading…" />
      {starting && (refusing || long) && (
        <p role="status" className={cn(ON_BLACK.box, 'px-3 py-1.5 text-sm')}>
          {refusing ? `${site} is refusing requests. Trying again…` : `${site} is slow to answer. Trying again…`}
        </p>
      )}
    </div>
  );
}

/** What is said now, over the lower part of the image. */
export function Captions({ player, card, spoken, raised }: { player: Player; card: Card; spoken: Spoken; raised: boolean }) {
  const foreign = card.subtitleStatus !== null;
  const shown = usePlayer(player, (state) => (foreign ? state.foreignCaptions : state.captions));
  const original = usePlayer(player, (state) => state.spokenCaptions);
  const lines = shown ? spoken.lines : null;
  const index = useMoment(player, (at) => (lines ? captionAt(lines, at) : -1));
  const line = lines?.[index];
  if (!line) return null;
  const translated = foreign && !original;
  const text = translated ? line.en : line.text;
  if (!text && !isTranslating(card)) return null;
  return (
    <p
      data-testid="caption"
      lang={translated ? 'en' : (spoken.language ?? undefined)}
      className={cn('pointer-events-none absolute inset-x-0 mx-auto w-fit max-w-[90%] text-balance rounded bg-black/75 px-2 py-0.5 text-center text-base leading-snug text-white lg:text-xl', raised ? 'bottom-28' : 'bottom-[5%]')}
    >
      {text || 'Translating…'}
    </p>
  );
}

/** A segment that can be skipped, or was. */
export function SegmentNote({ player, raised }: { player: Player; raised: boolean }) {
  const segment = usePlayer(player, (state) => state.segment);
  const skipped = usePlayer(player, (state) => state.skipped);
  const one = segment ?? skipped;
  if (!one) return null;
  const name = named(SEGMENT, one.category).toLowerCase();
  return (
    <div className={cn(ON_BLACK.box, 'absolute right-3 flex items-center gap-1 p-1 text-sm', raised ? 'bottom-28' : 'bottom-3')}>
      {!segment && (
        <span role="status" className="px-2">
          Skipped {name}
        </span>
      )}
      <Button variant="media" size="sm" onClick={player.actOnSegment}>
        {segment ? `Skip ${name}` : 'Undo'}
      </Button>
    </div>
  );
}

/** Unmutes, where there is no volume control. Shown only while there is no sound. */
export function SoundOff({ player, always }: { player: Player; always: boolean }) {
  const off = usePlayer(player, (state) => state.muted || state.volume === 0);
  if (!off) return null;
  return (
    <MediaButton label="Unmute" onClick={player.toggleMuted} className={cn(ON_BLACK.box, 'absolute left-2 top-2 sm:left-3 sm:top-3', !always && 'hidden [@media(pointer:coarse)]:inline-flex')}>
      <VolumeX />
    </MediaButton>
  );
}

/** What a key just did. */
export function Said({ player }: { player: Player }) {
  const said = usePlayer(player, (state) => state.said);
  return (
    <p role="status" className="pointer-events-none absolute inset-x-0 top-[12%] flex justify-center">
      {said && (
        <span key={said.turn} className={cn(ON_BLACK.box, 'px-3 py-1.5 text-sm font-medium tabular-nums')}>
          {said.text}
        </span>
      )}
    </p>
  );
}

function OnSite({ card, player }: { card: Card; player: Player }) {
  const at = player.at();
  return (
    <Button variant="media" size="sm" asChild>
      <a href={siteAddress(card.id, at > 5 ? at : 0)} target="_blank" rel="noreferrer">
        <ExternalLink aria-hidden="true" />
        Open on {SITE[card.site]}
      </a>
    </Button>
  );
}

const Retry = ({ player }: { player: Player }) => (
  <Button variant="media" size="sm" onClick={() => player.retry()}>
    <RotateCcw aria-hidden="true" />
    Retry
  </Button>
);

/** The site's own answer is meant for the program that asked, so it is never shown. */
const reason = (card: Card, failure: Failure): string => {
  if (failure.code === 'refused') return `${SITE[card.site]} is refusing requests.`;
  if (failure.code === 'unreadable') return `Couldn’t read ${SITE[card.site]}’s answer.`;
  return failure.message;
};

/** YouTube's own player can take over where only Sift is refused. */
export const hasSubstitute = (card: Card, failure: Failure | null): boolean => card.site === 'youtube' && (failure?.code === 'refused' || failure?.code === 'unreadable');

const useNextAttempt = (card: Card): string | null => {
  const at = useStatus().data?.sources[card.site]?.retryAt;
  return at ? `Next attempt at ${moment(at)}.` : null;
};

export function Failed({ player, card, failure }: { player: Player; card: Card; failure: Failure }) {
  const next = useNextAttempt(card);
  return (
    <div role="alert" className="absolute inset-0 grid place-content-center justify-items-center gap-3 overflow-y-auto bg-black/80 p-4 text-center text-sm text-white">
      <p className="max-w-prose">
        {reason(card, failure)} {failure.code === 'refused' && next}
      </p>
      <div className="flex flex-wrap justify-center gap-2">
        <Retry player={player} />
        <OnSite card={card} player={player} />
      </div>
    </div>
  );
}

/** YouTube's own player, in a frame that cannot reach Atelier's page. */
export function Substitute({ card, player, onStopped }: { card: Card; player: Player; onStopped: () => void }) {
  const frame = useRef<HTMLIFrameElement>(null);
  const [start] = useState(() => Math.floor(player.at()));
  useEffect(() => {
    const hear = (event: MessageEvent) => {
      if (event.source !== frame.current?.contentWindow || typeof event.data !== 'string') return;
      try {
        if ((JSON.parse(event.data) as { event?: string }).event === 'onError') onStopped();
      } catch {
        // Not a message about playback.
      }
    };
    window.addEventListener('message', hear);
    return () => window.removeEventListener('message', hear);
  }, [onStopped]);
  return (
    <iframe
      ref={frame}
      title="YouTube’s player"
      src={`https://www.youtube-nocookie.com/embed/${card.id.slice(3)}?autoplay=1&start=${start}&enablejsapi=1&playsinline=1&rel=0`}
      allow="autoplay; encrypted-media; fullscreen; picture-in-picture"
      referrerPolicy="strict-origin-when-cross-origin"
      className="absolute inset-0 size-full border-0"
      onLoad={() => frame.current?.contentWindow?.postMessage(JSON.stringify({ event: 'listening', id: card.id }), 'https://www.youtube-nocookie.com')}
    />
  );
}

/** In place of the controls, which YouTube's own player does not follow. */
export function SubstituteNote({ player, card, failure, stopped }: { player: Player; card: Card; failure: Failure; stopped: boolean }): ReactNode {
  const next = useNextAttempt(card);
  return (
    <div role="alert" className={cn(ON_BLACK.bar, 'flex flex-wrap items-center gap-x-4 gap-y-2 px-4 py-3 text-sm')}>
      <p className="min-w-60 flex-1">
        {stopped ? 'YouTube stopped its own player, too.' : reason(card, failure)} {next}
        {!stopped && <span className={cn('block', ON_BLACK.quiet)}>This is YouTube’s own player, without English audio, captions, quality and skipped segments.</span>}
      </p>
      <div className="flex flex-wrap gap-2">
        <Retry player={player} />
        <OnSite card={card} player={player} />
      </div>
    </div>
  );
}
