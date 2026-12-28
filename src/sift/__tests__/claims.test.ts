import { describe, expect, it } from 'vitest';

import type { Claim } from '@/sift/api';
import { claimAt, claimSpans, countClaims, inOrder, standingOf } from '@/sift/claims';

const at = (...moments: (number | null)[]) => moments.map((moment) => ({ at: moment }));
const claim = (verdict: string | null, support: string | null = 'partial'): Claim => ({ claim: 'Prices rose', at: 1, kind: 'fact', support, note: null, ...(verdict && { check: { verdict, finding: null, links: [] } }) });

describe('when a claim is on the screen', () => {
  it('begins when the claim is made and ends after a while', () => {
    const spans = claimSpans(at(30));
    expect([29.9, 30, 41.9, 42].map((moment) => claimAt(spans, moment))).toEqual([-1, 0, 0, -1]);
  });

  it('gives way to the next claim', () => {
    const spans = claimSpans(at(10, 18));
    expect([10, 17.9, 18].map((moment) => claimAt(spans, moment))).toEqual([0, 0, 1]);
  });

  it('shows claims made at the same moment one after the other', () => {
    const spans = claimSpans(at(10, 10, 11));
    expect([10, 14.9, 15, 19.9, 20].map((moment) => claimAt(spans, moment))).toEqual([0, 0, 1, 1, 2]);
  });

  it('leaves the same time to read at a higher speed, and does not end early at a lower one', () => {
    expect(claimSpans(at(0), 2)[0].to).toBe(24);
    expect(claimSpans(at(0), 0.5)[0].to).toBe(12);
  });

  it('keeps the place in the list when the claims are not in order, and leaves out those without a time', () => {
    const spans = claimSpans(at(50, null, 10));
    expect([10, 50].map((moment) => claimAt(spans, moment))).toEqual([2, 0]);
    expect(spans).toHaveLength(2);
  });
});

describe('how well a claim stands', () => {
  it('is the verdict of the check once there is one', () => {
    expect(['confirmed', 'partly', 'disputed', 'false', 'unverified'].map((verdict) => standingOf(claim(verdict))).map(({ label, tone }) => [label, tone])).toEqual([
      ['Confirmed', 'good'], ['Partly true', 'doubt'], ['Disputed', 'doubt'], ['False', 'bad'], ['Unverified', 'plain'],
    ]);
  });

  it('is what the video offers in support until then', () => {
    expect(standingOf(claim(null, 'strong'))).toMatchObject({ label: 'Well supported', tone: 'plain' });
    expect(standingOf(claim(null, 'none'))).toMatchObject({ label: 'Not supported', tone: 'plain' });
    expect(standingOf(claim(null, null)).label).toBe('Not checked');
  });

  it('is counted from confirmed to unverified', () => {
    const counted = countClaims(['unverified', 'false', 'partly', 'confirmed', 'partly'].map((verdict) => claim(verdict)));
    expect(counted.map(({ label, many }) => `${many} ${label}`)).toEqual(['1 Confirmed', '2 Partly true', '1 False', '1 Unverified']);
  });

  it('keeps claims with different support apart until they are checked', () => {
    expect(countClaims([claim(null, 'strong'), claim(null, 'partial'), claim('confirmed')]).map(({ label }) => label)).toEqual(['Confirmed', 'Well supported', 'Partly supported']);
  });
});

it('lists the claims as they are made, those without a time last', () => {
  const claims = [null, 90, 5, null, 30].map((moment, index) => ({ ...claim('confirmed'), claim: `${index}`, at: moment }));
  expect(inOrder(claims).map((one) => one.claim)).toEqual(['2', '4', '1', '0', '3']);
});
