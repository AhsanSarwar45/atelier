import { describe, expect, it } from 'vitest';

import { starredRow } from '@/workbench/model-rows';
import type { ModelChoice } from '@/workbench/protocol';

const row = (value: string, resolvedModel?: string) => ({ value, displayName: value, resolvedModel }) as ModelChoice;
const star = (value: string, resolvedModel: string) => ({ value, resolvedModel, displayName: value });
const before = [row('default', 'big-1'), row('big', 'big-1'), row('small-1')];
const after = [row('default', 'big-1'), row('big', 'big-2'), row('big-1', 'big-1'), row('small-1')];

describe('the starred row', () => {
  it.each([
    ['a star answered from the older list stays on its model', after, star('big', 'big-1'), 'big-1'],
    ['a star answered from the newer list is found in the older one', before, star('big-1', 'big-1'), 'big'],
    ['an alias that moved on purpose keeps its row', after, star('big', 'big-2'), 'big'],
    ['the recommended row keeps the star whatever it runs', after, star('default', 'big-0'), 'default'],
    ['a row that names no exact model is its own', after, star('small-1', 'small-1'), 'small-1'],
    ['a model in no list falls back to the row of its name', after, star('big', 'gone'), 'big'],
  ])('%s', (_what, models, starred, value) => {
    expect(starredRow(models, starred)).toBe(value);
  });

  it('is none when nothing is starred', () => expect(starredRow(after, null)).toBeNull());
});
