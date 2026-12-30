import { expect, it } from 'vitest';

import { creditsRead } from '@/workbench/plan-usage';

it('credits that are left are counted, and said to be off where they are not spent', () => {
  const left = { enabled: true, percent: null, used: null, limit: null, currency: null, remaining: 1234 };
  expect(creditsRead(left)).toBe('1,234 left');
  expect(creditsRead({ ...left, remaining: 0 })).toBe('0 left');
  expect(creditsRead({ ...left, enabled: false })).toBe('Off · 1,234 left');
});
