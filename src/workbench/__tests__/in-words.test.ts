/**
 * A wire name nobody wrote words for still reaches the reader as words.
 */
import { describe, expect, it } from 'vitest';

import { effortInWords, inWords } from '@/workbench/in-words';

describe('a name off the wire', () => {
  it('has its seams opened up and its first letter raised', () => {
    expect(inWords('someSetting')).toBe('Some setting');
    expect(inWords('accept_edits')).toBe('Accept edits');
    expect(inWords('accept-edits')).toBe('Accept edits');
    expect(inWords('plan')).toBe('Plan');
  });

  it('is left as it was when there is nothing in it to read', () => {
    expect(inWords('')).toBe('');
    expect(inWords('__')).toBe('__');
  });
});

describe('a reasoning level', () => {
  it('reads as words when its wire spelling is not one', () => {
    expect(effortInWords('xhigh')).toBe('Extra high');
  });

  it('reads through the general rule otherwise, however new it is', () => {
    expect(effortInWords('low')).toBe('Low');
    expect(effortInWords('very_deep')).toBe('Very deep');
  });
});
