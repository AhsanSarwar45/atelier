import { describe, expect, it } from 'vitest';

import { lightOf } from '@/sift/player/player';

describe('the brightness of the image', () => {
  it('is as the video was made in the middle, and changes both ways', () => {
    expect(lightOf(0.5)).toBe(1);
    const all = Array.from({ length: 21 }, (_, step) => lightOf(step / 20));
    expect(all).toEqual([...all].sort((a, b) => a - b));
    expect(new Set(all).size).toBe(21);
  });

  it('never makes the image black', () => {
    expect(lightOf(0)).toBeGreaterThan(0);
  });
});
