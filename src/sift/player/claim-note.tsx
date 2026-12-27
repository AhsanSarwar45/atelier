/** The claim that is being made, in the corner of the image. */
'use client';

import { useEffect, useMemo, useRef, useState, type KeyboardEvent } from 'react';

import { ChevronDown, X } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { ON_BLACK, ON_BLACK_TONE } from '@/components/ui/media-controls';
import { cn } from '@/lib/utils';
import type { Claim } from '@/sift/api';
import { claimAt, claimSpans, standingOf } from '@/sift/claims';
import { useMoment, usePlayer, type Player } from '@/sift/player/player';
import { hostOf } from '@/sift/words';

/**
 * Appears when a claim is made and goes away by itself. It stays for as long
 * as the user points at it, and once opened, with what the check found, until
 * the user closes it.
 */
export function ClaimNote({ player, claims }: { player: Player; claims: Claim[] }) {
  const wanted = usePlayer(player, (state) => state.claims && state.phase === 'ready');
  const speed = usePlayer(player, (state) => state.speed);
  const spans = useMemo(() => claimSpans(claims, speed), [claims, speed]);
  const made = useMoment(player, (at) => (wanted ? claimAt(spans, at) : -1));
  const [opened, setOpened] = useState<number | null>(null);
  const [pointed, setPointed] = useState<number | null>(null);
  const [closed, setClosed] = useState<number | null>(null);
  // A closed claim comes back when the video returns to it.
  useEffect(() => setClosed((now) => (now === made ? now : null)), [made]);

  const shown = wanted ? (opened ?? pointed ?? (made === closed ? -1 : made)) : -1;
  // The last one stays readable while it fades out.
  const last = useRef(-1);
  if (shown >= 0) last.current = shown;
  const claim = claims[last.current];
  if (!claim) return null;

  const { label, tone, icon: Icon } = standingOf(claim);
  const { check, note } = claim;
  const open = shown >= 0 && opened === shown;
  const close = () => {
    // One that was only still open is not being made any more, and may come back.
    setClosed(shown === made ? shown : null);
    setOpened(null);
    setPointed(null);
  };
  const onKeyDown = (event: KeyboardEvent) => {
    if (event.key !== 'Escape') return;
    event.preventDefault();
    close();
  };
  return (
    <aside
      aria-label="Claim"
      data-open={open || undefined}
      onKeyDown={onKeyDown}
      onPointerEnter={(event) => event.pointerType === 'mouse' && shown >= 0 && setPointed(shown)}
      onPointerLeave={() => setPointed(null)}
      onFocus={() => shown >= 0 && setPointed(shown)}
      onBlur={() => setPointed(null)}
      className={cn(
        ON_BLACK.box,
        'absolute right-2 top-2 flex bg-black/90 max-h-[calc(100%-1rem)] w-[min(20rem,75%)] items-start transition-[opacity,transform,visibility,width] duration-200 ease-out motion-reduce:transition-none sm:right-3 sm:top-3',
        open && 'w-[min(26rem,calc(100%-1rem))]',
        shown < 0 && 'invisible translate-x-2 opacity-0',
      )}
    >
      <div key={last.current} className="min-h-0 min-w-0 flex-1 self-stretch overflow-y-auto overscroll-contain duration-200 animate-in fade-in motion-reduce:animate-none">
        <Button
          variant="media"
          size="inherit"
          aria-expanded={open}
          onClick={() => setOpened(open ? null : shown)}
          className="block w-full whitespace-normal p-2.5 text-left focus-visible:ring-inset focus-visible:ring-white focus-visible:ring-offset-0"
        >
          <span className={cn('flex items-center gap-1.5 text-xs font-semibold', ON_BLACK_TONE[tone])}>
            <Icon className="size-4 shrink-0" aria-hidden="true" />
            {label}
            <ChevronDown aria-hidden="true" className={cn('size-3.5 text-white/75 transition-transform duration-200', open && 'rotate-180')} />
          </span>
          <span className={cn('mt-1 block text-xs leading-snug sm:text-sm sm:leading-snug', !open && 'line-clamp-2 sm:line-clamp-5')}>{claim.claim}</span>
        </Button>
        {open && (
          <div className={cn('flex flex-col gap-2 px-2.5 pb-2.5 text-xs leading-relaxed', ON_BLACK.quiet)}>
            {(check?.finding || note) && <p>{check?.finding || note}</p>}
            {check && check.links.length > 0 && (
              <p className="flex flex-col items-start gap-1">
                {check.links.map(({ title, url }) => (
                  <a key={url} href={url} target="_blank" rel="noreferrer" data-reach="row" className="max-w-full truncate text-white underline underline-offset-2">
                    {title || hostOf(url)}
                  </a>
                ))}
              </p>
            )}
          </div>
        )}
      </div>
      <Button variant="media" size="icon" mode="icon" aria-label="Close claim" className="size-8 shrink-0" onClick={close}>
        <X aria-hidden="true" />
      </Button>
    </aside>
  );
}
