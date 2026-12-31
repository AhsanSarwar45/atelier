/** The claims of a video: how well each one stands, and when it is on the screen. */
import { CircleAlert, CircleCheck, CircleHelp, CircleX, Contrast, type LucideIcon } from 'lucide-react';

import type { Claim } from '@/sift/api';
import { CHECKED, named, SUPPORT } from '@/sift/words';

export type Tone = 'good' | 'doubt' | 'bad' | 'plain';
export interface Standing {
  /** The verdict of the check, or what the video itself offers in support. */
  key: string;
  label: string;
  tone: Tone;
  icon: LucideIcon;
}

const VERDICT: Record<string, [Tone, LucideIcon]> = {
  confirmed: ['good', CircleCheck],
  partly: ['doubt', Contrast],
  disputed: ['doubt', CircleAlert],
  false: ['bad', CircleX],
};
/** The order in which verdicts are counted. */
const ORDER = ['confirmed', 'partly', 'disputed', 'false', 'unverified'];

export function standingOf({ check, support }: Pick<Claim, 'check' | 'support'>): Standing {
  if (check) {
    const [tone, icon] = VERDICT[check.verdict] ?? ['plain', CircleHelp];
    return { key: check.verdict, label: named(CHECKED, check.verdict), tone, icon };
  }
  return { key: 'unchecked', label: named(SUPPORT, support) || 'Not checked', tone: 'plain', icon: CircleHelp };
}

/** The claims as they are made, and after them the ones without a time. */
export const inOrder = (claims: Claim[]): Claim[] => [...claims].sort((a, b) => (a.at ?? Infinity) - (b.at ?? Infinity) || 0);

/** How many claims stand how well, the confirmed ones first. `brief` makes one count of all that are not checked. */
export function countClaims(claims: Claim[], brief = false): (Standing & { many: number })[] {
  const found = new Map<string, Standing & { many: number }>();
  claims.forEach((claim) => {
    const standing = standingOf(brief && !claim.check ? { check: null, support: '' } : claim);
    const id = standing.key === 'unchecked' ? standing.label : standing.key;
    found.set(id, { ...standing, many: (found.get(id)?.many ?? 0) + 1 });
  });
  const place = ({ key }: Standing) => (ORDER.indexOf(key) + ORDER.length + 1) % (ORDER.length + 1);
  return Array.from(found.values()).sort((a, b) => place(a) - place(b));
}

/** A claim is shown for this many seconds of the user's own time, and for at least the shorter one when others follow at once. */
const SHOWN = 12;
const LEAST = 5;

export interface Span {
  /** The claim's place in the list. */
  index: number;
  from: number;
  to: number;
}

/** When each claim is on the screen at a given speed. Claims made in one breath follow each other. */
export function claimSpans(claims: Pick<Claim, 'at'>[], speed = 1): Span[] {
  const pace = Math.max(1, speed);
  const timed = claims.flatMap(({ at }, index) => (at === null ? [] : [{ index, at }])).sort((a, b) => a.at - b.at);
  const starts: number[] = [];
  timed.forEach(({ at }, turn) => starts.push(turn === 0 ? at : Math.max(at, starts[turn - 1] + LEAST * pace)));
  return timed.map(({ index }, turn) => ({ index, from: starts[turn], to: Math.min(starts[turn] + SHOWN * pace, starts[turn + 1] ?? Infinity) }));
}

/** The claim on the screen at a moment, or -1. */
export const claimAt = (spans: Span[], at: number): number => spans.find(({ from, to }) => at >= from && at < to)?.index ?? -1;
